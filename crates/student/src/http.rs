//! Запросы HTTP к программе MixPilot на этом же компьютере: список уроков, смена режима, текст
//! теории. Сервер свой и рядом, поэтому клиент самый простой: на каждый запрос своё соединение,
//! HTTP/1.1 с `Connection: close`, ответ читается до конца.

use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

/// Дольше этого программа не отвечает только тогда, когда с ней что-то не так.
const TIMEOUT: Duration = Duration::from_secs(30);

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

/// Кусок файла: `len` байт с `offset`. Возвращает байты и длину всего файла.
pub fn get_range(address: &Address, path: &str, offset: u64, len: u64) -> io::Result<(Vec<u8>, u64)> {
    let last = offset + len.max(1) - 1;
    let response = exchange(
        address,
        &format!(
            "GET {path} HTTP/1.1\r\nHost: {}:{}\r\nAccept: */*\r\nRange: bytes={offset}-{last}\r\n\
             Connection: close\r\n\r\n",
            address.host, address.port
        ),
        &[],
    )?;
    // 416 — кусок за концом файла: байт нет, длина в Content-Range
    let total = response
        .header("content-range")
        .and_then(|range| range.rsplit('/').next())
        .and_then(|total| total.trim().parse::<u64>().ok());
    match (response.status, total) {
        (206, Some(total)) => Ok((response.body, total)),
        (416, Some(total)) => Ok((Vec::new(), total)),
        _ => Err(bad(&format!(
            "программа не отдаёт видео кусками (ответ {})",
            response.status
        ))),
    }
}

pub fn post_json(address: &Address, path: &str, body: &str) -> io::Result<Response> {
    post(address, path, "application/json", body, TIMEOUT)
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
    fn a_file_name_goes_into_the_address_encoded() {
        assert_eq!(component("fader.md"), "fader.md");
        assert_eq!(component("гейн 2.md"), "%D0%B3%D0%B5%D0%B9%D0%BD%202.md");
        assert_eq!(component("a/b?c"), "a%2Fb%3Fc");
        assert_eq!(Address::local(3000).url("/rf"), "http://127.0.0.1:3000/rf");
    }
}
