//! Тренажёр «Радиосистемы»: модель радиомикрофонов Sennheiser ew 500 G3 (диапазон B, 626–668 МГц) в зале.
//!
//! Тракт: передатчик → эфир и зал → антенна → (бустер, кабель, сплиттер) → аттенюатор → вход базы →
//! диверсити → squelch и pilot → ЧМ-детектор → выход AF → вход пульта. Плюс меню базы EM 500 G3 и
//! передатчика SKM 500 G3, группы частот, сканирование и синхронизация, карта приёма и проверка
//! настройки по пунктам — в том порядке, в каком комплект настраивают на площадке.
//!
//! Площадки (стены, зоны, шум, ТВ-каналы города) и готовые комплекты сюда не зашиты: их отдаёт программа
//! MixPilot (`Pack`), модель считает любую площадку.

pub mod catalog;
pub mod coverage;
pub mod edit;
pub mod freq;
pub mod g3;
pub mod model;
pub mod pack;
pub mod practice;
pub mod propagation;
pub mod sound;
pub mod units;
pub mod venue;

pub use model::{evaluate, Scene, SimResult};
pub use pack::Pack;
