//! Вопрос ИИ из урока: `POST ask` от имени вошедшего человека.
//!
//! Запись «mixpilot.ask» (урок, шаг, переписка) собирает урок, правила ответа («только о звуке и о
//! программе») и ключ ИИ живут на сайте. Здесь — вход, связь и слова, которые увидит ученик, когда
//! ответа нет.

use crate::api::{Api, ReplyKind, Request};
use crate::log::Log;
use crate::text;
use serde_json::Value;
use std::time::{Duration, Instant};

/// Сколько ждать сайт: сам он ждёт модель 45 секунд.
const TIMEOUT: Duration = Duration::from_secs(60);
/// Ответ ИИ — несколько абзацев; больше этого не читаем.
const REPLY_MAX: usize = 256 * 1024;

pub const SAYS_OFFLINE: &str = "Нет интернета. Подключитесь к интернету и спросите ещё раз.";
pub const SAYS_NO_SITE: &str = "Нет связи с сайтом MChat. Проверьте интернет и спросите ещё раз.";
pub const SAYS_NO_ANSWER: &str = "Нет ответа от сервера ИИ. Спросите ещё раз чуть позже.";
pub const SAYS_SIGN_IN: &str = "Чтобы спрашивать ИИ, войдите через MChat.";
pub const SAYS_CLOSED: &str = "Раздел «Обучение» в MChat вам недоступен, поэтому спросить ИИ нельзя.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Text {
        text: String,
        /// Вопрос не о звуке и не о программе: ответ — вежливый отказ.
        off_topic: bool,
    },
    /// Ответа нет; почему — словами для ученика.
    Failed(String),
}

/// Спросить. Что бы ни случилось, ответ годится для экрана.
pub async fn ask(api: &Api, token: Option<String>, question: &Value, log: &Log) -> Answer {
    if api.site().is_none() || token.is_none() {
        return Answer::Failed(SAYS_SIGN_IN.into());
    }
    let started = Instant::now();
    let request = Request::post("ask")
        .token(token)
        .json(question.clone())
        .timeout(TIMEOUT)
        .reply_max(REPLY_MAX);
    let reply = api.send(request).await;
    let took = format!("{:.1} с", started.elapsed().as_secs_f32());
    if reply.ok() {
        let text = reply.data.get("answer").and_then(Value::as_str).unwrap_or("");
        if text.trim().is_empty() {
            log.say(&format!("вопрос ИИ: сайт ответил без текста ответа за {took}"));
            return Answer::Failed(SAYS_NO_ANSWER.into());
        }
        log.say(&format!("вопрос ИИ: ответ за {took}"));
        return Answer::Text {
            text: text.to_string(),
            off_topic: reply.data.get("offTopic") == Some(&Value::Bool(true)),
        };
    }
    log.say(&format!("вопрос ИИ: ответа нет за {took} — {}", reply.error));
    Answer::Failed(match (reply.kind, reply.status) {
        _ if reply.no_network => SAYS_OFFLINE.into(),
        // до сайта не достучались, или он принял вопрос и замолчал
        (ReplyKind::Offline, None) => SAYS_NO_SITE.into(),
        (ReplyKind::Auth, _) => SAYS_SIGN_IN.into(),
        (_, Some(429)) => {
            let wait = reply.retry_after.unwrap_or(Duration::from_secs(60));
            format!(
                "Слишком много вопросов подряд. Спросите снова через {}.",
                text::wait(wait.as_millis() as i64)
            )
        }
        (_, Some(403)) => SAYS_CLOSED.into(),
        // адреса ещё нет на сайте — то же, что нет ответа
        (_, Some(404)) => SAYS_NO_ANSWER.into(),
        (ReplyKind::Reject, _) => {
            let said = text::line(reply.data.get("error"), 300);
            format!(
                "Вопрос не отправился: {}",
                if said.is_empty() { &reply.error } else { &said }
            )
        }
        _ => SAYS_NO_ANSWER.into(),
    })
}
