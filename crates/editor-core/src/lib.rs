//! Ядро редактора MixPilot.
//!
//! Редактор заменяет REAPER в курсе «Звукоредактор». Здесь лежит всё, что редактор знает о
//! проекте: дорожки, элементы, маркеры, каждая правка и её отмена, журнал действий и файл проекта.
//! Ни окна, ни звука в ядре нет, поэтому оно целиком проверяется автотестами на любой системе.
//!
//! Экран и уроки с ядром говорят одним способом: называют действие (`Action`) и получают
//! новое состояние проекта.

pub mod action;
pub mod file;
pub mod model;
pub mod session;
pub mod time;

pub use action::{Action, ActionError, Outcome};
pub use model::{
    Channels, Fade, FadeShape, Item, ItemId, Marker, MarkerId, Master, Project, Source, SourceId, Track,
    TrackId, MIN_ITEM_LEN,
};
pub use session::{JournalEntry, JournalEvent, Session};
pub use time::{format_clock, parse_clock, Time, TICKS_PER_SECOND};
