//! Уроки редактора MixPilot.
//!
//! Урок курса «Звукоредактор» — файл `lesson.yaml` (или `lesson.native.yaml`, текст того же урока
//! для этого редактора): шаги с заданиями и проверки к каждому шагу.
//! Здесь лежит всё, что редактор делает с уроком, кроме окна: чтение файла урока, проверки по
//! проекту и по готовому файлу, ход занятия с подсказками и тестами, решение преподавателя на
//! ленте ученика, отчёт и итог для MChat.
//! Окна здесь нет, поэтому уроки целиком проверяются автотестами на любой системе.

pub mod checks;
pub mod data;
pub mod fmt;
pub mod ghost;
pub mod lesson;
pub mod report;
pub mod session;
pub mod stamp;

pub use lesson::{
    Anchor, Check, CheckKind, Lesson, LessonError, Question, Severity, Slide, Step, View, When,
};
