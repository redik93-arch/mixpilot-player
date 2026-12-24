//! Связь окна с программой по сети: настоящий WebSocket и HTTP на этом компьютере. Программу
//! MixPilot здесь играет маленький сервер теста: здоровается, как программа, записывает команды
//! и отвечает на запросы.

use mixpilot_student::http::{self, Address};
use mixpilot_student::link::{
    self, AccountCall, Call, CheckEvent, Event, Issue, JournalCall, Remote, Request, Server, GONE, SLOW,
};
use mixpilot_student::model::ServerMessage;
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
    if let Some(channel) = path.strip_prefix("/media/probe-rf/stem/") {
        stem_piece(&mut stream, channel, &head);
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
        ("POST", "/api/stand-settings") => (
            200,
            "application/json",
            json!({ "mixerHost": "192.168.0.50" }).to_string(),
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
        ("GET", "/api/rf/pack") => (200, "application/json", rf_pack().to_string(), false),
        // −∞ в JSON программы — null
        ("GET", "/api/report/summary") => (
            200,
            "application/json",
            json!({ "changes": 3, "stand": {
                "channels": [{ "index": 2, "name": "Голос", "fader": null, "mute": true, "hpf": 0, "gain": null, "changes": 3 }],
                "fx": [], "master": { "fader": -3, "changes": 0 },
                "levels": { "channels": [{ "name": "2 Голос", "peak": null, "avg": null, "clips": 0, "signal": false }],
                            "master": { "name": "мастер", "peak": -6, "avg": -20, "clips": 1, "signal": true } },
            } })
            .to_string(),
            false,
        ),
        // у пробной записи есть дорожки голоса первого певца (канал 5) и музыки (канал 1); голоса
        // второго (канал 6) в уроке нет
        ("GET", "/api/lesson/probe-rf") => (
            200,
            "application/json",
            json!({ "id": "probe-rf", "stems": [
                { "channel": 5, "items": [{ "url": "/media/probe-rf/stem/5/0", "position": 0.0, "soffs": 0.0, "length": 3.0 }] },
                { "channel": 1, "items": [{ "url": "/media/probe-rf/stem/1/0", "position": 0.5, "soffs": 0.0, "length": 2.5 }] },
            ] })
            .to_string(),
            false,
        ),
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

/// Площадки тренажёра «Радиосистемы», как их отдаёт программа: придуманный учебный зал и пробная
/// запись, у которой поют двое.
fn rf_pack() -> Value {
    let mut pack = serde_json::to_value(mixpilot_rf::pack::example()).unwrap();
    pack["song"] = json!({
        "lesson": "probe-rf", "title": "Пробная запись", "fromS": 1.0, "toS": 2.0,
        "voices": { "one": 5, "two": 6 }, "music": [{ "ch": 1, "pan": -0.5 }],
    });
    pack
}

/// Дорожка пробной записи: WAV, 16 бит, моно, 8 кГц, 3 с синуса. Отдаётся кусками по `Range`, как
/// отдаёт файлы express.
fn stem_piece(stream: &mut TcpStream, channel: &str, head: &str) {
    let hz = if channel.starts_with('5') { 440.0 } else { 220.0 };
    let samples: Vec<i16> = (0..24_000)
        .map(|n| ((std::f64::consts::TAU * hz * f64::from(n) / 8_000.0).sin() * 16_000.0) as i16)
        .collect();
    let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&8_000u32.to_le_bytes());
    wav.extend_from_slice(&16_000u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
    wav.extend_from_slice(&data);
    let total = wav.len();
    let range = head.lines().find_map(|l| {
        let l = l.to_ascii_lowercase();
        let spec = l.strip_prefix("range: bytes=")?.to_string();
        let (a, b) = spec.split_once('-')?;
        Some((a.trim().parse::<usize>().ok()?, b.trim().parse::<usize>().ok()?))
    });
    let Some((from, to)) = range else {
        let _ =
            stream.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return;
    };
    if from >= total {
        let _ = stream.write_all(
            format!("HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        );
        return;
    }
    let to = to.min(total - 1);
    let body = &wav[from..=to];
    let mut reply = format!(
        "HTTP/1.1 206 Partial Content\r\nContent-Type: audio/wav\r\nContent-Range: bytes {from}-{to}/{total}\r\n\
         X-MixPilot-File: /%D0%9F%D0%B5%D1%81%D0%BD%D1%8F%20100%25/{channel}.wav\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    reply.extend_from_slice(body);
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

    // запросы HTTP: уроки, режим, звук с отказом, адрес пульта, теория с русским именем файла по
    // кускам
    remote.request(Request::Lessons);
    let events = wait_for(&mut remote, "уроков", |e| matches!(e, Event::Lessons(_)));
    let Event::Lessons(Ok(list)) = events.last().unwrap() else {
        panic!("{events:?}")
    };
    assert_eq!(list[0].title, "Пробный урок");
    remote.request(Request::Mode(Some("home".into())));
    let events = wait_for(&mut remote, "режима", |e| matches!(e, Event::Saved(_)));
    assert_eq!(events.last().unwrap(), &Event::Saved(Ok(())));
    remote.request(Request::HomeSound("browser".into()));
    let events = wait_for(&mut remote, "звука", |e| matches!(e, Event::Saved(_)));
    assert_eq!(
        events.last().unwrap(),
        &Event::Saved(Err("нельзя менять звук во время урока".into()))
    );
    remote.request(Request::MixerHost("192.168.0.50".into()));
    let events = wait_for(&mut remote, "адреса пульта", |e| {
        matches!(e, Event::Done(..))
    });
    assert_eq!(
        events.last().unwrap(),
        &Event::Done(
            Request::MixerHost("192.168.0.50".into()),
            Ok(json!({ "mixerHost": "192.168.0.50" }))
        )
    );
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
            "/api/stand-settings".into(),
            r#"{"mixerHost":"192.168.0.50"}"#.into()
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

/// Программа приняла запрос и долго молчит (так было с «Обновить сейчас»: до 0.20.1 она отвечала,
/// только когда установщик скачан и запущен). Окно не говорит, что она остановилась: она работает.
#[test]
fn a_slow_answer_is_not_called_a_stopped_program() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = Address::local(listener.local_addr().unwrap().port());
    let asked = Arc::new(Mutex::new(String::new()));
    let heard = asked.clone();
    // программа читает запрос и держит соединение без ответа, пока окно само его не закроет
    let program = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0u8; 1024];
        while let Ok(n) = stream.read(&mut buf) {
            if n == 0 {
                break;
            }
            heard
                .lock()
                .unwrap()
                .push_str(&String::from_utf8_lossy(&buf[..n]));
        }
    });
    let started = Instant::now();
    let error = http::post_json_within(&address, "/api/update/install", "{}", Duration::from_millis(300))
        .expect_err("ответа не было");
    let waited = started.elapsed();
    assert!(
        waited >= Duration::from_millis(250) && waited < Duration::from_secs(10),
        "окно ждало свой срок: {waited:?}"
    );
    assert!(http::timed_out(&error), "ответа не дождались: {error:?}");
    assert_eq!(link::unanswered(&error), SLOW);
    program.join().unwrap();
    assert!(
        asked
            .lock()
            .unwrap()
            .starts_with("POST /api/update/install HTTP/1.1\r\n"),
        "запрос до программы дошёл"
    );

    // программы нет совсем: соединение не открывается — вот тогда она «остановилась»
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let error = http::post_json(&Address::local(port), "/api/update/install", "{}").expect_err("никого нет");
    assert!(!http::timed_out(&error), "{error:?}");
    assert_eq!(link::unanswered(&error), GONE);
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

#[test]
fn the_radio_trainer_gets_its_halls_and_the_recording_from_the_program() {
    use mixpilot_student::rf::song::SongAsk;
    let program = FakeMixPilot::start();
    let mut remote = Remote::connect(Address::local(program.port), Arc::new(|| {}));
    wait_for(&mut remote, "связи", |e| *e == Event::Link(true));

    remote.request(Request::RfPack);
    let events = wait_for(&mut remote, "площадок", |e| matches!(e, Event::RfPack(_)));
    let Some(Event::RfPack(Ok(pack))) = events.last() else {
        panic!("{events:?}")
    };
    assert_eq!(pack.ready.len(), 1);
    assert_eq!(pack.ready[0].venue.name, "Учебный зал");
    let song = pack.song.clone().expect("запись для звука");
    assert_eq!(song.title, "Пробная запись");
    assert!(pack.check().is_ok());

    // голоса четырёх певцов: у первого запись, у второго дорожки нет, третий и четвёртый в записи не
    // поют — за них синтезатор; музыка — с канала 1
    let order: Vec<String> = ["one", "two", "three", "four"].map(String::from).to_vec();
    remote.request(Request::RfSong(SongAsk {
        recording: Some(song),
        order,
        rate: 16_000,
    }));
    let events = wait_for(&mut remote, "голосов", |e| matches!(e, Event::RfSong(_)));
    let progress: Vec<(u32, u32)> = events
        .iter()
        .filter_map(|e| match e {
            Event::RfSongProgress(done, total) => Some((*done, *total)),
            _ => None,
        })
        .collect();
    assert_eq!(progress.first(), Some(&(0, 3)), "три дорожки: 5, 6 и 1");
    assert_eq!(progress.last(), Some(&(3, 3)));
    let Some(Event::RfSong(loaded)) = events.last() else {
        panic!("{events:?}")
    };
    assert_eq!(loaded.synth, 3);
    assert_eq!(loaded.detail, None);
    let song = &loaded.song;
    assert_eq!(song.rate, 16_000);
    assert_eq!(song.voices.len(), 4);
    // секунда петли на частоте карты; запись — синус из урока, а не синтезатор
    assert_eq!(song.voices[0].len(), 16_000);
    let peak = song.voices[0].iter().fold(0f32, |m, v| m.max(v.abs()));
    assert!(peak > 0.3, "голос первого певца тихий: {peak}");
    assert_eq!(song.music.len(), 1);
    assert_eq!(song.music[0].pan, -0.5);
    assert_eq!(song.music[0].data.len(), 16_000);
    // файл короткий: весь кусок петли пришёл с первым запросом, по одному на дорожку
    let mut stems: Vec<String> = program
        .seen
        .lock()
        .unwrap()
        .requests
        .iter()
        .filter(|(_, path, _)| path.starts_with("/media/probe-rf/"))
        .map(|(_, path, _)| path.clone())
        .collect();
    stems.sort();
    assert_eq!(stems, ["/media/probe-rf/stem/1/0", "/media/probe-rf/stem/5/0"]);
}

#[test]
fn the_lesson_summary_comes_by_http() {
    use mixpilot_student::model::SILENCE_DB;
    let program = FakeMixPilot::start();
    let mut remote = Remote::connect(Address::local(program.port), Arc::new(|| {}));
    wait_for(&mut remote, "связи", |e| *e == Event::Link(true));
    remote.request(Request::Summary);
    let events = wait_for(&mut remote, "сводки", |e| matches!(e, Event::Summary(_)));
    let Some(Event::Summary(Ok(summary))) = events.last() else {
        panic!("{events:?}")
    };
    assert_eq!(summary.changes, 3);
    let stand = summary.stand.as_ref().expect("пульт в конце урока");
    assert_eq!(stand.channels[0].fader, SILENCE_DB, "null — −∞");
    assert_eq!(stand.channels[0].gain, None);
    assert!(stand.channels[0].mute);
    let levels = stand.levels.as_ref().expect("уровни");
    assert_eq!(levels.channels[0].peak, SILENCE_DB);
    assert_eq!(levels.master.clips, 1);
    assert_eq!(levels.master.advice(), Some("перегруз — убавить гейн"));
}

/// Системный декодер Mac читает видео только из файла: где он лежит, окну говорит программа.
#[test]
fn the_program_names_the_file_it_serves() {
    let program = FakeMixPilot::start();
    let address = Address::local(program.port);
    let file = http::file_of(&address, "/media/probe-rf/stem/5/0").unwrap();
    assert_eq!(file, "/Песня 100%/5/0.wav");
    // прежняя программа пути не называет
    let silent = http::file_of(&address, "/api/lessons").unwrap_err();
    assert_eq!(
        silent.to_string(),
        "программа MixPilot не сказала, где лежит файл"
    );
}
