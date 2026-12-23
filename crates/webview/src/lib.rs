//! Веб-страница внутри окна MixPilot.
//!
//! Интерфейс Ui24R на экране урока — это страница самого пульта, а она написана для браузера.
//! Показывает её браузер, вложенный в окно программы:
//!
//! - на Windows — Microsoft Edge WebView2. Он входит в Windows 11 и приходит на Windows 10 с
//!   обновлениями; если его нет, страница отвечает [`Failure::NoRuntime`];
//! - на Mac — WebKit, часть самой системы.
//!
//! Страница лежит поверх окна программы. Всё, что программа рисует под ней, не видно, поэтому на
//! время своих окон и списков программа страницу прячет ([`Place::Hidden`]).
//!
//! Всё идёт в потоке окна и ничего не ждёт: [`Page::open`] отвечает сразу, а что стало со
//! страницей, рассказывают события ([`Page::events`]). В других системах страницы нет.

#[cfg(windows)]
mod control;
#[cfg(target_os = "macos")]
mod webkit;

#[cfg(windows)]
pub use control::{version, Page};
#[cfg(target_os = "macos")]
pub use webkit::{version, Page};

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::path::PathBuf;

/// Окно программы, внутри которого живёт страница.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Host(isize);

impl Host {
    /// Ручка окна Windows или вида окна на Mac. У других систем их нет — нет и страницы.
    pub fn of(window: &impl HasWindowHandle) -> Option<Host> {
        match window.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(Host(handle.hwnd.get())),
            RawWindowHandle::AppKit(handle) => Some(Host(handle.ns_view.as_ptr() as isize)),
            _ => None,
        }
    }
}

/// Что открыть.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setup {
    /// Адрес страницы. Уйти с неё можно только на страницы того же сервера.
    pub url: String,
    /// Программа на JavaScript, которая выполняется в каждой странице раньше её собственных.
    /// Строки она шлёт окну через `postMessage` ([`Event::Message`]): на Windows он у
    /// `window.chrome.webview`, на Mac — у `window.webkit.messageHandlers.mixpilot`.
    pub script: String,
    /// Папка, где WebView2 держит своё: кэш и настройки страницы. На Mac место для них выбирает
    /// система, а если папка не задана, страница ничего не хранит.
    pub folder: PathBuf,
    /// Чем залито место страницы, пока она пустая: красный, зелёный, синий.
    pub background: [u8; 3],
}

/// Прямоугольник страницы в пикселях, от левого верхнего угла окна.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

/// Где страница сейчас.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Place {
    /// Не видна и ничего не рисует. Связь у страницы остаётся, поэтому назад она приходит сразу.
    #[default]
    Hidden,
    /// Живёт в своём размере за краем окна: ещё не готова, показывать её рано.
    Aside(Area),
    /// На экране.
    Shown(Area),
}

/// Что случилось со страницей.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Строка от программы страницы ([`Setup::script`]).
    Message(String),
    /// Страница загрузилась.
    Loaded,
    /// Страницы не будет: её закрывают и, если надо, открывают заново.
    Failed(Failure),
    /// Ссылка на чужой сайт или в новое окно: открывать её — дело программы.
    Outside(String),
}

/// Почему страницы нет.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// На компьютере нет WebView2.
    NoRuntime,
    /// Браузер есть, но не запустился: что ответила система.
    Start(String),
    /// По адресу никто не отвечает или отвечает ошибкой: какой.
    Address(String),
    /// Страница работала и остановилась.
    Stopped,
}

/// В других системах страницы нет.
#[cfg(not(any(windows, target_os = "macos")))]
#[derive(Debug)]
pub struct Page {
    failed: bool,
}

#[cfg(not(any(windows, target_os = "macos")))]
impl Page {
    pub fn open(_host: Host, _setup: Setup, _wake: impl Fn() + 'static) -> Page {
        Page { failed: false }
    }

    pub fn place(&self, _place: Place) {}

    pub fn come_back(&self) {}

    pub fn events(&mut self) -> Vec<Event> {
        if std::mem::replace(&mut self.failed, true) {
            Vec::new()
        } else {
            vec![Event::Failed(Failure::NoRuntime)]
        }
    }
}

/// Версия браузера для страницы на этом компьютере.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn version() -> Option<String> {
    None
}

/// Сервер в адресе страницы: `http://192.168.1.10:3001/mixer.html` → `http://192.168.1.10:3001`.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
fn server_of(url: &str) -> Option<&str> {
    let start = url.find("://")? + 3;
    let end = url[start..]
        .find(['/', '?', '#'])
        .map_or(url.len(), |at| start + at);
    (end > start).then(|| &url[..end])
}

/// Остаётся ли страница на своём сервере, если откроет `url`.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
fn stays(page: &str, url: &str) -> bool {
    if url == "about:blank" {
        return true;
    }
    match (server_of(page), server_of(url)) {
        (Some(own), Some(next)) => own.eq_ignore_ascii_case(next),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_stays_on_its_own_server() {
        let page = "http://localhost:3001/mixer.html";
        assert_eq!(server_of(page), Some("http://localhost:3001"));
        assert_eq!(server_of("http://10.0.0.5"), Some("http://10.0.0.5"));
        assert_eq!(server_of("http://10.0.0.5?x=/"), Some("http://10.0.0.5"));
        assert_eq!(server_of("file:///C:/x"), None);
        assert_eq!(server_of("mixer.html"), None);

        assert!(stays(page, "http://localhost:3001/config.html"));
        assert!(stays(page, "HTTP://LocalHost:3001/"));
        assert!(stays(page, "about:blank"));
        assert!(!stays(page, "http://localhost:3000/mixer"));
        assert!(!stays(page, "https://localhost:3001/mixer.html"));
        assert!(!stays(page, "http://localhost:30010/"));
        assert!(!stays(page, "javascript:alert(1)"));
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    #[test]
    fn there_is_no_page_on_other_systems() {
        let setup = Setup {
            url: "http://localhost:3001/mixer.html".into(),
            script: String::new(),
            folder: PathBuf::new(),
            background: [0, 0, 0],
        };
        let mut page = Page::open(Host(0), setup, || {});
        page.place(Place::Shown(Area::default()));
        assert_eq!(page.events(), [Event::Failed(Failure::NoRuntime)]);
        assert_eq!(page.events(), []);
        assert_eq!(version(), None);
    }
}
