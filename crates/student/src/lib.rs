//! Окно ученика MixPilot: урок звукооператора дома, без пульта, и на стенде с пультом Ui24R и
//! тренажёр «Радиосистемы» — в окне программы вместо страницы браузера. Курс «Звукоредактор» идёт в
//! MixPilot Studio, отдельной программе: отсюда её открывают.
//!
//! Окно ничего не считает само: урок, проверки, пульт и звук ведёт программа MixPilot, а окно
//! говорит с ней так же, как страница ученика в браузере — по WebSocket и HTTP на этом же
//! компьютере ([`link`]). Что показать, решает [`app::StudentApp`] по последнему состоянию
//! программы; вид у окна общий с MixPilot Studio (`mixpilot-ui`).

mod account;
pub mod app;
mod bar;
pub mod channel;
mod courses;
mod effect;
pub mod full_mixer;
pub mod http;
pub mod icon;
mod issue;
mod journal;
mod lesson;
pub mod link;
mod master;
mod media;
pub mod mirror;
pub mod model;
pub mod prefs;
pub mod qr;
mod report;
pub mod rf;
mod screens;
mod selfcheck;
mod stand;
mod steps;
mod studio;
mod tablet;
pub mod timeline;
mod update;
pub mod video;
