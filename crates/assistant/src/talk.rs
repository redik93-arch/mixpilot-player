//! Разговор с ИИ: что сказал человек, что ИИ попросил сделать и что программа ему ответила.
//!
//! Сайт MChat разговора не помнит. Программа шлёт его целиком с каждым шагом (запись
//! «mixpilot.agent») и в ответ получает события ([`Event`]): слова по мере того, как ИИ их пишет, и
//! в конце шаг целиком. Попросил ИИ что-то сделать — программа делает и шлёт разговор снова, уже с
//! результатами, пока он не ответит без просьб.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

/// Имя и версия записи, как их ждёт сайт.
pub const SCHEMA: &str = "mixpilot.agent";
pub const VERSION: u64 = 1;
/// Реплика человека длиннее этого не уходит: столько принимает сайт, знаков.
pub const TEXT_MAX: usize = 20_000;
/// Сведения о ленте и результат инструмента не длиннее, знаков.
const STATE_MAX: usize = 40_000;
const RESULT_MAX: usize = 700_000;
const ABOUT_MAX: usize = 16_000;
/// Столько прежних реплик и результатов остаётся, когда разговор стал длинным: план ИИ всегда видит в
/// сведениях о ленте.
const KEPT: usize = 40;
/// Длинный он с этого числа. Лишнее уходит разом, а не с каждой репликой: пока начало разговора
/// прежнее, ИИ читает его из кеша, и это в двадцать раз дешевле, чем заново.
const KEPT_MOST: usize = 80;

/// Просьба ИИ: вызов инструмента.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Call {
    pub id: String,
    pub name: String,
    pub input: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "lowercase")]
pub enum Message {
    /// Человек. `state` — что в это время было на ленте.
    User {
        text: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        state: String,
    },
    /// ИИ. `raw` — ответ, как его дала модель: пока она работает над одной просьбой, её размышления
    /// возвращаются ей без изменений.
    Assistant {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        calls: Vec<Call>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        raw: Vec<Value>,
    },
    /// Что программа ответила на вызов ([`Reply`]).
    Tool {
        id: String,
        name: String,
        text: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        heard: bool,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        later: String,
    },
}

/// Ответ программы на вызов.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reply {
    pub text: String,
    /// В ответе расшифровка: она длинная и нужна ИИ, только пока он составляет план.
    pub heard: bool,
    /// Что останется от ответа со следующей просьбой. Пусто — он весь.
    pub later: String,
}

impl From<String> for Reply {
    fn from(text: String) -> Reply {
        Reply {
            text,
            ..Reply::default()
        }
    }
}

impl From<&str> for Reply {
    fn from(text: &str) -> Reply {
        text.to_string().into()
    }
}

/// Почему ИИ замолчал.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// Сказал всё.
    Done,
    /// Ждёт результатов.
    Calls,
    /// Ответ не поместился.
    TooLong,
    Other,
}

/// Шаг ИИ целиком.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub text: String,
    pub calls: Vec<Call>,
    pub raw: Vec<Value>,
    pub stop: Stop,
    pub model: String,
    /// Сколько стоил шаг, центов США.
    pub cents: f64,
}

/// Событие потока.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Прибавилось слов.
    Text(String),
    /// ИИ начал просить: имя инструмента.
    Tool(String),
    /// ИИ думает, связь жива.
    Alive,
    End(Answer),
    /// Ответа нет: причина для лога.
    Failed(String),
}

impl Event {
    /// Прочитать событие. Незнакомое — `None`: у сайта могли появиться новые.
    pub fn read(line: &Value) -> Option<Event> {
        let text = |key: &str| {
            line.get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        match line.get("t").and_then(Value::as_str)? {
            "text" => Some(Event::Text(text("d"))),
            "tool" => Some(Event::Tool(text("name"))),
            "ping" => Some(Event::Alive),
            "error" => Some(Event::Failed(text("error"))),
            "end" => {
                let list = |key: &str| {
                    line.get(key)
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default()
                };
                Some(Event::End(Answer {
                    text: text("text"),
                    calls: list("calls").iter().filter_map(call).collect(),
                    raw: list("raw"),
                    stop: match text("stop").as_str() {
                        "end_turn" => Stop::Done,
                        "tool_use" => Stop::Calls,
                        "max_tokens" => Stop::TooLong,
                        _ => Stop::Other,
                    },
                    model: text("model"),
                    cents: line.get("cents").and_then(Value::as_f64).unwrap_or(0.0),
                }))
            }
            _ => None,
        }
    }
}

fn call(said: &Value) -> Option<Call> {
    let text = |key: &str| {
        said.get(key)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
    };
    let input = said.get("input").filter(|input| input.is_object());
    Some(Call {
        id: text("id")?.to_string(),
        name: text("name")?.to_string(),
        input: input.cloned().unwrap_or_else(|| Value::Object(Map::new())),
    })
}

/// Разговор.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Talk {
    messages: Vec<Message>,
}

impl Talk {
    pub fn messages(&self) -> &[Message] {
        &self.messages
    }

    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    /// Человек написал. `state` — что сейчас на ленте; прежние такие сведения и планы в прежних
    /// ответах устарели и из разговора уходят. `forget` — план уже есть: расшифровку ИИ, если
    /// понадобится, перечитает по строкам, а с каждым шагом её слать дорого.
    pub fn say(&mut self, text: &str, state: String, forget: bool) {
        for message in &mut self.messages {
            match message {
                Message::User { state, .. } => state.clear(),
                Message::Assistant { raw, .. } => raw.clear(),
                Message::Tool { text, heard, .. } if *heard && forget => {
                    *heard = false;
                    *text = "Здесь была расшифровка. План по ней составлен; нужные строки можно перечитать: read_lines."
                        .into();
                }
                Message::Tool { text, later, .. } if !later.is_empty() => *text = std::mem::take(later),
                Message::Tool { .. } => {}
            }
        }
        self.messages.push(Message::User {
            text: cut(text, TEXT_MAX),
            state: cut(&state, STATE_MAX),
        });
        self.shorten();
    }

    /// Самые старые реплики уходят. Разговор всегда начинается с человека: иначе в нём остались бы
    /// результаты без вызовов.
    fn shorten(&mut self) {
        if self.messages.len() <= KEPT_MOST {
            return;
        }
        let extra = self.messages.len() - KEPT;
        let person = |message: &Message| matches!(message, Message::User { .. });
        let from = self.messages[extra..].iter().position(person).unwrap_or(0) + extra;
        self.messages.drain(..from);
    }

    /// ИИ ответил.
    pub fn answer(&mut self, answer: &Answer) {
        self.messages.push(Message::Assistant {
            text: answer.text.clone(),
            calls: answer.calls.clone(),
            raw: answer.raw.clone(),
        });
    }

    /// Вызов исполнен.
    pub fn result(&mut self, call: &Call, reply: impl Into<Reply>) {
        let Reply { text, heard, later } = reply.into();
        self.messages.push(Message::Tool {
            id: call.id.clone(),
            name: call.name.clone(),
            text: cut(&text, RESULT_MAX),
            heard,
            later,
        });
    }

    /// Разговор, каким он ложится в файл: размышления ИИ нужны только внутри одной просьбы.
    pub fn to_keep(&self) -> Talk {
        let mut talk = self.clone();
        for message in &mut talk.messages {
            if let Message::Assistant { raw, .. } = message {
                raw.clear();
            }
        }
        talk
    }

    /// Ответить `why` на просьбы ИИ, до которых не дошло: программу закрыли раньше. Разговор, в
    /// котором просьба осталась без ответа, сайт не примет.
    pub fn close_calls(&mut self, why: &str) {
        let Some(at) = self
            .messages
            .iter()
            .rposition(|message| matches!(message, Message::Assistant { .. }))
        else {
            return;
        };
        let Message::Assistant { calls, .. } = &self.messages[at] else {
            return;
        };
        let answered = |call: &Call| {
            let rest = self.messages[at..].iter();
            rest.clone()
                .any(|message| matches!(message, Message::Tool { id, .. } if *id == call.id))
        };
        let open: Vec<Call> = calls.iter().filter(|call| !answered(call)).cloned().collect();
        for call in open {
            self.result(&call, why);
        }
    }

    /// Ждёт ли разговор ответа ИИ: последним сказал не он.
    pub fn waits(&self) -> bool {
        self.messages
            .last()
            .is_some_and(|last| !matches!(last, Message::Assistant { .. }))
    }

    /// Запись для сайта. `can` — что эта программа умеет, `about` — справка о ней.
    pub fn record(&self, about: &str, can: &[&str], version: &str, model: Option<&str>) -> Value {
        let messages: Vec<Value> = self.messages.iter().map(sent).collect();
        let mut record = json!({
            "schema": SCHEMA,
            "v": VERSION,
            "app": { "name": "mixpilot-editor", "version": version },
            "about": cut(about, ABOUT_MAX),
            "can": can,
            "messages": messages,
        });
        if let Some(model) = model {
            record["model"] = json!(model);
        }
        record
    }
}

fn sent(message: &Message) -> Value {
    match message {
        Message::User { text, state } if state.is_empty() => json!({ "role": "user", "text": text }),
        Message::User { text, state } => json!({ "role": "user", "text": text, "state": state }),
        Message::Assistant { text, calls, raw } => {
            let mut said = json!({ "role": "assistant", "text": text });
            if !calls.is_empty() {
                said["calls"] = json!(calls);
            }
            if !raw.is_empty() {
                said["raw"] = json!(raw);
            }
            said
        }
        Message::Tool { id, name, text, .. } => {
            json!({ "role": "tool", "id": id, "name": name, "text": text })
        }
    }
}

/// Не больше `max` знаков.
fn cut(text: &str, max: usize) -> String {
    let text = text.trim();
    match text.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", text[..at].trim_end()),
        None => text.to_string(),
    }
}
