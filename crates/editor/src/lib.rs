//! Редактор звука MixPilot: окно с лентой дорожек, команды монтажа, работа с файлами.
//!
//! Устройство: [`editor::Editor`] хранит открытый проект и умеет всё, что умеет программа, без
//! единого окна — на нём держатся тесты. [`app::EditorApp`] рисует окно и переводит мышь, клавиши
//! и меню в команды [`commands::Command`]. Звук читает, сводит и играет `mixpilot-editor-audio`,
//! сам проект с отменой и сохранением живёт в `mixpilot-editor-core`.
//!
//! Урок: [`lesson::LessonRun`] связывает ход занятия из `mixpilot-editor-lesson` с открытым
//! проектом, экспортом и папкой ученика, тоже без окна. Его показывает панель [`pane::Pane`],
//! а урок-знакомство с окном — подсказки у мест окна, которые отмечает [`anchor`].
//!
//! Программа: [`studio::shell::StudioApp`] ставит вокруг окна редактора вход через MChat, начальный
//! экран с уроками и своими проектами, обновление и журнал. Что редактор показывает о ней и чего
//! просит у неё, описано в [`outer`].

pub mod anchor;
pub mod app;
pub mod ask;
pub mod autosave;
pub mod chat;
pub mod collect;
pub mod commands;
pub mod content;
pub mod delay;
pub mod dialogs;
pub mod drag;
pub mod editor;
pub mod effects;
pub mod helper;
pub mod icon;
pub mod incoming;
pub mod lesson;
pub mod media;
pub mod meters;
pub mod mixer;
pub mod outer;
pub mod pane;
pub mod prefs;
pub mod probe;
pub mod smoke;
pub mod studio;
pub mod timeline;
mod track_delay;
pub mod unpack;
pub mod view;

// Вид окна, текст урока и значки общие с окном ученика: они живут в `mixpilot-ui`, а здесь
// видны под прежними именами. Индикаторы уровня — там же, редактор добавляет к ним свои (`meters`).
pub use mixpilot_ui::{icons, markdown, theme};
