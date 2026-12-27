//! Запросы к MChat: один клиент HTTP на программу, общие заголовки, разбор ответа.
//!
//! Все части программы (вход, очередь, журнал, обновление, вопросы ИИ) берут одного и того же
//! клиента, и с сайтом, который отвечает по HTTP/2, держится одно соединение. На мобильном
//! интернете это важно: фильтр оператора пропускает к одному адресу около трёх соединений сразу,
//! а с четвёртым гаснут и остальные.
//!
//! Запрос не бросает ошибок: всё, что пошло не так, лежит в ответе ([`Reply::kind`]). Чем разные
//! неудачи отличаются для программы: нет связи — ждём и повторяем; сайт не принял вход — нужен
//! новый вход; сайт отверг запрос — повторять его незачем; сломалось на сайте — попробуем позже.

use crate::text;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::RETRY_AFTER;
use reqwest::Method;
use serde_json::Value;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

/// Всё, что программы MixPilot просят у MChat, живёт под этим адресом.
pub const API_PREFIX: &str = "/api/mixpilot/v1/";

/// Сколько держать соединение без дела. Для HTTP/2 срок считается с начала последнего запроса,
/// поэтому он длиннее самого долгого ожидания: опрос входа сайт держит 20 с, вопрос ИИ — до минуты.
const POOL_IDLE: Duration = Duration::from_secs(90);
/// Пока ответа ждут, раз в столько уходит пинг…
const PING_EVERY: Duration = Duration::from_secs(15);
/// …и если на него нет ответа столько, соединение мёртвое.
const PING_WAIT: Duration = Duration::from_secs(20);
/// Сколько ждать, пока соединение откроется, вместе с шифрованием. Обычно хватает долей секунды, а
/// система сдаётся только через 21 секунду.
const CONNECT: Duration = Duration::from_secs(5);
/// Сколько раз ждать соединения по [`CONNECT`] и на сколько попыток делить каждое ожидание. Бывает, что
/// соединение так и молчит, а следующее открывается сразу: 28.12.2026 с одного компьютера молчали 23 из
/// 48, а остальные открывались за 0,15 с. Поэтому сначала попытки короткие, а к концу длинные — для сети,
/// где ответа и правда ждут секунды. Все вместе — короче [`TIMEOUT`].
const KNOCKS: [usize; 5] = [4, 4, 2, 2, 1];
/// Сколько ждать ответа на обычный запрос.
pub const TIMEOUT: Duration = Duration::from_secs(30);
/// Обычный ответ читается до этого размера.
const REPLY_MAX: usize = 64 * 1024;
/// Дольше этого по просьбе сайта не ждём.
const RETRY_AFTER_MAX: Duration = Duration::from_secs(3600);

/// Клиент HTTP программы. Запросы отправляет [`deliver`]: клиент сам соединение второй раз не
/// открывает. Перенаправления: адресам API — нет (перенаправление значит, что адрес сайта указан
/// неверно), файлам обновления и записям — как в браузере.
pub fn client() -> reqwest::Client {
    client_with(CONNECT)
}

/// Тот же клиент, который ждёт соединения `connect`.
pub fn client_with(connect: Duration) -> reqwest::Client {
    let redirects = reqwest::redirect::Policy::custom(|attempt| {
        if attempt
            .previous()
            .first()
            .is_some_and(|url| url.path().starts_with(API_PREFIX))
        {
            attempt.stop()
        } else if attempt.previous().len() > 10 {
            attempt.error("слишком много перенаправлений")
        } else {
            attempt.follow()
        }
    });
    reqwest::Client::builder()
        .redirect(redirects)
        .dns_resolver(Arc::new(Tries))
        .connect_timeout(connect)
        .pool_idle_timeout(POOL_IDLE)
        .http2_keep_alive_interval(PING_EVERY)
        .http2_keep_alive_timeout(PING_WAIT)
        .http2_keep_alive_while_idle(false)
        .build()
        .unwrap_or_default()
}

/// Отправить запрос, а соединение, которое молчит, открыть заново. По нему запрос ещё не ушёл, поэтому
/// повторить можно любой. Нет сети или сайт сам отказал в соединении — это ответ сразу.
pub async fn deliver(request: reqwest::RequestBuilder) -> Result<reqwest::Response, reqwest::Error> {
    let [knocks @ .., last] = KNOCKS;
    for tries in knocks {
        let Some(once) = request.try_clone() else { break };
        match TRIES.scope(tries, once.send()).await {
            Err(why) if why.is_connect() && why.is_timeout() => {}
            done => return done,
        }
    }
    TRIES.scope(last, request.send()).await
}

tokio::task_local! {
    /// На сколько попыток делится это ожидание соединения.
    static TRIES: usize;
}

/// Адреса сайта из DNS, каждый — столько раз, сколько дано попыток: соединение открывают по ним по
/// очереди, и [`CONNECT`] делится между ними поровну.
struct Tries;

impl Resolve for Tries {
    fn resolve(&self, name: Name) -> Resolving {
        let tries = TRIES.try_with(|tries| *tries).unwrap_or(1);
        Box::pin(async move {
            let found = tokio::net::lookup_host((name.as_str(), 0)).await?;
            let found: Vec<SocketAddr> = found.collect();
            let all: Vec<SocketAddr> = (0..tries).flat_map(|_| found.clone()).collect();
            Ok(Box::new(all.into_iter()) as Addrs)
        })
    }
}

/// Чем кончился запрос.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplyKind {
    /// Принято.
    Ok,
    /// Сайт не принял вход: токен отозван или его нет.
    Auth,
    /// Сайт отверг запрос: повторять его таким же незачем.
    Reject,
    /// Сломалось на сайте: стоит повторить позже.
    Later,
    /// Связи с сайтом нет, или он просит подождать.
    Offline,
}

#[derive(Debug, Clone)]
pub struct Reply {
    pub kind: ReplyKind,
    pub status: Option<u16>,
    pub data: Value,
    /// Что пошло не так, для лога. Пусто, когда всё хорошо.
    pub error: String,
    /// Сколько просит подождать сайт.
    pub retry_after: Option<Duration>,
    /// До интернета не достучаться вовсе: нет сети или имя сайта не находится.
    pub no_network: bool,
}

impl Reply {
    fn failed(kind: ReplyKind, error: impl Into<String>) -> Reply {
        Reply {
            kind,
            status: None,
            data: Value::Null,
            error: error.into(),
            retry_after: None,
            no_network: false,
        }
    }

    pub fn ok(&self) -> bool {
        self.kind == ReplyKind::Ok
    }
}

#[derive(Debug, Clone)]
enum Body {
    Empty,
    Json(Value),
    Bytes(Vec<u8>, String),
}

/// Запрос к MChat.
#[derive(Debug, Clone)]
pub struct Request {
    method: Method,
    path: String,
    query: Option<String>,
    token: Option<String>,
    key: Option<String>,
    body: Body,
    timeout: Duration,
    reply_max: usize,
}

impl Request {
    pub fn new(method: Method, path: impl Into<String>) -> Request {
        Request {
            method,
            path: path.into(),
            query: None,
            token: None,
            key: None,
            body: Body::Empty,
            timeout: TIMEOUT,
            reply_max: REPLY_MAX,
        }
    }

    /// Запрос по короткому адресу: `me` — это `/api/mixpilot/v1/me`.
    pub fn get(name: &str) -> Request {
        Request::new(Method::GET, format!("{API_PREFIX}{name}"))
    }

    pub fn post(name: &str) -> Request {
        Request::new(Method::POST, format!("{API_PREFIX}{name}"))
    }

    pub fn put(name: &str) -> Request {
        Request::new(Method::PUT, format!("{API_PREFIX}{name}"))
    }

    pub fn query(mut self, query: impl Into<String>) -> Request {
        self.query = Some(query.into());
        self
    }

    /// От чьего имени запрос.
    pub fn token(mut self, token: Option<String>) -> Request {
        self.token = token;
        self
    }

    /// Номер запроса: повторённый с тем же номером сайт не выполнит дважды.
    pub fn key(mut self, key: impl Into<String>) -> Request {
        self.key = Some(key.into());
        self
    }

    pub fn json(mut self, body: Value) -> Request {
        self.body = if body.is_null() {
            Body::Empty
        } else {
            Body::Json(body)
        };
        self
    }

    pub fn bytes(mut self, body: Vec<u8>, content_type: &str) -> Request {
        self.body = Body::Bytes(body, content_type.to_string());
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Request {
        self.timeout = timeout;
        self
    }

    pub fn reply_max(mut self, bytes: usize) -> Request {
        self.reply_max = bytes;
        self
    }
}

/// Адрес под `/api/mixpilot/v1/`: только простые куски, без `..`, `?`, `%` и `/` в конце.
pub fn is_api_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix(API_PREFIX) else {
        return false;
    };
    path.len() <= 300
        && rest.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'~' | b'-'))
        })
}

/// Адрес сайта из настроек: без `/` в конце. Пустой или не http — сайта нет.
pub fn site_address(text: &str) -> Option<String> {
    let text = text.trim().trim_end_matches('/');
    (text.starts_with("https://") || text.starts_with("http://")).then(|| text.to_string())
}

/// MChat для этой программы: сайт, номер установки, версия.
pub struct Api {
    client: reqwest::Client,
    site: Option<String>,
    install_id: String,
    version: String,
}

impl Api {
    pub fn new(client: reqwest::Client, site: Option<String>, install_id: &str, version: &str) -> Api {
        Api {
            client,
            site: site.as_deref().and_then(site_address),
            install_id: install_id.to_string(),
            version: version.to_string(),
        }
    }

    /// Адрес сайта. `None` — связь с MChat выключена в настройках.
    pub fn site(&self) -> Option<&str> {
        self.site.as_deref()
    }

    pub fn client(&self) -> &reqwest::Client {
        &self.client
    }

    pub fn install_id(&self) -> &str {
        &self.install_id
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    pub async fn send(&self, request: Request) -> Reply {
        let (max, timeout) = (request.reply_max, request.timeout);
        let builder = match self.prepare(request) {
            Ok(builder) => builder,
            Err(reply) => return *reply,
        };
        let work = async {
            let answer = deliver(builder).await?;
            Ok::<_, reqwest::Error>(whole(answer, max).await)
        };
        match tokio::time::timeout(timeout, work).await {
            Err(_) => late(timeout),
            Ok(Err(why)) => lost(&why),
            Ok(Ok(reply)) => reply,
        }
    }

    /// Начать запрос, на который сайт отвечает потоком: тело читает тот, кто спросил. Срок запроса —
    /// сколько ждать начала ответа. Отказ сайта и обрыв связи — [`Reply`], как у [`Api::send`].
    pub async fn open(&self, request: Request) -> Result<reqwest::Response, Box<Reply>> {
        let (max, timeout) = (request.reply_max, request.timeout);
        let builder = self.prepare(request)?;
        let answer = match tokio::time::timeout(timeout, deliver(builder)).await {
            Err(_) => return Err(Box::new(late(timeout))),
            Ok(Err(why)) => return Err(Box::new(lost(&why))),
            Ok(Ok(answer)) => answer,
        };
        if answer.status().is_success() {
            return Ok(answer);
        }
        match tokio::time::timeout(timeout, whole(answer, max)).await {
            Err(_) => Err(Box::new(late(timeout))),
            Ok(reply) => Err(Box::new(reply)),
        }
    }

    /// Запрос с заголовками программы. Ошибка — слать его некуда.
    fn prepare(&self, request: Request) -> Result<reqwest::RequestBuilder, Box<Reply>> {
        let Some(site) = &self.site else {
            let why = "адрес MChat не задан в настройках";
            return Err(Box::new(Reply::failed(ReplyKind::Offline, why)));
        };
        if !is_api_path(&request.path) {
            let why = format!("адрес {} не под {API_PREFIX}", request.path);
            return Err(Box::new(Reply::failed(ReplyKind::Reject, why)));
        }
        let query = request
            .query
            .as_ref()
            .map(|query| format!("?{query}"))
            .unwrap_or_default();
        let mut builder = self
            .client
            .request(request.method, format!("{site}{}{query}", request.path))
            .header("Accept", "application/json")
            .header("User-Agent", format!("MixPilotStudio/{}", self.version))
            .header("X-MixPilot-Install", &self.install_id)
            .header("X-MixPilot-Version", &self.version);
        if let Some(token) = &request.token {
            builder = builder.header("Authorization", format!("Bearer {token}"));
        }
        if let Some(key) = &request.key {
            builder = builder.header("Idempotency-Key", key);
        }
        Ok(match request.body {
            Body::Empty => builder,
            Body::Json(body) => builder
                .header("Content-Type", "application/json; charset=utf-8")
                .body(body.to_string()),
            Body::Bytes(body, content_type) => builder.header("Content-Type", content_type).body(body),
        })
    }
}

/// Ответа нет слишком долго.
fn late(timeout: Duration) -> Reply {
    let wait = text::wait(timeout.as_millis() as i64);
    Reply::failed(ReplyKind::Offline, format!("MChat не ответил за {wait}"))
}

/// Запрос не дошёл или ответ оборвался.
fn lost(why: &reqwest::Error) -> Reply {
    let trouble = net_trouble(why);
    let mut reply = Reply::failed(ReplyKind::Offline, format!("нет связи с MChat ({})", trouble.why));
    reply.no_network = trouble.no_network;
    reply
}

/// Дочитать ответ целиком и понять его.
async fn whole(answer: reqwest::Response, max: usize) -> Reply {
    let status = answer.status().as_u16();
    let retry = answer
        .headers()
        .get(RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(retry_after);
    let body = read_up_to(answer, max).await;
    read_reply(status, retry, &body)
}

/// Прочитать тело ответа, но не больше `max` байтов: остальное не нужно.
async fn read_up_to(mut answer: reqwest::Response, max: usize) -> Vec<u8> {
    let mut body = Vec::new();
    while let Ok(Some(chunk)) = answer.chunk().await {
        let left = max.saturating_sub(body.len());
        body.extend_from_slice(&chunk[..chunk.len().min(left)]);
        if chunk.len() >= left {
            break;
        }
    }
    body
}

fn read_reply(status: u16, retry_after: Option<Duration>, body: &[u8]) -> Reply {
    let data: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let answer = |kind, error: String| Reply {
        kind,
        status: Some(status),
        data: data.clone(),
        error,
        retry_after,
        no_network: false,
    };
    match status {
        200..=299 => answer(ReplyKind::Ok, String::new()),
        300..=399 => answer(
            ReplyKind::Offline,
            format!(
                "MChat перенаправляет на другой адрес (HTTP {status}): проверьте адрес сайта в настройках"
            ),
        ),
        401 => answer(ReplyKind::Auth, said(status, &data, body)),
        408 | 425 | 429 | 502 | 503 | 504 => answer(
            ReplyKind::Offline,
            format!("MChat сейчас не принимает ({})", said(status, &data, body)),
        ),
        400..=499 => answer(ReplyKind::Reject, said(status, &data, body)),
        _ => answer(ReplyKind::Later, said(status, &data, body)),
    }
}

/// Что сказал сайт об отказе: поле `error` или `message`, а если их нет — начало ответа без
/// разметки.
fn said(status: u16, data: &Value, body: &[u8]) -> String {
    let words = [
        data.get("error"),
        data.get("message"),
        data.get("error").and_then(|e| e.get("message")),
    ]
    .into_iter()
    .flatten()
    .find_map(|value| {
        value
            .as_str()
            .filter(|text| !text.trim().is_empty())
            .map(String::from)
    })
    .unwrap_or_else(|| without_tags(&String::from_utf8_lossy(body)));
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    match text::cut(&words, 300) {
        "" => format!("HTTP {status}"),
        words => format!("HTTP {status}: {words}"),
    }
}

fn without_tags(html: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in html.chars() {
        match c {
            '<' => inside = true,
            '>' if inside => {
                inside = false;
                out.push(' ');
            }
            _ if !inside => out.push(c),
            _ => {}
        }
    }
    out
}

/// `Retry-After`: секунды или дата.
fn retry_after(value: &str) -> Option<Duration> {
    let value = value.trim();
    let wait = match value.parse::<u64>() {
        Ok(seconds) => Duration::from_secs(seconds),
        Err(_) => {
            let at = chrono::DateTime::parse_from_rfc2822(value).ok()?;
            let ms = at.timestamp_millis() - crate::files::now_ms();
            Duration::from_millis(ms.max(0) as u64)
        }
    };
    Some(wait.min(RETRY_AFTER_MAX))
}

/// Почему запрос не дошёл.
pub struct NetTrouble {
    /// Коротко, словами.
    pub why: String,
    /// Дело в сети этого компьютера, а не в сайте.
    pub no_network: bool,
}

/// Что случилось с запросом, на который ответа нет.
pub fn net_trouble(error: &reqwest::Error) -> NetTrouble {
    use std::error::Error;
    use std::io::ErrorKind;
    let here = |why: &str| NetTrouble {
        why: why.into(),
        no_network: true,
    };
    let there = |why: &str| NetTrouble {
        why: why.into(),
        no_network: false,
    };
    if error.is_timeout() {
        return there("нет ответа");
    }
    let mut source = error.source();
    let mut last = error.to_string();
    while let Some(inner) = source {
        last = inner.to_string();
        // имя сайта ищет система, и её ошибка лежит глубже
        if last.contains("dns error") || last.contains("failed to lookup") {
            return here("адрес не находится");
        }
        if let Some(io) = inner.downcast_ref::<std::io::Error>() {
            return match io.kind() {
                ErrorKind::ConnectionRefused => there("соединение отклонено"),
                ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted | ErrorKind::UnexpectedEof => {
                    there("соединение оборвано")
                }
                ErrorKind::TimedOut => there("нет ответа"),
                ErrorKind::NetworkUnreachable | ErrorKind::NetworkDown => here("нет сети"),
                ErrorKind::HostUnreachable | ErrorKind::AddrNotAvailable => here("компьютер недоступен"),
                _ => there(&io.to_string()),
            };
        }
        source = inner.source();
    }
    if error.is_body() || error.is_decode() {
        return there("соединение оборвано");
    }
    there(&last)
}

/// То же одной строкой.
pub fn net_error(error: &reqwest::Error) -> String {
    net_trouble(error).why
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_plain_paths_under_the_api_are_asked() {
        for good in ["me", "link/start", "results/0b1c-2", "issues/a.b_c~d"] {
            assert!(is_api_path(&format!("{API_PREFIX}{good}")), "{good}");
        }
        for bad in ["", "a/", "a//b", "../me", "a/./b", "me?x=1", "%2e%2e", "я"] {
            assert!(!is_api_path(&format!("{API_PREFIX}{bad}")), "{bad}");
        }
        assert!(!is_api_path("/api/other/me"));
        assert!(!is_api_path(&format!("{API_PREFIX}{}", "x".repeat(400))));
    }

    #[test]
    fn a_refusal_is_told_in_the_words_of_the_site() {
        let reply = read_reply(403, None, br#"{"error":"MixPilot closed"}"#);
        assert_eq!(reply.kind, ReplyKind::Reject);
        assert_eq!(reply.error, "HTTP 403: MixPilot closed");
        let reply = read_reply(500, None, b"<html><h1>Server  Error</h1></html>");
        assert_eq!(
            (reply.kind, reply.error.as_str()),
            (ReplyKind::Later, "HTTP 500: Server Error")
        );
        assert_eq!(read_reply(401, None, b"").kind, ReplyKind::Auth);
        assert_eq!(read_reply(302, None, b"").kind, ReplyKind::Offline);
        let ok = read_reply(200, None, br#"{"a":1}"#);
        assert!(ok.ok());
        assert_eq!(ok.data, json!({ "a": 1 }));
        let busy = read_reply(429, Some(Duration::from_secs(5)), b"{}");
        assert_eq!(busy.kind, ReplyKind::Offline);
        assert_eq!(busy.retry_after, Some(Duration::from_secs(5)));
    }

    #[test]
    fn the_site_may_ask_to_wait() {
        assert_eq!(retry_after("7"), Some(Duration::from_secs(7)));
        assert_eq!(retry_after("99999999"), Some(RETRY_AFTER_MAX));
        assert_eq!(retry_after("Wed, 21 Oct 2015 07:28:00 GMT"), Some(Duration::ZERO));
        assert_eq!(retry_after("скоро"), None);
        assert_eq!(site_address(" https://a.b/ "), Some("https://a.b".into()));
        assert_eq!(site_address(""), None);
        assert_eq!(site_address("mchat"), None);
    }
}
