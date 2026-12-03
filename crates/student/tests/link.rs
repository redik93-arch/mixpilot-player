//! Связь окна с программой по сети: настоящий WebSocket и HTTP на этом компьютере. Программу
//! MixPilot здесь играет маленький сервер теста: здоровается, как программа, записывает команды
//! и отвечает на запросы.

use mixpilot_student::http::Address;
use mixpilot_student::link::{Event, Remote, Request, Server, GONE};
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
        ("GET", "/api/theory/probe-1/%D0%B3%D0%B5%D0%B9%D0%BD.md") => (
            200,
            "text/markdown; charset=utf-8",
            "# Гейн\n\nКак выставить гейн.".to_string(),
            true,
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

    // запросы HTTP: уроки, режим, звук с отказом, теория с русским именем файла по кускам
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
