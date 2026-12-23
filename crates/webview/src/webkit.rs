//! WebKit внутри окна на Mac: место на экране и события страницы.
//!
//! Страницу показывает `WKWebView` — браузер самой системы, ставить его не нужно. Он лежит видом поверх
//! вида окна, поэтому место ему задают в точках, а не в пикселях. О странице рассказывает [`Helper`]: его
//! `WKWebView` спрашивает, куда можно уйти, и ему говорит, чем кончилась загрузка.

use crate::{stays, Area, Event, Failure, Host, Place, Setup};
use block2::DynBlock;
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{
    define_class, msg_send, sel, AnyThread, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly,
};
use objc2_app_kit::{NSColor, NSTrackingArea, NSTrackingAreaOptions, NSView};
use objc2_foundation::{
    ns_string, NSBundle, NSError, NSHTTPURLResponse, NSInteger, NSPoint, NSRect, NSSize, NSString,
    NSURLErrorCancelled, NSURLErrorCannotFindHost, NSURLErrorDNSLookupFailed, NSURLErrorDomain,
    NSURLErrorTimedOut, NSURLRequest, NSURL,
};
use objc2_web_kit::{
    WKInactiveSchedulingPolicy, WKNavigation, WKNavigationAction, WKNavigationActionPolicy,
    WKNavigationDelegate, WKNavigationResponse, WKNavigationResponsePolicy, WKScriptMessage,
    WKScriptMessageHandler, WKUIDelegate, WKUserContentController, WKUserScript, WKUserScriptInjectionTime,
    WKWebView, WKWebViewConfiguration, WKWebsiteDataStore, WKWindowFeatures,
};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// Под этим именем программа страницы находит окно: `window.webkit.messageHandlers.mixpilot`.
const DOOR: &str = "mixpilot";
/// Страница видит Safari: незнакомый браузер интерфейс пульта мог бы принять за старый.
const BROWSER: &str = "Version/17.0 Safari/605.1.15";
/// Меню правой кнопки у страницы нет: «Перезагрузить» и «Назад» увели бы ученика с пульта.
const NO_MENU: &str = "addEventListener('contextmenu', (event) => event.preventDefault(), true);";
/// Загрузку прервал ответ [`Helper`]: `WebKitErrorFrameLoadInterruptedByPolicyChange`.
const INTERRUPTED: NSInteger = 102;

/// Версия WebKit на этом компьютере.
pub fn version() -> Option<String> {
    // SAFETY: класс — из WebKit, и часть системы, где он лежит, есть всегда.
    let bundle = unsafe { NSBundle::bundleForClass(WKWebView::class()) };
    let version = bundle.objectForInfoDictionaryKey(ns_string!("CFBundleVersion"))?;
    let version = version.downcast::<NSString>().ok()?;
    Some(version.to_string())
}

/// Страница в окне. Закрывается, когда её больше не держат.
pub struct Page {
    shared: Rc<Shared>,
    /// `None` — страницы нет, и события уже сказали почему.
    web: Option<Web>,
}

impl Page {
    /// Открыть страницу в окне `host`. Зовут из потока окна; `wake` будит окно, когда у страницы
    /// есть события.
    pub fn open(host: Host, setup: Setup, wake: impl Fn() + 'static) -> Page {
        let shared = Rc::new(Shared {
            setup,
            wake: Box::new(wake),
            events: RefCell::default(),
            at: RefCell::default(),
        });
        let web = Web::open(host, &shared);
        match &web {
            Some(web) => web.go(&shared),
            None => shared.tell(Event::Failed(Failure::Start("нет окна для страницы".into()))),
        }
        Page { shared, web }
    }

    /// Поставить страницу. Зовут на каждый кадр: место меняется, только когда оно другое.
    pub fn place(&self, place: Place) {
        if let Some(web) = &self.web {
            web.put(place);
        }
    }

    /// Вернуть страницу на её адрес, если она ушла с него (у пульта есть и страница настроек сети, а
    /// кнопки «назад» в окне нет).
    pub fn come_back(&self) {
        let away = self
            .shared
            .at
            .borrow()
            .as_ref()
            .is_some_and(|at| *at != self.shared.setup.url);
        if let (true, Some(web)) = (away, &self.web) {
            web.go(&self.shared);
        }
    }

    /// Что случилось со страницей с прошлого раза.
    pub fn events(&mut self) -> Vec<Event> {
        self.shared.events.take()
    }
}

/// Общее у окна и [`Helper`]. Держит его [`Page`]; помощник знает его только слабо.
struct Shared {
    setup: Setup,
    wake: Box<dyn Fn()>,
    events: RefCell<Vec<Event>>,
    /// Какой адрес открыт.
    at: RefCell<Option<String>>,
}

impl Shared {
    fn tell(&self, event: Event) {
        self.events.borrow_mut().push(event);
        (self.wake)();
    }

    /// Ссылку, которой не место в окне, открывает программа.
    fn outside(&self, url: String) {
        if url.starts_with("http://") || url.starts_with("https://") {
            self.tell(Event::Outside(url));
        }
    }

    /// Можно ли странице открыть то, что она просит.
    fn lets(&self, action: &WKNavigationAction) -> bool {
        let Some(url) = address(action) else {
            return false;
        };
        // SAFETY: `WKWebView` зовёт помощника в потоке окна. Так же и ниже.
        let frame = unsafe { action.targetFrame() };
        match frame {
            // то, что вложено в страницу, её не уводит
            // SAFETY: см. выше.
            Some(frame) if !unsafe { frame.isMainFrame() } => true,
            Some(_) if stays(&self.setup.url, &url) => {
                *self.at.borrow_mut() = Some(url);
                true
            }
            // чужой сайт или новое окно
            _ => {
                self.outside(url);
                false
            }
        }
    }
}

/// `WKWebView` в окне и всё, что к нему относится.
struct Web {
    host: Retained<NSView>,
    view: Retained<WKWebView>,
    messages: Retained<WKUserContentController>,
    /// Движения мыши для вида окна.
    moves: Retained<NSTrackingArea>,
    /// `WKWebView` держит своего помощника слабо.
    _helper: Retained<Helper>,
    /// Как страница стоит сейчас.
    placed: Cell<Option<Place>>,
}

impl Web {
    fn open(host: Host, shared: &Rc<Shared>) -> Option<Web> {
        let main = MainThreadMarker::new()?;
        // SAFETY: ручку дало окно, и оно живо; дальше вид держит страница.
        let host = unsafe { Retained::retain(host.0 as *mut NSView) }?;
        let helper = Helper::new(Rc::downgrade(shared), main);
        // SAFETY: всё ниже — вызовы из потока окна; методы, которых может не быть в этой системе,
        // сначала ищутся.
        unsafe {
            let setup = WKWebViewConfiguration::new(main);
            if shared.setup.folder.as_os_str().is_empty() {
                setup.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(main));
            }
            setup.setApplicationNameForUserAgent(Some(&NSString::from_str(BROWSER)));
            // спрятанная страница держит связь с пультом своими таймерами, а система усыпляет её через
            // несколько минут, и пульт счёл бы её ушедшей (просить об этом можно с macOS 14)
            let preferences = setup.preferences();
            if preferences.respondsToSelector(sel!(setInactiveSchedulingPolicy:)) {
                preferences.setInactiveSchedulingPolicy(WKInactiveSchedulingPolicy::None);
            }
            let messages = setup.userContentController();
            messages
                .addScriptMessageHandler_name(ProtocolObject::from_ref(&*helper), &NSString::from_str(DOOR));
            for script in [NO_MENU, &shared.setup.script] {
                messages.addUserScript(&WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                    WKUserScript::alloc(main),
                    &NSString::from_str(script),
                    WKUserScriptInjectionTime::AtDocumentStart,
                    false,
                ));
            }

            let view = WKWebView::initWithFrame_configuration(WKWebView::alloc(main), NSRect::ZERO, &setup);
            view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*helper)));
            view.setUIDelegate(Some(ProtocolObject::from_ref(&*helper)));
            view.setAllowsLinkPreview(false);
            let [r, g, b] = shared.setup.background.map(|part| f64::from(part) / 255.0);
            let ground = NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0);
            view.setUnderPageBackgroundColor(Some(&ground));
            if view.respondsToSelector(sel!(setInspectable:)) {
                view.setInspectable(cfg!(debug_assertions));
            }
            view.setHidden(true);
            host.addSubview(&view);

            // Пока клавиатура у страницы, движения мыши система шлёт только ей, и наведение в остальном
            // окне замерло бы. Поэтому вид окна, пока есть страница, получает их ещё и сам.
            let moves = NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                NSRect::ZERO,
                NSTrackingAreaOptions::MouseMoved
                    | NSTrackingAreaOptions::ActiveInKeyWindow
                    | NSTrackingAreaOptions::InVisibleRect,
                Some(&host),
                None,
            );
            host.addTrackingArea(&moves);
            Some(Web {
                host,
                view,
                messages,
                moves,
                _helper: helper,
                placed: Cell::default(),
            })
        }
    }

    /// Открыть адрес страницы.
    fn go(&self, shared: &Shared) {
        match NSURL::URLWithString(&NSString::from_str(&shared.setup.url)) {
            Some(url) => {
                // SAFETY: страница жива, вызов из потока окна. Так же и ниже.
                unsafe { self.view.loadRequest(&NSURLRequest::requestWithURL(&url)) };
            }
            None => shared.tell(Event::Failed(Failure::Address("такого адреса нет".into()))),
        }
    }

    /// Поставить страницу туда, где ей сейчас место.
    fn put(&self, place: Place) {
        if self.placed.replace(Some(place)) == Some(place) {
            return;
        }
        let scale = self
            .host
            .window()
            .map_or(1.0, |window| window.backingScaleFactor());
        let points = |pixels: i32| f64::from(pixels) / scale;
        let (left, area) = match place {
            Place::Hidden => {
                self.take_the_keyboard_back();
                self.view.setHidden(true);
                return;
            }
            Place::Shown(area) => (points(area.left), area),
            Place::Aside(area) => (self.host.bounds().size.width, area),
        };
        let Area {
            top, width, height, ..
        } = area;
        // у вида окна начало слева сверху, как и у нас
        self.view.setFrame(NSRect::new(
            NSPoint::new(left, points(top)),
            NSSize::new(points(width), points(height)),
        ));
        self.view.setHidden(false);
    }

    /// Страницу прячут или закрывают: клавиатура, если она была у страницы, — снова у окна.
    fn take_the_keyboard_back(&self) {
        let Some(window) = self.host.window() else {
            return;
        };
        let at_the_page = window
            .firstResponder()
            .and_then(|first| first.downcast::<NSView>().ok())
            .is_some_and(|first| first.isDescendantOf(&self.view));
        if at_the_page {
            window.makeFirstResponder(Some(&self.host));
        }
    }
}

impl Drop for Web {
    fn drop(&mut self) {
        self.take_the_keyboard_back();
        // SAFETY: страница жива и закрывается один раз, из потока окна.
        unsafe {
            self.view.setNavigationDelegate(None);
            self.view.setUIDelegate(None);
            self.messages
                .removeScriptMessageHandlerForName(&NSString::from_str(DOOR));
            self.view.stopLoading();
        }
        self.host.removeTrackingArea(&self.moves);
        self.view.removeFromSuperview();
    }
}

define_class!(
    /// Кого `WKWebView` спрашивает о странице и кому о ней рассказывает.
    // SAFETY: у NSObject нет требований к наследникам, а своего `Drop` у помощника нет.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "MixPilotPageHelper"]
    #[ivars = Weak<Shared>]
    struct Helper;

    // SAFETY: протокол ничего не требует.
    unsafe impl NSObjectProtocol for Helper {}

    // SAFETY: имена методов и их данные — из WebKit. Так же и ниже.
    unsafe impl WKNavigationDelegate for Helper {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn starting(
            &self,
            _view: &WKWebView,
            action: &WKNavigationAction,
            decide: &DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let lets = self.ivars().upgrade().is_some_and(|shared| shared.lets(action));
            decide.call((if lets {
                WKNavigationActionPolicy::Allow
            } else {
                WKNavigationActionPolicy::Cancel
            },));
        }

        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        fn answered(
            &self,
            _view: &WKWebView,
            response: &WKNavigationResponse,
            decide: &DynBlock<dyn Fn(WKNavigationResponsePolicy)>,
        ) {
            let refusal = refusal(response);
            decide.call((if refusal.is_some() {
                WKNavigationResponsePolicy::Cancel
            } else {
                WKNavigationResponsePolicy::Allow
            },));
            if let Some(answer) = refusal {
                self.tell(Event::Failed(Failure::Address(format!("ответ {answer}"))));
            }
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn finished(&self, _view: &WKWebView, _navigation: Option<&WKNavigation>) {
            self.tell(Event::Loaded);
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn not_reached(&self, _view: &WKWebView, _navigation: Option<&WKNavigation>, error: &NSError) {
            self.broke(error);
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn not_finished(&self, _view: &WKWebView, _navigation: Option<&WKNavigation>, error: &NSError) {
            self.broke(error);
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn stopped(&self, _view: &WKWebView) {
            self.tell(Event::Failed(Failure::Stopped));
        }
    }

    unsafe impl WKUIDelegate for Helper {
        #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        fn new_window(
            &self,
            _view: &WKWebView,
            _setup: &WKWebViewConfiguration,
            action: &WKNavigationAction,
            _features: &WKWindowFeatures,
        ) -> Option<Retained<WKWebView>> {
            if let (Some(shared), Some(url)) = (self.ivars().upgrade(), address(action)) {
                shared.outside(url);
            }
            None
        }
    }

    unsafe impl WKScriptMessageHandler for Helper {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn message(&self, _messages: &WKUserContentController, message: &WKScriptMessage) {
            // SAFETY: `WKWebView` зовёт помощника в потоке окна.
            let (page, body) = unsafe { (message.frameInfo().isMainFrame(), message.body()) };
            // не строка или не сама страница — не наша программа
            if let (true, Ok(line)) = (page, body.downcast::<NSString>()) {
                self.tell(Event::Message(line.to_string()));
            }
        }
    }
);

impl Helper {
    fn new(shared: Weak<Shared>, main: MainThreadMarker) -> Retained<Helper> {
        let this = Helper::alloc(main).set_ivars(shared);
        // SAFETY: обычное начало NSObject.
        unsafe { msg_send![super(this), init] }
    }

    fn tell(&self, event: Event) {
        if let Some(shared) = self.ivars().upgrade() {
            shared.tell(event);
        }
    }

    /// Загрузка кончилась ошибкой.
    fn broke(&self, error: &NSError) {
        if let Some(why) = trouble(error) {
            self.tell(Event::Failed(Failure::Address(why.into())));
        }
    }
}

/// Адрес, который просит страница.
fn address(action: &WKNavigationAction) -> Option<String> {
    // SAFETY: `WKWebView` зовёт помощника в потоке окна.
    let request = unsafe { action.request() };
    Some(request.URL()?.absoluteString()?.to_string())
}

/// Ошибка, которой ответил сервер самой странице: её номер.
fn refusal(response: &WKNavigationResponse) -> Option<NSInteger> {
    // SAFETY: `WKWebView` зовёт помощника в потоке окна.
    let (page, response) = unsafe { (response.isForMainFrame(), response.response()) };
    let response = response.downcast::<NSHTTPURLResponse>().ok()?;
    let status = response.statusCode();
    (page && status >= 400).then_some(status)
}

/// Почему страница не загрузилась. `None` — так и надо: вместо неё уже открывается другая, или её
/// остановил ответ сервера, о котором уже сказано.
fn trouble(error: &NSError) -> Option<&'static str> {
    // SAFETY: имя вида ошибок — постоянная строка системы.
    let network = unsafe { NSURLErrorDomain };
    let code = error.code();
    if !error.domain().isEqualToString(network) {
        return (code != INTERRUPTED).then_some("нет связи");
    }
    if code == NSURLErrorCancelled {
        None
    } else if code == NSURLErrorCannotFindHost || code == NSURLErrorDNSLookupFailed {
        Some("такого адреса нет")
    } else if code == NSURLErrorTimedOut {
        Some("ответа нет слишком долго")
    } else {
        Some("нет связи")
    }
}
