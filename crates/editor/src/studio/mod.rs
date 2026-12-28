//! Самостоятельная Studio: вход через MChat, начальный экран с уроками курса и своими проектами,
//! обновление, записи уроков и журнал — вокруг того же окна редактора.
//!
//! Окно редактора ([`crate::app::EditorApp`]) о входе и сайте не знает: оно показывает проект и ведёт
//! урок. Какой экран сейчас виден, решает [`shell::StudioApp`]: она берёт у
//! [`mixpilot_mchat::cloud::Cloud`] то, что известно от сайта, и отдаёт ему команды.
//!
//! Без этого слоя редактор запускается по-прежнему: `mixpilot-editor --lesson <папка>` ведёт один
//! урок по настройкам MixPilot.

mod chat;
pub mod course;
mod home;
pub mod recent;
pub mod results;
pub mod settings;
pub mod shell;
mod sign_in;
pub mod single;
mod windows;
