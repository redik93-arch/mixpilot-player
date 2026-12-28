//! Чат с ИИ, который нарезает записи: `POST agent` от имени вошедшего человека.
//!
//! Один запрос — один шаг ИИ. Сайт отвечает потоком, по событию JSON на строку: что они значат и что
//! с ними делать, знает `mixpilot-assistant`. Здесь — вход, связь, «Стоп» и слова, которые увидит
//! человек, когда ответа нет. Самого разговора в логе нет: в нём слова людей с записи.

use crate::api::{self, Api, Reply, ReplyKind, Request};
use crate::log::Log;
use crate::text;
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Сколько ждать начала ответа. С разговором уходит и расшифровка записи: на медленном канале это
/// не быстро.
const OPEN: Duration = Duration::from_secs(90);
/// Пока ИИ думает, сайт раз в 10 секунд говорит, что жив. Молчит столько — связь оборвалась.
const SILENCE: Duration = Duration::from_secs(45);
/// Весь шаг: сам сайт ждёт ИИ меньше пяти минут.
const LONGEST: Duration = Duration::from_secs(330);
/// Как часто смотреть, не нажали ли «Стоп».
const LOOK_EVERY: Duration = Duration::from_millis(100);
/// Событие длиннее этого не читаем: самое большое — план с размышлением, десятки килобайт.
const LINE_MAX: usize = 4 * 1024 * 1024;

pub const SAYS_OFFLINE: &str = "Нет интернета. Подключитесь к интернету и попробуйте ещё раз.";
pub const SAYS_NO_SITE: &str = "Нет связи с сайтом MChat. Проверьте интернет и попробуйте ещё раз.";
pub const SAYS_SITE_DOWN: &str = "Сайт MChat сейчас не отвечает. Попробуйте ещё раз через минуту.";
pub const SAYS_NO_ANSWER: &str = "Нет ответа от ИИ. Попробуйте ещё раз чуть позже.";
pub const SAYS_BROKEN: &str = "Связь с сайтом прервалась посреди ответа. Попробуйте ещё раз.";
pub const SAYS_SIGN_IN: &str = "Чтобы говорить с ИИ, войдите через MChat.";
pub const SAYS_NOT_YET: &str = "На сайте MChat этот чат ещё не включён.";
pub const SAYS_TOO_LONG: &str = "Разговор получился слишком длинным. Начните новый.";

/// Спросить следующий шаг. События отдаются в `on` по одному, как приходят. `stop` стал `true` —
/// соединение закрывается, и ИИ тоже останавливается. Ошибка — слова для человека.
pub async fn step(
    api: &Api,
    token: Option<String>,
    record: &Value,
    stop: &AtomicBool,
    log: &Log,
    on: &mut (dyn FnMut(Value) + Send),
) -> Result<(), String> {
    if api.site().is_none() || token.is_none() {
        return Err(SAYS_SIGN_IN.into());
    }
    let started = Instant::now();
    let took = || format!("{:.1} с", started.elapsed().as_secs_f32());
    let stopped = async {
        while !stop.load(Ordering::SeqCst) {
            tokio::time::sleep(LOOK_EVERY).await;
        }
    };
    let request = Request::post("agent")
        .token(token)
        .json(record.clone())
        .timeout(OPEN);
    let work = tokio::time::timeout(LONGEST, async {
        let answer = api.open(request).await.map_err(|reply| {
            log.say(&format!("чат ИИ: сайт отказал за {} — {}", took(), reply.error));
            refused(&reply)
        })?;
        // долго — значит, соединение открылось не с первого раза
        let opened = took();
        read(answer, on).await.map_err(|why| {
            log.say(&format!("чат ИИ: поток оборвался за {} — {why}", took()));
            SAYS_BROKEN.to_string()
        })?;
        log.say(&format!("чат ИИ: шаг за {}, сайт ответил через {opened}", took()));
        Ok(())
    });
    tokio::select! {
        result = work => match result {
            Ok(result) => result,
            Err(_) => {
                log.say(&format!("чат ИИ: шаг не кончился за {}", took()));
                Err(SAYS_NO_ANSWER.into())
            }
        },
        () = stopped => {
            log.say(&format!("чат ИИ: остановлен через {}", took()));
            Ok(())
        }
    }
}

/// Прочитать поток до последнего события. Ошибка — почему он кончился раньше, для лога.
async fn read(mut answer: reqwest::Response, on: &mut (dyn FnMut(Value) + Send)) -> Result<(), String> {
    let mut left: Vec<u8> = Vec::new();
    loop {
        let chunk = tokio::time::timeout(SILENCE, answer.chunk())
            .await
            .map_err(|_| "сайт замолчал".to_string())?
            .map_err(|e| api::net_error(&e))?;
        let Some(chunk) = chunk else {
            return Err("ответ кончился без последнего события".into());
        };
        left.extend_from_slice(&chunk);
        while let Some(end) = left.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = left.drain(..=end).collect();
            let Ok(event) = serde_json::from_slice::<Value>(&line) else {
                continue;
            };
            let last = matches!(event.get("t").and_then(Value::as_str), Some("end" | "error"));
            on(event);
            if last {
                return Ok(());
            }
        }
        if left.len() > LINE_MAX {
            return Err("событие слишком длинное".into());
        }
    }
}

/// Отказ сайта словами.
fn refused(reply: &Reply) -> String {
    let said = text::line(reply.data.get("error"), 300);
    match (reply.kind, reply.status) {
        _ if reply.no_network => SAYS_OFFLINE.into(),
        // до сайта не достучались, или он принял запрос и замолчал
        (ReplyKind::Offline, None) => SAYS_NO_SITE.into(),
        (ReplyKind::Auth, _) => SAYS_SIGN_IN.into(),
        (_, Some(429)) => {
            let wait = reply.retry_after.unwrap_or(Duration::from_secs(60));
            let wait = text::wait(wait.as_millis() as i64);
            format!("Слишком много просьб подряд. Продолжить можно через {wait}.")
        }
        (_, Some(404 | 405)) => SAYS_NOT_YET.into(),
        (_, Some(413)) => SAYS_TOO_LONG.into(),
        // чат закрыт человеку: почему, говорит сайт
        (_, Some(403)) if !said.is_empty() => format!("{}.", said.trim_end_matches('.')),
        (ReplyKind::Reject, _) => {
            let why = if said.is_empty() { &reply.error } else { &said };
            format!("Сайт не принял просьбу: {why}")
        }
        _ => SAYS_SITE_DOWN.into(),
    }
}
