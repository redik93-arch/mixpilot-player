//! Ядро плеера MixPilot.
//!
//! Плеер заменяет REAPER на учебном стенде: играет стемы песни (по одному моно-файлу на канал
//! пульта) в выходы звуковой карты пульта. Здесь нет ни одного обращения к звуковым устройствам:
//! только чтение файлов и сведение. Поэтому ядро собирается и проверяется тестами на любой
//! системе, а драйвер подключается снаружи (см. программу `mixpilot-audio`).

pub mod engine;
pub mod song;
pub mod wav;

pub use engine::{new_engine, Command, Controller, Engine, Shared, Snapshot};
pub use song::{db_to_gain, Clip, ItemSpec, LoadError, Song, SongSpec, Track, TrackSpec};
