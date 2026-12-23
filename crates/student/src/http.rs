//! Запросы HTTP к программе MixPilot на этом же компьютере: список уроков, смена режима, текст
//! теории. Сервер свой и рядом, поэтому клиент самый простой: на каждый запрос своё соединение,
//! HTTP/1.1 с `Connection: close`, ответ читается до конца.

use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

/// Сколько ждать ответа на обычный запрос. Долгим делам программы (точка доступа Windows) окно даёт
/// свой срок: `post_json_within`.
pub const TIMEOUT: Duration = Duration::from_secs(30);

/// Запрос остался без ответа за отведённое время: программа приняла соединение и молчит. Она
/// работает и занята, а не остановилась — когда её нет, соединение не открывается совсем (Windows
/// называет истёкшее ожидание `TimedOut`, Linux — `WouldBlock`).
pub fn timed_out(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock)
}

/// Где программа MixPilot ждёт окно.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    pub host: String,
    pub port: u16,
}

impl Address {
    pub fn local(port: u16) -> Address {
        Address {
            host: "127.0.0.1".into(),
            port,
        }
    }

    /// Адрес страницы программы для браузера: отчёт, тренажёр радиосистем.
    pub fn url(&self, path: &str) -> String {
        format!("http://{}:{}{path}", self.host, self.port)
    }
}

/// Ответ программы.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    /// Заголовки: имя и значение.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    /// Значение заголовка `name` (без учёта регистра букв в имени).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// Что не так, словами программы (`{"error": "…"}`), а без них — код ответа.
    pub fn error(&self) -> String {
        serde_json::from_slice::<serde_json::Value>(&self.body)
            .ok()
            .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string))
            .unwrap_or_else(|| format!("программа ответила кодом {}", self.status))
    }
}

pub fn get(address: &Address, path: &str) -> io::Result<Response> {
    exchange(
        address,
        &format!(
            "GET {path} HTTP/1.1\r\nHost: {}:{}\r\nAccept: */*\r\nConnection: close\r\n\r\n",
            address.host, address.port
        ),
        &[],
    )
}

/// Попросить кусок файла: `len` байт с `offset`.
fn ask_range(address: &Address, path: &str, offset: u64, len: u64) -> io::Result<Response> {
    let last = offset + len.max(1) - 1;
    exchange(
        address,
        &format!(
            "GET {path} HTTP/1.1\r\nHost: {}:{}\r\nAccept: */*\r\nRange: bytes={offset}-{last}\r\n\
             Connection: close\r\n\r\n",
            address.host, address.port
        ),
        &[],
    )
}

/// Где на этом компьютере лежит файл, который программа отдаёт по адресу `path`. Окну на этом же
/// компьютере она называет его в заголовке `X-MixPilot-File`, записанным как в адресе: `%D0%9C…`.
pub fn file_of(address: &Address, path: &str) -> io::Result<String> {
    let response = ask_range(address, path, 0, 1)?;
    if !response.ok() {
        return Err(bad(&response.error()));
    }
    response
        .header("x-mixpilot-file")
        .and_then(unescape)
        .ok_or_else(|| bad("программа MixPilot не сказала, где лежит файл"))
}

/// Текст из записи `%D0%9C…`; `None` — запись оборвана или это не UTF-8.
fn unescape(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((first, after)) = rest.split_first() {
        rest = after;
        if *first != b'%' {
            bytes.push(*first);
            continue;
        }
        let (digits, after) = rest.split_at_checked(2)?;
        let digit = |at: usize| char::from(digits[at]).to_digit(16);
        bytes.push((digit(0)? * 16 + digit(1)?) as u8);
        rest = after;
    }
    String::from_utf8(bytes).ok()
}

/// Кусок файла: `len` байт с `offset`. Возвращает байты и длину всего файла.
pub fn get_range(address: &Address, path: &str, offset: u64, len: u64) -> io::Result<(Vec<u8>, u64)> {
    let response = ask_range(address, path, offset, len)?;
    // 416 — кусок за концом файла: байт нет, длина в Content-Range
    let total = response
        .header("content-range")
        .and_then(|range| range.rsplit('/').next())
        .and_then(|total| total.trim().parse::<u64>().ok());
    match (response.status, total) {
        (206, Some(total)) => Ok((response.body, total)),
        (416, Some(total)) => Ok((Vec::new(), total)),
        _ => Err(bad(&format!(
            "программа не отдаёт файл кусками (ответ {})",
            response.status
        ))),
    }
}

pub fn post_json(address: &Address, path: &str, body: &str) -> io::Result<Response> {
    post(address, path, "application/json", body, TIMEOUT)
}

/// JSON, ответ ждём до `timeout`: точка доступа Windows включается минутами.
pub fn post_json_within(
    address: &Address,
    path: &str,
    body: &str,
    timeout: Duration,
) -> io::Result<Response> {
    post(address, path, "application/json", body, timeout)
}

/// Короткий текст, ответ ждём не дольше `timeout`: так окно, которое закрывают, прощается с
/// программой.
pub fn post_text(address: &Address, path: &str, body: &str, timeout: Duration) -> io::Result<Response> {
    post(address, path, "text/plain; charset=utf-8", body, timeout)
}

fn post(address: &Address, path: &str, kind: &str, body: &str, timeout: Duration) -> io::Result<Response> {
    exchange_within(
        address,
        &format!(
            "POST {path} HTTP/1.1\r\nHost: {}:{}\r\nContent-Type: {kind}\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n",
            address.host,
            address.port,
            body.len()
        ),
        body.as_bytes(),
        timeout,
    )
}

fn exchange(address: &Address, head: &str, body: &[u8]) -> io::Result<Response> {
    exchange_within(address, head, body, TIMEOUT)
}

fn exchange_within(address: &Address, head: &str, body: &[u8], timeout: Duration) -> io::Result<Response> {
    let mut stream = TcpStream::connect((address.host.as_str(), address.port))?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw)?;
    parse(&raw)
}

/// Сколько ждать следующего события от программы: самопроверка с пультом и видео идёт до
/// полуминуты, но между строками — секунды.
const EVENTS_TIMEOUT: Duration = Duration::from_secs(90);

/// Поток событий (server-sent events): `on(событие, данные)` на каждое событие, пока оно
/// возвращает `true` и программа шлёт. Тело приходит по кускам (`Transfer-Encoding: chunked`) или
/// просто до конца соединения.
pub fn get_events(address: &Address, path: &str, on: &mut dyn FnMut(&str, &str) -> bool) -> io::Result<()> {
    use std::io::BufRead;
    let mut stream = TcpStream::connect((address.host.as_str(), address.port))?;
    stream.set_read_timeout(Some(EVENTS_TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    stream.write_all(
        format!(
            "GET {path} HTTP/1.1\r\nHost: {}:{}\r\nAccept: text/event-stream\r\nConnection: close\r\n\r\n",
            address.host, address.port
        )
        .as_bytes(),
    )?;
    let mut reader = io::BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let status = line
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| bad("непонятный ответ программы"))?;
    let mut chunked = false;
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            return Err(bad("ответ программы оборвался"));
        }
        let header = line.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.trim().eq_ignore_ascii_case("transfer-encoding")
                && value.trim().eq_ignore_ascii_case("chunked")
            {
                chunked = true;
            }
        }
    }
    if !(200..300).contains(&status) {
        return Err(bad(&format!("программа ответила кодом {status}")));
    }
    let mut events = EventParser::default();
    let mut feed = |bytes: &[u8]| -> bool {
        for (event, data) in events.push(bytes) {
            if !on(&event, &data) {
                return false;
            }
        }
        true
    };
    if chunked {
        loop {
            line.clear();
            if reader.read_line(&mut line)? == 0 {
                return Ok(());
            }
            let size = usize::from_str_radix(line.trim().split(';').next().unwrap_or("").trim(), 16)
                .map_err(|_| bad("непонятный размер куска"))?;
            if size == 0 {
                return Ok(());
            }
            let mut chunk = vec![0; size];
            reader.read_exact(&mut chunk)?;
            let mut end = [0u8; 2];
            reader.read_exact(&mut end)?;
            if !feed(&chunk) {
                return Ok(());
            }
        }
    } else {
        let mut buf = [0u8; 4096];
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 || !feed(&buf[..n]) {
                return Ok(());
            }
        }
    }
}

/// Разбор потока событий: строки `event:` и `data:`, событие кончается пустой строкой.
#[derive(Debug, Default)]
pub struct EventParser {
    pending: Vec<u8>,
    event: String,
    data: Vec<String>,
}

impl EventParser {
    /// Ещё байты потока; вернуть события, которые в них закончились.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<(String, String)> {
        self.pending.extend_from_slice(bytes);
        let mut done = Vec::new();
        while let Some(end) = self.pending.iter().position(|b| *b == b'\n') {
            let raw: Vec<u8> = self.pending.drain(..=end).collect();
            let line = String::from_utf8_lossy(&raw);
            let line = line.trim_end_matches(['\n', '\r']);
            if line.is_empty() {
                if !self.data.is_empty() {
                    let event = if self.event.is_empty() {
                        "message".to_string()
                    } else {
                        std::mem::take(&mut self.event)
                    };
                    done.push((event, self.data.join("\n")));
                }
                self.event.clear();
                self.data.clear();
            } else if let Some(value) = line.strip_prefix("event:") {
                self.event = value.trim_start().to_string();
            } else if let Some(value) = line.strip_prefix("data:") {
                self.data
                    .push(value.strip_prefix(' ').unwrap_or(value).to_string());
            }
        }
        done
    }
}

fn bad(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_string())
}

/// Разобрать ответ целиком: строку состояния, заголовки и тело (в том числе по кускам,
/// `Transfer-Encoding: chunked`).
pub fn parse(raw: &[u8]) -> io::Result<Response> {
    let end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| bad("ответ программы оборвался"))?;
    let head = std::str::from_utf8(&raw[..end]).map_err(|_| bad("непонятный ответ программы"))?;
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.split(' ').nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| bad("непонятный ответ программы"))?;
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_string(), value.trim().to_string()))
        .collect();
    let chunked = headers.iter().any(|(name, value)| {
        name.eq_ignore_ascii_case("transfer-encoding") && value.eq_ignore_ascii_case("chunked")
    });
    let rest = &raw[end + 4..];
    let body = if chunked { dechunk(rest)? } else { rest.to_vec() };
    Ok(Response {
        status,
        headers,
        body,
    })
}

fn dechunk(mut rest: &[u8]) -> io::Result<Vec<u8>> {
    let mut body = Vec::new();
    loop {
        let line_end = rest
            .windows(2)
            .position(|w| w == b"\r\n")
            .ok_or_else(|| bad("ответ программы оборвался"))?;
        let size_text = std::str::from_utf8(&rest[..line_end]).map_err(|_| bad("непонятный кусок"))?;
        // после размера куска бывают расширения через «;»
        let size = usize::from_str_radix(size_text.split(';').next().unwrap_or("").trim(), 16)
            .map_err(|_| bad("непонятный размер куска"))?;
        rest = &rest[line_end + 2..];
        if size == 0 {
            return Ok(body);
        }
        if rest.len() < size {
            return Err(bad("ответ программы оборвался"));
        }
        body.extend_from_slice(&rest[..size]);
        rest = rest.get(size + 2..).unwrap_or(&[]);
    }
}

/// Часть пути в адресе: всё, кроме латиницы, цифр и `-_.~`, кодируется, как у
/// `encodeURIComponent` в браузере.
pub fn component(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_plain_and_a_chunked_answer() {
        let plain = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n[]";
        let response = parse(plain).unwrap();
        assert_eq!((response.status, response.body.as_slice()), (200, &b"[]"[..]));
        assert_eq!(response.header("content-length"), Some("2"));
        assert_eq!(response.header("CONTENT-TYPE"), Some("application/json"));
        let chunked = b"HTTP/1.1 400 Bad Request\r\nTransfer-Encoding: Chunked\r\n\r\n\
                        4\r\n{\"er\r\nE;x=1\r\nror\":\"\xd0\xbd\xd0\xb5\xd1\x82\"}\r\n0\r\n\r\n";
        let response = parse(chunked).unwrap();
        assert_eq!(response.status, 400);
        assert!(!response.ok());
        assert_eq!(response.error(), "нет");
        assert!(parse(b"HTTP/1.1 200 OK\r\n").is_err(), "оборвалось на заголовках");
        assert!(parse(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n10\r\nabc").is_err());
        assert_eq!(
            Response {
                status: 502,
                headers: Vec::new(),
                body: b"<html>".to_vec()
            }
            .error(),
            "программа ответила кодом 502"
        );
    }

    #[test]
    fn events_come_whole_even_when_cut_anywhere() {
        let stream = "event: progress\ndata: {\"stage\":\"пульт\"}\n\n: комментарий\r\nevent: done\r\ndata: {\"ms\":5}\r\n\r\n";
        let bytes = stream.as_bytes();
        // поток режется в любом месте, даже посреди русской буквы
        for cut in 0..bytes.len() {
            let mut parser = EventParser::default();
            let mut events = parser.push(&bytes[..cut]);
            events.extend(parser.push(&bytes[cut..]));
            assert_eq!(
                events,
                [
                    ("progress".to_string(), "{\"stage\":\"пульт\"}".to_string()),
                    ("done".to_string(), "{\"ms\":5}".to_string())
                ],
                "разрез на {cut}"
            );
        }
    }

    #[test]
    fn a_path_comes_back_from_the_address_as_it_was() {
        let path = "/Users/аня/Library/Application Support/100%/видео.mp4";
        assert_eq!(unescape(&component(path)).as_deref(), Some(path));
        assert_eq!(unescape("/a b+c").as_deref(), Some("/a b+c"));
        for broken in ["%", "%D", "%D0", "%zz", "%+1"] {
            assert_eq!(unescape(broken), None, "{broken}");
        }
    }

    #[test]
    fn a_file_name_goes_into_the_address_encoded() {
        assert_eq!(component("fader.md"), "fader.md");
        assert_eq!(component("гейн 2.md"), "%D0%B3%D0%B5%D0%B9%D0%BD%202.md");
        assert_eq!(component("a/b?c"), "a%2Fb%3Fc");
        assert_eq!(Address::local(3000).url("/rf"), "http://127.0.0.1:3000/rf");
    }
}
