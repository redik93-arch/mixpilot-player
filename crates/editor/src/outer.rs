//! Программа вокруг окна редактора.
//!
//! Редактор умеет работать сам по себе: так его проверяют тесты и так он ведёт урок по ключу
//! `--lesson`. У самостоятельной Studio ([`crate::studio`]) вокруг него вход, начальный экран и связь с
//! сайтом. Она говорит редактору, что показать в строке меню и на панели урока ([`Outer`]), а
//! редактор отвечает, чего захотел человек ([`Wish`]).

use crate::theme;
use egui::Color32;

/// Что окно редактора показывает о программе вокруг него.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outer {
    /// Подпись кнопки обновления в строке меню. `None` — новой версии нет.
    pub update: Option<String>,
    /// Что стало с итогом законченного урока.
    pub delivery: Option<Delivery>,
    /// Поверх редактора открыто окно программы: клавиши редактора молчат, подсказки урока убраны.
    pub covered: bool,
    /// Название и версия программы для меню «Справка».
    pub about: String,
    /// Кто вошёл через MChat — там же.
    pub person: Option<String>,
}

/// Строка об итоге урока на пути в MChat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    pub text: String,
    pub tone: Tone,
}

/// Каким цветом сказать.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// Дело идёт своим чередом.
    Plain,
    Good,
    /// Нужно внимание человека или связь.
    Warning,
    Bad,
}

impl Tone {
    pub fn color(self) -> Color32 {
        match self {
            Tone::Plain => theme::text_dim(),
            Tone::Good => theme::ok(),
            Tone::Warning => theme::warning(),
            Tone::Bad => theme::error(),
        }
    }
}

/// Куда уходят из редактора.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leave {
    /// На начальный экран.
    Home,
    /// Программа закроется и откроется новой версией.
    Update,
}

/// Чего захотел человек в окне редактора.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wish {
    /// Окно «Сообщить о проблеме».
    Report,
    /// Окно обновления.
    Updates,
    /// Уйти. Урок к этому времени закончен, о несохранённом спросили.
    Leave(Leave),
}
