//! Подставной сайт MChat для проверок: маленький сервер HTTP на этом компьютере. Каждый запрос
//! попадает в функцию проверки, а она говорит, что ответить. Запросы запоминаются по порядку.

#![allow(dead_code)]

use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Запрос, как его увидел сайт.
#[derive(Debug, Clone)]
pub struct Asked {
    pub method: String,
    /// Путь без строки запроса.
    pub path: String,
    pub query: String,
    /// Заголовки, имена маленькими буквами.
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

impl Asked {
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }

    pub fn header(&self, name: &str) -> &str {
        self.headers.get(name).map_or("", String::as_str)
    }

    /// Токен из заголовка `Authorization`.
    pub fn token(&self) -> &str {
        self.header("authorization")
            .strip_prefix("Bearer ")
            .unwrap_or_default()
    }
}

/// Что ответить.
#[derive(Debug, Clone)]
pub struct Answer {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// Отдать только столько байтов и оборвать соединение.
    pub cut: Option<usize>,
    /// Ответ потоком: куски и пауза перед каждым. Длина тогда заранее не известна.
    pub pieces: Vec<(Duration, Vec<u8>)>,
}

impl Answer {
    pub fn json(status: u16, body: Value) -> Answer {
        Answer {
            status,
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: body.to_string().into_bytes(),
            cut: None,
            pieces: Vec::new(),
        }
    }

    pub fn bytes(body: Vec<u8>) -> Answer {
        Answer {
            status: 200,
            headers: Vec::new(),
            body,
            cut: None,
            pieces: Vec::new(),
        }
    }

    /// Поток: события JSON, каждое — своей строкой и своим куском после паузы.
    pub fn stream(pause: Duration, events: &[Value]) -> Answer {
        let piece = |event: &Value| (pause, format!("{event}\n").into_bytes());
        Answer {
            pieces: events.iter().map(piece).collect(),
            ..Answer::bytes(Vec::new())
        }
    }

    pub fn status(status: u16) -> Answer {
        Answer {
            status,
            headers: Vec::new(),
            body: Vec::new(),
            cut: None,
            pieces: Vec::new(),
        }
    }

    pub fn header(mut self, name: &str, value: &str) -> Answer {
        self.headers.push((name.into(), value.into()));
        self
    }

    pub fn cut(mut self, bytes: usize) -> Answer {
        self.cut = Some(bytes);
        self
    }
}

type Handler = dyn Fn(&Asked) -> Answer + Send + Sync;

pub struct Site {
    pub url: String,
    asked: Arc<Mutex<Vec<Asked>>>,
    handler: Arc<Mutex<Arc<Handler>>>,
    /// Сайт «недоступен»: соединения рвутся без ответа.
    down: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
}

impl Site {
    pub fn new(handler: impl Fn(&Asked) -> Answer + Send + Sync + 'static) -> Site {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let site = Site {
            url,
            asked: Arc::default(),
            handler: Arc::new(Mutex::new(Arc::new(handler))),
            down: Arc::default(),
            stop: Arc::default(),
        };
        let (asked, handler, down, stop) = (
            site.asked.clone(),
            site.handler.clone(),
            site.down.clone(),
            site.stop.clone(),
        );
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                let Ok(stream) = stream else { continue };
                let (asked, handler, down) = (asked.clone(), handler.clone(), down.clone());
                std::thread::spawn(move || serve(stream, &asked, &handler, &down));
            }
        });
        site
    }

    /// С этого места отвечать иначе.
    pub fn answer(&self, handler: impl Fn(&Asked) -> Answer + Send + Sync + 'static) {
        *self.handler.lock().unwrap() = Arc::new(handler);
    }

    pub fn set_down(&self, down: bool) {
        self.down.store(down, Ordering::SeqCst);
    }

    /// Все запросы к адресу, по порядку. Адрес — конец пути: `me`, `link/start`.
    pub fn asked(&self, path: &str) -> Vec<Asked> {
        self.asked
            .lock()
            .unwrap()
            .iter()
            .filter(|asked| asked.path.ends_with(path))
            .cloned()
            .collect()
    }

    /// Все запросы, в адресе которых есть `part`: `results/`.
    pub fn asked_with(&self, part: &str) -> Vec<Asked> {
        self.asked
            .lock()
            .unwrap()
            .iter()
            .filter(|asked| asked.path.contains(part))
            .cloned()
            .collect()
    }

    pub fn count(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // разбудить поток, который ждёт соединения
        let _ = TcpStream::connect(self.url.trim_start_matches("http://"));
    }
}

fn serve(stream: TcpStream, asked: &Mutex<Vec<Asked>>, handler: &Mutex<Arc<Handler>>, down: &AtomicBool) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let Ok(mut out) = stream.try_clone() else { return };
    let mut reader = BufReader::new(stream);
    loop {
        let Some(request) = read(&mut reader) else { return };
        if down.load(Ordering::SeqCst) {
            return;
        }
        asked.lock().unwrap().push(request.clone());
        let handler = handler.lock().unwrap().clone();
        let answer = handler(&request);
        let length = match answer.pieces.len() {
            0 => format!("Content-Length: {}", answer.body.len()),
            _ => "Transfer-Encoding: chunked".into(),
        };
        let mut head = format!("HTTP/1.1 {} X\r\n{length}\r\n", answer.status);
        for (name, value) in &answer.headers {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        head.push_str("\r\n");
        if !answer.pieces.is_empty() {
            if out.write_all(head.as_bytes()).is_err() || !pour(&mut out, &answer) {
                return;
            }
            continue;
        }
        let body = match answer.cut {
            Some(bytes) => &answer.body[..bytes.min(answer.body.len())],
            None => &answer.body[..],
        };
        if out.write_all(head.as_bytes()).is_err() || out.write_all(body).is_err() || answer.cut.is_some() {
            return;
        }
    }
}

/// Отдать ответ кусками. `cut` считает здесь куски: после стольких соединение рвётся. `false` — его
/// больше нет.
fn pour(out: &mut TcpStream, answer: &Answer) -> bool {
    for (n, (pause, piece)) in answer.pieces.iter().enumerate() {
        if answer.cut == Some(n) {
            return false;
        }
        std::thread::sleep(*pause);
        let mut chunk = format!("{:x}\r\n", piece.len()).into_bytes();
        chunk.extend_from_slice(piece);
        chunk.extend_from_slice(b"\r\n");
        if out.write_all(&chunk).is_err() {
            return false;
        }
    }
    out.write_all(b"0\r\n\r\n").is_ok()
}

fn read(reader: &mut BufReader<TcpStream>) -> Option<Asked> {
    let mut line = String::new();
    if reader.read_line(&mut line).ok()? == 0 {
        return None;
    }
    let mut words = line.split_whitespace();
    let method = words.next()?.to_string();
    let target = words.next()?.to_string();
    let (path, query) = target.split_once('?').unwrap_or((target.as_str(), ""));
    let mut headers = HashMap::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        let (name, value) = line.split_once(':')?;
        headers.insert(name.trim().to_lowercase(), value.trim().to_string());
    }
    let length: usize = headers
        .get("content-length")
        .and_then(|length| length.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).ok()?;
    Some(Asked {
        method,
        path: path.to_string(),
        query: query.to_string(),
        headers,
        body,
    })
}

/// Подождать, пока `ready` не скажет «да». Не дождались — проверка падает.
pub fn wait_for(what: &str, ready: impl Fn() -> bool) {
    for _ in 0..1000 {
        if ready() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("не дождались: {what}");
}

/// Убрать папку проверки. Поток, который ещё договаривал с сайтом, мог как раз писать в неё.
pub fn clean(dir: impl AsRef<std::path::Path>) {
    let dir = dir.as_ref();
    for _ in 0..200 {
        if std::fs::remove_dir_all(dir).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// Папка для проверки: своя, пустая.
pub fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("mixpilot-site-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
