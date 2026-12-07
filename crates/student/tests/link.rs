//! Связь окна с программой по сети: настоящий WebSocket и HTTP на этом компьютере. Программу
//! MixPilot здесь играет маленький сервер теста: здоровается, как программа, записывает команды
//! и отвечает на запросы.

use mixpilot_student::http::Address;
use mixpilot_student::link::{
    AccountCall, Call, CheckEvent, Event, Issue, JournalCall, Remote, Request, Server, GONE,
};
use mixpilot_student::model::{ServerMessage, Setting};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tungstenite::Message;

/// Что сервер теста видел.
#[derive(Default)]
struct Seen {
    /// Команды окна по WebSocket.
    commands: Vec<Value>,
    /// Запросы HTTP: метод, путь и тело.
    requests: Vec<(String, String, String)>,
    /// Сколько раз окно подключалось по WebSocket.
    links: usize,
    /// Как окно называло себя на каждой связи.
    windows: Vec<String>,
}

struct FakeMixPilot {
    port: u16,
    seen: Arc<Mutex<Seen>>,
    /// Оборвать текущую связь по WebSocket.
    cut: Arc<AtomicBool>,
}

impl FakeMixPilot {
    fn start() -> FakeMixPilot {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Seen::default()));
        let cut = Arc::new(AtomicBool::new(false));
        let (seen2, cut2) = (seen.clone(), cut.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let (seen, cut) = (seen2.clone(), cut2.clone());
                std::thread::spawn(move || serve(stream, &seen, &cut));
            }
        });
        FakeMixPilot { port, seen, cut }
    }
}

fn serve(stream: TcpStream, seen: &Mutex<Seen>, cut: &AtomicBool) {
    let mut head = [0u8; 16];
    let n = stream.peek(&mut head).unwrap_or(0);
    if head[..n].starts_with(b"GET /ws ") {
        websocket(stream, seen, cut);
    } else {
        http(stream, seen);
    }
}

fn websocket(stream: TcpStream, seen: &Mutex<Seen>, cut: &AtomicBool) {
    let mut socket = tungstenite::accept(stream).unwrap();
    seen.lock().unwrap().links += 1;
    cut.store(false, Ordering::Relaxed);
    let hello = json!({
        "type": "hello", "pos": 3.5, "play": false, "mirror": null, "project": null,
        "status": { "mode": "home", "home": true, "modes": ["home"], "homeSound": "native", "version": "0.9.0" },
        "lesson": null, "session": null,
    });
    socket.send(Message::text(hello.to_string())).unwrap();
    // сообщения, которые окну не нужны, оно пропускает молча
    socket
        .send(Message::text(
            json!({ "type": "mixer-change", "key": "i.0.mix", "value": 0.5 }).to_string(),
        ))
        .unwrap();
    socket
        .get_ref()
        .set_read_timeout(Some(Duration::from_millis(20)))
        .unwrap();
    loop {
        if cut.load(Ordering::Relaxed) {
            // как будто программа остановилась: соединение просто рвётся
            let _ = socket.get_ref().shutdown(std::net::Shutdown::Both);
            return;
        }
        match socket.read() {
            Ok(Message::Text(text)) => {
                let command: Value = serde_json::from_str(text.as_str()).unwrap();
                if command["type"] == "window" {
                    // окно, а не страница в браузере: второй запуск MixPilot покажет его
                    let id = match command["app"].as_str() {
                        Some("native") => command["id"].as_str().unwrap_or("").to_string(),
                        _ => format!("окно не сказало, что оно окно: {command}"),
                    };
                    seen.lock().unwrap().windows.push(id);
                    continue;
                }
                if command["type"] == "transport" {
                    let reply = json!({ "type": "pos", "pos": 10.0, "play": true });
                    let _ = socket.send(Message::text(reply.to_string()));
                }
                seen.lock().unwrap().commands.push(command);
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => return,
        }
    }
}

fn http(mut stream: TcpStream, seen: &Mutex<Seen>) {
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    // заголовки и тело по Content-Length
    let (head, body) = loop {
        let n = stream.read(&mut buf).unwrap();
        raw.extend_from_slice(&buf[..n]);
        if let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&raw[..end]).into_owned();
            let length = head
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|v| v.trim().parse::<usize>().unwrap())
                })
                .unwrap_or(0);
            while raw.len() < end + 4 + length {
                let n = stream.read(&mut buf).unwrap();
                raw.extend_from_slice(&buf[..n]);
            }
            break (
                head,
                String::from_utf8_lossy(&raw[end + 4..end + 4 + length]).into_owned(),
            );
        }
        assert!(n > 0, "запрос оборвался");
    };
    let mut first = head.lines().next().unwrap().split(' ');
    let (method, path) = (
        first.next().unwrap().to_string(),
        first.next().unwrap().to_string(),
    );
    seen.lock()
        .unwrap()
        .requests
        .push((method.clone(), path.clone(), body));
    if path == "/api/selfcheck/stream" {
        self_check_stream(&mut stream);
        return;
    }
    let (status, kind, body, chunked) = match (method.as_str(), path.as_str()) {
        ("GET", "/api/lessons") => (
            200,
            "application/json",
            json!([{ "id": "probe-1", "title": "Пробный урок", "dir": "probe-1", "kind": "operator" }])
                .to_string(),
            false,
        ),
        ("POST", "/api/mode") => (
            200,
            "application/json",
            json!({ "mode": "home" }).to_string(),
            false,
        ),
        ("POST", "/api/home-settings") => (
            400,
            "application/json",
            json!({ "error": "нельзя менять звук во время урока" }).to_string(),
            false,
        ),
        ("POST", "/api/editor-settings") => (
            200,
            "application/json",
            json!({ "editorApp": "native" }).to_string(),
            false,
        ),
        ("POST", "/api/window-closed") => (204, "text/plain", String::new(), false),
        ("POST", "/api/account/link") => (
            400,
            "application/json",
            json!({ "error": "идёт урок — сначала закончи его" }).to_string(),
            false,
        ),
        ("POST", "/api/account/forget") => (
            200,
            "application/json",
            json!({ "ok": true, "unlinked": false }).to_string(),
            false,
        ),
        ("POST", "/api/account/select" | "/api/journal/send" | "/api/journal/notice") => {
            (200, "application/json", json!({ "ok": true }).to_string(), false)
        }
        ("GET", "/api/account/courses") => (
            200,
            "application/json",
            json!({ "userId": "u-1", "at": 1765000000000.0_f64, "list": [{
                "id": "c1", "title": "Звукооператор с нуля", "url": "https://mchat-ai.com/courses/c1",
                "completed": false, "progress": { "done": 3, "total": 12, "percent": 25 },
                "practice": [{ "lesson": "probe-1", "title": "Громкость", "state": "open", "passedAt": null,
                    "courseLesson": { "id": "l4", "title": "Баланс", "url": null } }]
            }] })
            .to_string(),
            false,
        ),
        ("GET", "/api/theory/probe-1/%D0%B3%D0%B5%D0%B9%D0%BD.md") => (
            200,
            "text/markdown; charset=utf-8",
            "# Гейн\n\nКак выставить гейн.".to_string(),
            true,
        ),
        ("GET", "/api/status") => (200, "application/json", json!({ "home": true }).to_string(), false),
        ("POST", "/api/hotspot/prepare") => (
            409,
            "application/json",
            json!({ "error": "Windows не дала разрешения администратора" }).to_string(),
            false,
        ),
        ("GET", "/api/issue/draft?selfcheck=1") => (
            200,
            "application/json",
            json!({ "enabled": true, "files": [
                { "key": "journal", "name": "journal.jsonl", "bytes": 2048 },
                { "key": "selfcheck", "name": "selfcheck.json", "bytes": 900 },
            ] })
            .to_string(),
            false,
        ),
        ("POST", "/api/issue") => (
            200,
            "application/json",
            json!({ "id": "i-7", "state": { "state": "queued" }, "outbox": { "enabled": true, "pending": 1 } })
                .to_string(),
            false,
        ),
        ("GET", "/api/issue/i-7") => (
            200,
            "application/json",
            json!({ "state": "sent", "number": 7, "filesSent": 2, "filesTotal": 2, "skipped": [] }).to_string(),
            true,
        ),
        ("POST", "/api/issue/i-7/save") => (
            200,
            "application/json",
            json!({ "folder": "C:\\Users\\Аня\\Desktop\\MixPilot — обращение 7" }).to_string(),
            false,
        ),
        _ => (404, "text/plain", "нет".to_string(), false),
    };
    let reply = if chunked {
        // текст по кускам, как отдаёт файлы express; граница кусков — посреди русской буквы
        let (a, b) = body.as_bytes().split_at(5);
        let mut reply = format!(
            "HTTP/1.1 {status} OK\r\nContent-Type: {kind}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
        )
        .into_bytes();
        for part in [a, b] {
            reply.extend_from_slice(format!("{:x}\r\n", part.len()).as_bytes());
            reply.extend_from_slice(part);
            reply.extend_from_slice(b"\r\n");
        }
        reply.extend_from_slice(b"0\r\n\r\n");
        reply
    } else {
        format!(
            "HTTP/1.1 {status} OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    };
    let _ = stream.write_all(&reply);
}

/// Самопроверка, как её шлёт программа: события по мере проверки, по кускам, и кусок кончается
/// где попало — посреди события и посреди русской буквы.
fn self_check_stream(stream: &mut TcpStream) {
    let item =
        json!({ "id": "mixer", "group": "Пульт", "title": "Пульт", "status": "ok", "detail": "виртуальный" });
    let events = format!(
        "event: progress\ndata: {}\n\nevent: progress\ndata: {}\n\nevent: done\ndata: {}\n\n",
        json!({ "total": 2, "stage": "пульт" }),
        json!({ "item": item }),
        json!({ "at": "2026-12-07T10:00:00Z", "ms": 1200, "items": [item],
                "counts": { "ok": 1, "warn": 0, "fail": 0, "skip": 0 } }),
    );
    let bytes = events.as_bytes();
    let _ = stream.write_all(
        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nTransfer-Encoding: chunked\r\n\r\n",
    );
    for part in bytes.chunks(37) {
        let _ = stream.write_all(format!("{:x}\r\n", part.len()).as_bytes());
        let _ = stream.write_all(part);
        let _ = stream.write_all(b"\r\n");
        let _ = stream.flush();
        std::thread::sleep(Duration::from_millis(2));
    }
    let _ = stream.write_all(b"0\r\n\r\n");
}

/// Ждать, пока среди событий окна не появится нужное, и вернуть всё, что пришло до него.
fn wait_for(remote: &mut Remote, what: &str, wanted: impl Fn(&Event) -> bool) -> Vec<Event> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut seen = Vec::new();
    loop {
        for event in remote.events() {
            let found = wanted(&event);
            seen.push(event);
            if found {
                return seen;
            }
        }
        assert!(Instant::now() < deadline, "не дождались: {what}; пришло {seen:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn wait_until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "не дождались: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn talks_to_the_program_and_comes_back_after_a_break() {
    let program = FakeMixPilot::start();
    let woke = Arc::new(AtomicUsize::new(0));
    let counter = woke.clone();
    let mut remote = Remote::connect(
        Address::local(program.port),
        Arc::new(move || {
            counter.fetch_add(1, Ordering::Relaxed);
        }),
    );
    assert_eq!(remote.url("/rf"), format!("http://127.0.0.1:{}/rf", program.port));

    // связь появилась, программа поздоровалась; чужое сообщение до окна не дошло
    let events = wait_for(&mut remote, "приветствия", |e| {
        matches!(e, Event::Message(ServerMessage::Hello { .. }))
    });
    assert_eq!(events[0], Event::Link(true));
    let Event::Message(ServerMessage::Hello { status, pos, .. }) = events.last().unwrap() else {
        unreachable!()
    };
    assert_eq!(status.mode.as_deref(), Some("home"));
    assert_eq!(*pos, Some(3.5));
    assert!(woke.load(Ordering::Relaxed) >= 2, "окно будили");
    // окно назвалось программе: так она узнает, что окно ученика открыто
    wait_until("имени окна", || {
        program.seen.lock().unwrap().windows.len() == 1
    });
    let window = program.seen.lock().unwrap().windows[0].clone();
    assert!(
        window.len() >= 8
            && window
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
        "имя окна, какое принимает программа: {window}"
    );

    // команда доходит, ответ приходит
    remote.send(json!({ "type": "transport", "action": "play" }));
    let events = wait_for(&mut remote, "позиции", |e| {
        matches!(e, Event::Message(ServerMessage::Pos { .. }))
    });
    assert_eq!(
        events.last().unwrap(),
        &Event::Message(ServerMessage::Pos {
            pos: 10.0,
            play: true
        })
    );
    assert_eq!(
        program.seen.lock().unwrap().commands,
        [json!({ "type": "transport", "action": "play" })]
    );

    // запросы HTTP: уроки, режим, звук с отказом, редактор курса, теория с русским именем файла
    // по кускам
    remote.request(Request::Lessons);
    let events = wait_for(&mut remote, "уроков", |e| matches!(e, Event::Lessons(_)));
    let Event::Lessons(Ok(list)) = events.last().unwrap() else {
        panic!("{events:?}")
    };
    assert_eq!(list[0].title, "Пробный урок");
    remote.request(Request::Mode(Some("home".into())));
    let events = wait_for(&mut remote, "режима", |e| matches!(e, Event::Saved(_)));
    assert_eq!(events.last().unwrap(), &Event::Saved(Ok(())));
    remote.request(Request::Setting(Setting::HomeSound, "browser".into()));
    let events = wait_for(&mut remote, "звука", |e| matches!(e, Event::Saved(_)));
    assert_eq!(
        events.last().unwrap(),
        &Event::Saved(Err("нельзя менять звук во время урока".into()))
    );
    remote.request(Request::Setting(Setting::EditorApp, "native".into()));
    let events = wait_for(&mut remote, "редактора", |e| {
        matches!(e, Event::Saved(_))
    });
    assert_eq!(events.last().unwrap(), &Event::Saved(Ok(())));
    remote.request(Request::Theory {
        lesson: "probe-1".into(),
        file: "гейн.md".into(),
    });
    let events = wait_for(&mut remote, "теории", |e| matches!(e, Event::Theory(_)));
    assert_eq!(
        events.last().unwrap(),
        &Event::Theory(Ok("# Гейн\n\nКак выставить гейн.".into()))
    );
    let requests = program.seen.lock().unwrap().requests.clone();
    assert_eq!(
        requests[1],
        ("POST".into(), "/api/mode".into(), r#"{"mode":"home"}"#.into())
    );
    assert_eq!(
        requests[2],
        (
            "POST".into(),
            "/api/home-settings".into(),
            r#"{"homeSound":"browser"}"#.into()
        )
    );
    assert_eq!(
        requests[3],
        (
            "POST".into(),
            "/api/editor-settings".into(),
            r#"{"editorApp":"native"}"#.into()
        )
    );

    // программа пропала: окно узнаёт об этом и подключается снова само
    program.cut.store(true, Ordering::Relaxed);
    wait_for(&mut remote, "обрыва", |e| *e == Event::Link(false));
    // команда без связи пропадает: после возвращения связи она не выполнится
    remote.send(json!({ "type": "transport", "action": "stop" }));
    let events = wait_for(&mut remote, "нового приветствия", |e| {
        matches!(e, Event::Message(ServerMessage::Hello { .. }))
    });
    assert!(events.contains(&Event::Link(true)));
    assert_eq!(program.seen.lock().unwrap().links, 2);
    // на новой связи окно называет себя снова, тем же именем
    wait_until("имени окна после обрыва", || {
        program.seen.lock().unwrap().windows.len() == 2
    });
    assert_eq!(
        program.seen.lock().unwrap().windows,
        [window.clone(), window.clone()]
    );
    remote.send(json!({ "type": "finish" }));
    wait_until("команды после обрыва", || {
        program.seen.lock().unwrap().commands.len() == 2
    });
    assert_eq!(
        program.seen.lock().unwrap().commands,
        [
            json!({ "type": "transport", "action": "play" }),
            json!({ "type": "finish" })
        ]
    );

    // крестик: окно говорит программе, что его закрывают, тем же именем
    remote.closing();
    let last = program.seen.lock().unwrap().requests.last().cloned().unwrap();
    assert_eq!(last, ("POST".into(), "/api/window-closed".into(), window));
}

#[test]
fn sign_in_courses_and_the_journal_go_by_http() {
    let program = FakeMixPilot::start();
    let mut remote = Remote::connect(Address::local(program.port), Arc::new(|| {}));
    wait_for(&mut remote, "связи", |e| *e == Event::Link(true));

    remote.request(Request::Account(AccountCall::Link));
    let events = wait_for(&mut remote, "отказа во входе", |e| {
        matches!(e, Event::Done(..))
    });
    assert_eq!(
        events.last().unwrap(),
        &Event::Done(
            Request::Account(AccountCall::Link),
            Err("идёт урок — сначала закончи его".into())
        )
    );
    remote.request(Request::Account(AccountCall::Forget("u-2".into())));
    let events = wait_for(&mut remote, "ответа на «забыть»", |e| {
        matches!(e, Event::Done(..))
    });
    let Event::Done(_, Ok(answer)) = events.last().unwrap() else {
        panic!("{events:?}")
    };
    assert_eq!(
        answer["unlinked"],
        json!(false),
        "сайт не узнал, что компьютер отключили"
    );

    remote.request(Request::Courses);
    let events = wait_for(&mut remote, "заданий", |e| matches!(e, Event::Courses(_)));
    let Event::Courses(Ok(reply)) = events.last().unwrap() else {
        panic!("{events:?}")
    };
    assert_eq!(reply.user_id.as_deref(), Some("u-1"));
    let course = &reply.list.as_ref().unwrap()[0];
    assert_eq!((course.progress.done, course.progress.total), (3, 12));
    assert_eq!(course.practice[0].course_lesson.title, "Баланс");

    remote.request(Request::Journal(JournalCall::Refuse));
    let events = wait_for(&mut remote, "журнала", |e| matches!(e, Event::Done(..)));
    assert!(matches!(
        events.last().unwrap(),
        Event::Done(Request::Journal(JournalCall::Refuse), Ok(_))
    ));
    let requests = program.seen.lock().unwrap().requests.clone();
    let tail: Vec<_> = requests[requests.len() - 2..]
        .iter()
        .map(|(method, path, body)| format!("{method} {path} {body}"))
        .collect();
    assert_eq!(
        tail,
        [
            "POST /api/journal/send {\"on\":false}",
            "POST /api/journal/notice {}"
        ],
        "«Не отправлять»: сначала выключить, потом закрыть предупреждение"
    );
    assert!(requests.contains(&(
        "POST".into(),
        "/api/account/forget".into(),
        r#"{"userId":"u-2"}"#.into()
    )));
}

#[test]
fn without_the_program_requests_say_so() {
    // порт, на котором никто не слушает
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut remote = Remote::connect(Address::local(port), Arc::new(|| {}));
    remote.request(Request::Lessons);
    let events = wait_for(&mut remote, "ответа", |e| matches!(e, Event::Lessons(_)));
    assert_eq!(
        events,
        [Event::Lessons(Err(GONE.into()))],
        "связи не было ни разу"
    );
}

#[test]
fn the_self_check_and_a_problem_report_go_by_http() {
    let program = FakeMixPilot::start();
    let mut remote = Remote::connect(Address::local(program.port), Arc::new(|| {}));
    wait_for(&mut remote, "связи", |e| *e == Event::Link(true));

    // самопроверка идёт потоком: ход и итог приходят событиями
    remote.request(Request::SelfCheck);
    let events = wait_for(&mut remote, "итога проверки", |e| {
        matches!(e, Event::Check(CheckEvent::Done(_) | CheckEvent::Failed(_)))
    });
    let checks: Vec<_> = events
        .into_iter()
        .filter_map(|e| match e {
            Event::Check(check) => Some(check),
            _ => None,
        })
        .collect();
    assert_eq!(checks[0], CheckEvent::Total(2));
    assert_eq!(checks[1], CheckEvent::Stage("пульт".into()));
    let CheckEvent::Item(item) = &checks[2] else {
        panic!("{checks:?}")
    };
    assert_eq!((item.group.as_str(), item.status.as_str()), ("Пульт", "ok"));
    let CheckEvent::Done(result) = &checks[3] else {
        panic!("{checks:?}")
    };
    assert_eq!((result.ms, result.items.len()), (1200.0, 1));

    remote.request(Request::Latency);
    let events = wait_for(&mut remote, "задержки", |e| {
        matches!(e, Event::Latency(_))
    });
    assert!(matches!(events.last(), Some(Event::Latency(Some(ms))) if *ms < 1000.0));

    remote.request(Request::Call(Call::HotspotPrepare { loopback: true }));
    let events = wait_for(&mut remote, "ответа точки доступа", |e| {
        matches!(e, Event::Done(..))
    });
    assert_eq!(
        events.last().unwrap(),
        &Event::Done(
            Request::Call(Call::HotspotPrepare { loopback: true }),
            Err("Windows не дала разрешения администратора".into())
        )
    );

    remote.request(Request::IssueDraft { selfcheck: true });
    let events = wait_for(&mut remote, "черновика", |e| {
        matches!(e, Event::IssueDraft(_))
    });
    let Some(Event::IssueDraft(Ok(draft))) = events.last() else {
        panic!("{events:?}")
    };
    assert_eq!(draft.files.len(), 2);
    let issue = Issue {
        text: "видео не показывается".into(),
        contact: "@anya".into(),
        journal: true,
        log: false,
        selfcheck: Some(json!({ "verdict": "стенд готов" })),
    };
    remote.request(Request::SendIssue(issue.clone()));
    let events = wait_for(&mut remote, "обращения", |e| {
        matches!(e, Event::Done(..))
    });
    let Some(Event::Done(Request::SendIssue(sent), Ok(answer))) = events.last() else {
        panic!("{events:?}")
    };
    assert_eq!(sent, &issue);
    assert_eq!(answer["id"], "i-7");
    remote.request(Request::IssueState("i-7".into()));
    let events = wait_for(&mut remote, "что с обращением", |e| {
        matches!(e, Event::IssueState(_))
    });
    let Some(Event::IssueState(Ok(state))) = events.last() else {
        panic!("{events:?}")
    };
    assert_eq!((state.state.as_str(), state.number), ("sent", Some(7)));
    remote.request(Request::Call(Call::SaveIssue("i-7".into())));
    let events = wait_for(&mut remote, "сохранения", |e| {
        matches!(e, Event::Done(..))
    });
    let Some(Event::Done(_, Ok(saved))) = events.last() else {
        panic!("{events:?}")
    };
    assert_eq!(saved["folder"], "C:\\Users\\Аня\\Desktop\\MixPilot — обращение 7");

    let requests = program.seen.lock().unwrap().requests.clone();
    let body = requests
        .iter()
        .find(|(method, path, _)| method == "POST" && path == "/api/issue")
        .map(|(_, _, body)| serde_json::from_str::<Value>(body).unwrap())
        .unwrap();
    assert_eq!(
        body,
        json!({
            "text": "видео не показывается", "contact": "@anya",
            "attach": { "journal": true, "log": false, "selfcheck": true },
            "selfcheck": { "verdict": "стенд готов" },
        })
    );
    assert!(requests.contains(&(
        "POST".into(),
        "/api/hotspot/prepare".into(),
        r#"{"loopback":true}"#.into()
    )));
}
