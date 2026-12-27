//! Ядро редактора MixPilot.
//!
//! Здесь лежит всё, что редактор знает о проекте: дорожки, элементы, маркеры, каждая правка и её
//! отмена, журнал действий и файл проекта. Ни окна, ни звука в ядре нет, поэтому оно целиком
//! проверяется автотестами на любой системе.
//!
//! Экран и уроки с ядром говорят одним способом: называют действие (`Action`) и получают
//! новое состояние проекта.

pub mod action;
pub mod effect;
pub mod file;
pub mod model;
pub mod session;
pub mod time;

pub use action::{Action, ActionError, ItemGain, NewItem, NewTrack, Outcome, GAIN_MAX_DB, GAIN_MIN_DB};
pub use effect::{
    Band, BandKind, Compressor, DeEsser, Denoise, Effect, EffectKind, EffectType, Equalizer, Gate, Limiter,
    NoiseProfile, Param, Reverb, ReverbKind,
};
pub use model::{
    envelope_db, ChainOf, Channels, EffectId, EnvPoint, Fade, FadeShape, Item, ItemId, Marker, MarkerId,
    Master, Project, Source, SourceId, Track, TrackId, ENVELOPE_MAX_DB, ENVELOPE_MIN_DB, MIN_ITEM_LEN,
    TRACK_DELAY_MAX,
};
pub use session::{JournalEntry, JournalEvent, Session};
pub use time::{format_clock, parse_clock, Time, TICKS_PER_SECOND};
