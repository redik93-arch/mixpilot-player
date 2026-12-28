//! MixPilot Studio и сайт MChat.
//!
//! Всё, чем самостоятельная программа связана с внешним миром, живёт здесь, без окна:
//!
//! * [`account`] и [`signin`] — кто занимается на этом компьютере и вход через MChat по коду;
//! * [`outbox`] — очередь отправки: итоги уроков и обращения уходят, когда есть связь;
//! * [`courses`] — задания из курсов MChat;
//! * [`journal`], [`scrub`], [`upload`] — журнал работы без личного и его отправка;
//! * [`log`] и [`issue`] — текстовый лог на компьютере и «Сообщить о проблеме»;
//! * [`update`] — проверка и скачивание новой версии;
//! * [`media`] — записи к урокам из хранилища;
//! * [`ask`] — вопрос ИИ из урока;
//! * [`agent`] — чат с ИИ, который нарезает записи, а [`ears`] — слух, которым Studio их слушает.
//!
//! Собирает это вместе [`cloud::Cloud`]: у него свои потоки, а окно спрашивает состояние и отдаёт
//! команды. С сайтом говорит один клиент HTTP ([`api::Api`]): все запросы идут в одном соединении.
//!
//! Адреса и записи описаны в документации MixPilot и MChat; ключей и паролей в программе нет, а
//! права у каждого запроса — того человека, который вошёл.

pub mod account;
pub mod agent;
pub mod api;
pub mod ask;
pub mod cloud;
pub mod courses;
pub mod ears;
mod fetch;
pub mod files;
pub mod install;
pub mod issue;
pub mod journal;
pub mod log;
pub mod media;
pub mod outbox;
pub mod scrub;
pub mod signin;
pub mod system;
pub mod text;
pub mod update;
pub mod upload;

use serde_json::Value;
use std::sync::Arc;

/// Чем будить окно, когда состояние сменилось.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// Что случилось в одной части программы и нужно другой. Разбирает это [`cloud::Cloud`].
#[derive(Debug, Clone)]
pub enum Event {
    /// Сайт рассказал о человеке: в ответе задания из курсов.
    Me { user_id: String, data: Value },
    /// Элемент очереди доставлен или отвергнут.
    Settled {
        item: Box<outbox::Item>,
        outcome: outbox::Outcome,
    },
    /// Сайт не принял токен этого человека.
    Refused { user_id: String },
}

pub type Events = tokio::sync::mpsc::UnboundedSender<Event>;

/// Как программа называет себя сайту в записях и при входе.
pub const APP_NAME: &str = "mixpilot-editor";

/// Замок, который переживает панику в другом потоке: состояние под ним — простые значения, и
/// лучше показать их, чем остановить программу с открытым проектом.
pub(crate) fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|broken| broken.into_inner())
}
