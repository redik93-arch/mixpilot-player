//! Страница в настоящем окне Windows. Нужны WebView2 и рабочий стол, поэтому сам тест не идёт:
//!
//! `cargo test -p mixpilot-webview --test page -- --ignored --test-threads=1`
#![cfg(windows)]

use mixpilot_webview::{version, Area, Event, Failure, Host, Page, Place, Setup};
use raw_window_handle::{
    DisplayHandle, HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::num::NonZeroIsize;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowExW, PeekMessageW,
    RegisterClassW, ShowWindow, TranslateMessage, MSG, PM_REMOVE, SW_SHOWNOACTIVATE, WNDCLASSW,
    WS_CLIPCHILDREN, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};

const PAGE: &str = "<!doctype html><title>Пульт</title><body style='background:#123456'>\
    <script>say('page ' + innerWidth + 'x' + innerHeight + ' ' + document.hidden)</script>";
const SCRIPT: &str = "window.say = (line) => window.chrome.webview.postMessage(line); say('script');";

struct Window(HWND);

impl HasWindowHandle for Window {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let raw = Win32WindowHandle::new(NonZeroIsize::new(self.0 .0 as isize).unwrap());
        // SAFETY: окно живо, пока жив `Window`.
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(raw)) })
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: окно создано этим потоком и закрывается один раз.
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

unsafe extern "system" fn handle(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: обычный ответ окна.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// Окно теста — за краем экрана и без фокуса: тест не мешает тому, кто сидит за компьютером. Поэтому
/// показывается оно отдельно: окно, созданное сразу видимым, выходит на передний план.
fn window() -> Window {
    let _ = DisplayHandle::windows();
    let name = w!("MixPilotPageTest");
    // SAFETY: класс и окно создаёт этот поток.
    unsafe {
        let instance = GetModuleHandleW(None).unwrap();
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(handle),
            hInstance: instance.into(),
            lpszClassName: name,
            ..Default::default()
        });
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            name,
            w!("MixPilot page"),
            WS_POPUP | WS_CLIPCHILDREN,
            -8000,
            40,
            900,
            600,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .unwrap();
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        Window(hwnd)
    }
}

/// Крутить цикл сообщений, пока `done` не скажет «да» или не выйдет время.
fn pump(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + limit;
    while Instant::now() < end {
        let mut msg = MSG::default();
        // SAFETY: сообщения этого же потока.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

/// Сервер одной страницы: `/` — страница, остальное — 404.
fn serve() -> (String, Arc<AtomicU32>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let count = Arc::new(AtomicU32::new(0));
    let served = Arc::clone(&count);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut head = [0; 4096];
            let read = stream.read(&mut head).unwrap_or(0);
            let line = String::from_utf8_lossy(&head[..read]).into_owned();
            let (status, body) = if line.starts_with("GET / ") {
                served.fetch_add(1, Ordering::Relaxed);
                ("200 OK", PAGE)
            } else {
                ("404 Not Found", "нет такой страницы")
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (format!("http://127.0.0.1:{port}"), count)
}

fn setup(url: String) -> Setup {
    let folder = std::env::temp_dir().join(format!("mixpilot-webview-test-{}", std::process::id()));
    Setup {
        url,
        script: SCRIPT.into(),
        folder,
        background: [20, 20, 24],
    }
}

/// Ждать события, для которого `wanted` отвечает «да»; остальные печатаются.
fn wait(page: &mut Page, wanted: impl Fn(&Event) -> bool) -> Vec<Event> {
    let mut seen = Vec::new();
    let found = pump(Duration::from_secs(60), || {
        for event in page.events() {
            println!("  {event:?}");
            seen.push(event);
        }
        seen.iter().any(&wanted)
    });
    assert!(found, "не дождались: {seen:?}");
    seen
}

#[test]
#[ignore = "нужны WebView2 и рабочий стол"]
fn a_page_opens_inside_the_window_and_talks_to_it() {
    println!("WebView2 {:?}", version());
    assert!(version().is_some(), "на этом компьютере нет WebView2");
    let window = window();
    let (server, served) = serve();
    let host = Host::of(&window).unwrap();
    let woken = std::rc::Rc::new(std::cell::Cell::new(0));
    let wake = std::rc::Rc::clone(&woken);
    let mut page = Page::open(host, setup(format!("{server}/")), move || {
        wake.set(wake.get() + 1)
    });
    let area = Area {
        left: 10,
        top: 20,
        width: 600,
        height: 400,
    };
    page.place(Place::Aside(area));

    // программа страницы работает раньше самой страницы; страница живёт в своём размере и не
    // считает себя спрятанной, хотя её ещё не видно
    let seen = wait(&mut page, |event| *event == Event::Loaded);
    let lines: Vec<&str> = seen
        .iter()
        .filter_map(|event| match event {
            Event::Message(line) => Some(line.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(lines, ["script", "page 600x400 false"]);
    assert!(woken.get() >= seen.len());
    assert_eq!(served.load(Ordering::Relaxed), 1);

    page.place(Place::Shown(area));
    // SAFETY: окно живо.
    let child = unsafe { FindWindowExW(Some(window.0), None, PCWSTR::null(), PCWSTR::null()) };
    assert!(child.is_ok(), "страница — окно внутри окна");
    page.place(Place::Hidden);
    page.place(Place::Shown(area));

    // страница закрыта — в окне ничего не осталось
    drop(page);
    let gone = pump(Duration::from_secs(10), || {
        // SAFETY: то же.
        unsafe { FindWindowExW(Some(window.0), None, PCWSTR::null(), PCWSTR::null()) }.is_err()
    });
    assert!(gone, "страница осталась в окне");
}

#[test]
#[ignore = "нужны WebView2 и рабочий стол"]
fn an_address_without_an_answer_is_a_failure() {
    let window = window();
    let host = Host::of(&window).unwrap();
    let failed = |event: &Event| matches!(event, Event::Failed(_));

    let (server, _) = serve();
    let mut page = Page::open(host, setup(format!("{server}/mixer.html")), || {});
    page.place(Place::Aside(Area::default()));
    let seen = wait(&mut page, failed);
    assert_eq!(
        seen.last(),
        Some(&Event::Failed(Failure::Address("ответ 404".into())))
    );
    drop(page);

    // порт закрыт сразу после того, как его нашли: на нём никто не слушает
    let free = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut page = Page::open(host, setup(format!("http://127.0.0.1:{free}/")), || {});
    page.place(Place::Aside(Area::default()));
    let seen = wait(&mut page, failed);
    assert_eq!(
        seen.last(),
        Some(&Event::Failed(Failure::Address("нет связи".into())))
    );
}
