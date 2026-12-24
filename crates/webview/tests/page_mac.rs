//! Страница в настоящем окне на Mac. Нужен рабочий стол, поэтому сам тест не идёт:
//!
//! `cargo test -p mixpilot-webview --test page_mac -- --ignored`
//!
//! Окно на Mac живёт только в главном потоке, а обычные тесты идут в других, поэтому этот запускает себя
//! сам (`harness = false`).

#[cfg(target_os = "macos")]
fn main() {
    if std::env::args().any(|arg| arg == "--ignored" || arg == "--include-ignored") {
        mac::run();
    } else {
        println!("страница в окне Mac: нужен рабочий стол, запуск — с ключом --ignored");
    }
}

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
mod mac {
    use mixpilot_webview::{version, Area, Event, Failure, Host, Page, Place, Setup};
    use objc2::rc::{autoreleasepool, Retained};
    use objc2::runtime::NSObjectProtocol;
    use objc2::{define_class, msg_send, MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{
        NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSResponder, NSScreen, NSView,
        NSWindow, NSWindowStyleMask,
    };
    use objc2_foundation::{NSDate, NSDefaultRunLoopMode, NSPoint, NSRect, NSRunLoop, NSSize};
    use raw_window_handle::{
        AppKitWindowHandle, HandleError, HasWindowHandle, RawWindowHandle, WindowHandle,
    };
    use std::cell::Cell;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::ptr::NonNull;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    const PAGE: &str = "<!doctype html><title>Пульт</title><body style='background:#123456'>\
        <script>say('page ' + innerWidth + 'x' + innerHeight)</script>";
    /// Уходит на чужой сайт, в новое окно и на соседнюю страницу своего сервера.
    const LINKS: &str = "<!doctype html><script>\
        setTimeout(() => { location.href = 'http://example.com/away' }, 50);\
        setTimeout(() => { window.open('http://example.com/new') }, 300);\
        setTimeout(() => { location.href = '/' }, 600);</script>";
    const SCRIPT: &str =
        "window.say = (line) => window.webkit.messageHandlers.mixpilot.postMessage(line); say('script');";

    /// Что проверяем и чем.
    type Test = (&'static str, fn(MainThreadMarker));

    define_class!(
        /// Вид окна, как у winit: начало координат слева сверху.
        // SAFETY: у NSView нет требований к наследникам, своего `Drop` нет.
        #[unsafe(super(NSView, NSResponder, objc2::runtime::NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "MixPilotPageTestView"]
        struct Inside;

        // SAFETY: протокол ничего не требует.
        unsafe impl NSObjectProtocol for Inside {}

        impl Inside {
            #[unsafe(method(isFlipped))]
            fn flipped(&self) -> bool {
                true
            }

            #[unsafe(method(acceptsFirstResponder))]
            fn accepts(&self) -> bool {
                true
            }
        }
    );

    struct Window {
        window: Retained<NSWindow>,
        inside: Retained<Inside>,
    }

    impl HasWindowHandle for Window {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            let raw = AppKitWindowHandle::new(NonNull::from(&*self.inside).cast());
            // SAFETY: вид окна жив, пока жив `Window`.
            Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::AppKit(raw)) })
        }
    }

    impl Drop for Window {
        fn drop(&mut self) {
            self.window.close();
        }
    }

    impl Window {
        /// Окно без рамки в правом нижнем углу экрана: видно его краешек. Программа при этом не выходит
        /// вперёд и клавиатуру не забирает — тест не мешает тому, кто сидит за компьютером.
        fn new(main: MainThreadMarker) -> Window {
            let screen = NSScreen::mainScreen(main)
                .expect("у компьютера нет экрана")
                .frame();
            let size = NSSize::new(900.0, 600.0);
            let at = NSPoint::new(
                screen.origin.x + screen.size.width - 24.0,
                screen.origin.y + 24.0 - size.height,
            );
            // SAFETY: вызовы из главного потока; окно закрываем мы сами, и второй раз его никто не
            // освобождает.
            unsafe {
                let window = NSWindow::initWithContentRect_styleMask_backing_defer(
                    NSWindow::alloc(main),
                    NSRect::new(at, size),
                    NSWindowStyleMask::Borderless,
                    NSBackingStoreType::Buffered,
                    false,
                );
                window.setReleasedWhenClosed(false);
                let inside: Retained<Inside> =
                    msg_send![Inside::alloc(main), initWithFrame: NSRect::new(NSPoint::ZERO, size)];
                window.setContentView(Some(&inside));
                window.orderFrontRegardless();
                Window { window, inside }
            }
        }

        fn scale(&self) -> f64 {
            self.window.backingScaleFactor()
        }

        /// Прямоугольник в точках — в пикселях этого экрана.
        fn area(&self, left: i32, top: i32, width: i32, height: i32) -> Area {
            let pixels = |points: i32| (f64::from(points) * self.scale()).round() as i32;
            Area {
                left: pixels(left),
                top: pixels(top),
                width: pixels(width),
                height: pixels(height),
            }
        }

        /// Страница, которая сейчас лежит в окне.
        fn page(&self) -> Option<Retained<NSView>> {
            self.inside.subviews().firstObject()
        }
    }

    /// Крутить цикл событий, пока `done` не скажет «да» или не выйдет время.
    fn pump(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
        let end = Instant::now() + limit;
        while Instant::now() < end {
            autoreleasepool(|_| {
                let soon = NSDate::dateWithTimeIntervalSinceNow(0.005);
                // SAFETY: имя режима — постоянная строка системы.
                NSRunLoop::currentRunLoop().runMode_beforeDate(unsafe { NSDefaultRunLoopMode }, &soon);
            });
            if done() {
                return true;
            }
        }
        false
    }

    /// Сервер двух страниц: `/` и `/links`, остальное — 404. Считает, сколько раз открывали первую.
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
                } else if line.starts_with("GET /links ") {
                    ("200 OK", LINKS)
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

    /// Папки нет — страница ничего не оставит на этом компьютере.
    fn setup(url: String) -> Setup {
        Setup {
            url,
            script: SCRIPT.into(),
            folder: PathBuf::new(),
            background: [20, 20, 24],
        }
    }

    /// Ждать, пока среди событий не найдётся всё, что `wanted` считает нужным.
    fn wait(page: &mut Page, wanted: impl Fn(&[Event]) -> bool) -> Vec<Event> {
        let mut seen = Vec::new();
        let found = pump(Duration::from_secs(30), || {
            for event in page.events() {
                println!("  {event:?}");
                seen.push(event);
            }
            wanted(&seen)
        });
        assert!(found, "не дождались: {seen:?}");
        seen
    }

    fn lines(seen: &[Event]) -> Vec<&str> {
        seen.iter()
            .filter_map(|event| match event {
                Event::Message(line) => Some(line.as_str()),
                _ => None,
            })
            .collect()
    }

    pub fn run() {
        let main = MainThreadMarker::new().expect("тест идёт в главном потоке");
        let app = NSApplication::sharedApplication(main);
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        let tests: [Test; 3] = [
            (
                "страница открывается в окне и говорит с ним",
                a_page_opens_inside_the_window_and_talks_to_it,
            ),
            (
                "ссылки открывает программа, а страница возвращается",
                links_go_to_the_program_and_the_page_comes_back,
            ),
            (
                "адрес без ответа — неудача",
                an_address_without_an_answer_is_a_failure,
            ),
        ];
        println!("WebKit {:?}", version());
        assert!(version().is_some(), "WebKit не назвал свою версию");
        for (name, test) in tests {
            println!("{name}…");
            autoreleasepool(|_| test(main));
            println!("{name}: ok");
        }
    }

    fn a_page_opens_inside_the_window_and_talks_to_it(main: MainThreadMarker) {
        let window = Window::new(main);
        let (server, served) = serve();
        let host = Host::of(&window).unwrap();
        let woken = Rc::new(Cell::new(0));
        let wake = Rc::clone(&woken);
        let mut page = Page::open(host, setup(format!("{server}/")), move || {
            wake.set(wake.get() + 1)
        });
        let area = window.area(10, 20, 600, 400);
        page.place(Place::Aside(area));
        let view = window.page().expect("страницы нет в окне");
        assert!(!view.isHidden());
        assert_eq!(view.frame().origin.x, 900.0, "страница ждёт за краем окна");

        // программа страницы работает раньше самой страницы, а страница живёт в своём размере
        let seen = wait(&mut page, |seen| seen.contains(&Event::Loaded));
        assert_eq!(lines(&seen), ["script", "page 600x400"]);
        assert!(woken.get() >= seen.len());
        assert_eq!(served.load(Ordering::Relaxed), 1);

        page.place(Place::Shown(area));
        let frame = NSRect::new(NSPoint::new(10.0, 20.0), NSSize::new(600.0, 400.0));
        assert_eq!(view.frame(), frame);

        // клавиатура была у страницы, а её спрятали — клавиатура снова у окна
        assert!(window.window.makeFirstResponder(Some(&view)));
        page.place(Place::Hidden);
        assert!(view.isHidden());
        let first = window
            .window
            .firstResponder()
            .and_then(|first| first.downcast::<NSView>().ok());
        assert!(first.is_some_and(|first| first.isEqual(Some(&window.inside))));
        page.place(Place::Shown(area));
        assert!(!view.isHidden());

        // страница закрыта — в окне ничего не осталось
        drop(page);
        assert!(window.page().is_none(), "страница осталась в окне");
    }

    fn links_go_to_the_program_and_the_page_comes_back(main: MainThreadMarker) {
        let window = Window::new(main);
        let (server, served) = serve();
        let host = Host::of(&window).unwrap();
        let mut page = Page::open(host, setup(format!("{server}/links")), || {});
        page.place(Place::Aside(window.area(0, 0, 300, 200)));
        let loads = |seen: &[Event]| seen.iter().filter(|event| **event == Event::Loaded).count();
        let seen = wait(&mut page, |seen| loads(seen) == 2);
        let away = |url: &str| seen.contains(&Event::Outside(url.into()));
        assert!(away("http://example.com/away"), "ссылка на чужой сайт: {seen:?}");
        assert!(away("http://example.com/new"), "новое окно: {seen:?}");
        assert!(!seen.iter().any(|event| matches!(event, Event::Failed(_))));
        assert_eq!(served.load(Ordering::Relaxed), 1);

        page.come_back();
        // страница снова на своём адресе и снова уходит с него
        wait(&mut page, |seen| loads(seen) == 2);
        assert_eq!(served.load(Ordering::Relaxed), 2);
    }

    fn an_address_without_an_answer_is_a_failure(main: MainThreadMarker) {
        let window = Window::new(main);
        let host = Host::of(&window).unwrap();
        let failed = |seen: &[Event]| seen.iter().any(|event| matches!(event, Event::Failed(_)));

        let (server, _) = serve();
        let mut page = Page::open(host, setup(format!("{server}/mixer.html")), || {});
        page.place(Place::Aside(Area::default()));
        let mut seen = wait(&mut page, failed);
        // об этой же ошибке WebKit говорит ещё раз, но программа слышит её однажды
        pump(Duration::from_millis(300), || false);
        seen.extend(page.events());
        assert_eq!(seen, [Event::Failed(Failure::Address("ответ 404".into()))]);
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
        assert_eq!(seen, [Event::Failed(Failure::Address("нет связи".into()))]);
    }
}
