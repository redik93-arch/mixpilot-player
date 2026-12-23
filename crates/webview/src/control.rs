//! WebView2 внутри окна: запуск, место на экране, события страницы.
//!
//! Запуск идёт в два шага, и оба отвечают через цикл сообщений окна: сначала WebView2 запускает свой
//! браузер, потом кладёт в окно страницу. Всё, что окно решило за это время, страница получает,
//! когда появится: место лежит в [`Shared::place`], а закрытую страницу обработчики не находят.

use crate::{stays, Area, Event, Failure, Host, Place, Setup};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    CreateCoreWebView2EnvironmentWithOptions, GetAvailableCoreWebView2BrowserVersionString, ICoreWebView2,
    ICoreWebView2Controller, ICoreWebView2Controller2, ICoreWebView2Environment,
    ICoreWebView2EnvironmentOptions, ICoreWebView2NavigationCompletedEventArgs,
    ICoreWebView2NavigationCompletedEventArgs2, ICoreWebView2Settings3, ICoreWebView2Settings4,
    ICoreWebView2Settings5, ICoreWebView2Settings6, ICoreWebView2Settings8, COREWEBVIEW2_COLOR,
    COREWEBVIEW2_KEY_EVENT_KIND, COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN,
    COREWEBVIEW2_PROCESS_FAILED_KIND, COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED, COREWEBVIEW2_WEB_ERROR_STATUS,
    COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED, COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED,
    COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT,
};
use webview2_com::{
    AcceleratorKeyPressedEventHandler, AddScriptToExecuteOnDocumentCreatedCompletedHandler, CoTaskMemPWSTR,
    CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, NavigationCompletedEventHandler,
    NavigationStartingEventHandler, NewWindowRequestedEventHandler, ProcessFailedEventHandler,
    WebMessageReceivedEventHandler,
};
use windows::core::{Error, Interface, Result, BOOL, HRESULT, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, E_POINTER, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus, VK_F4};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetWindowRect, IsChild, PostMessageW, SC_CLOSE, WM_SYSCOMMAND,
};

/// С какой версии WebView2 окно согласно работать. Без этого загрузчик просит версию не старше
/// своей, а на компьютере без интернета WebView2 не обновляется. Всё, что появилось позже
/// (`ICoreWebView2Settings8` и другие), окно берёт, только если оно есть.
const OLDEST: &str = "100.0.1185.39";
/// Спрятанная страница держит связь с пультом своими таймерами. Edge через пять минут будит таймеры
/// спрятанной страницы раз в минуту, и пульт счёл бы её ушедшей.
const ARGUMENTS: &str = "--disable-background-timer-throttling";

/// Версия WebView2 на этом компьютере; `None` — его нет.
pub fn version() -> Option<String> {
    let found = text(|value| {
        // SAFETY: строку выделяет и отдаёт WebView2, освобождает её `text`.
        unsafe { GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), value) }
    });
    found.ok().filter(|version| !version.is_empty())
}

/// Страница в окне. Закрывается, когда её больше не держат.
pub struct Page {
    shared: Rc<Shared>,
}

impl Page {
    /// Открыть страницу в окне `host`. Зовут из потока окна; `wake` будит окно, когда у страницы
    /// есть события.
    pub fn open(host: Host, setup: Setup, wake: impl Fn() + 'static) -> Page {
        let shared = Rc::new(Shared {
            window: HWND(host.0 as *mut _),
            setup,
            wake: Box::new(wake),
            events: RefCell::default(),
            control: RefCell::default(),
            place: Cell::default(),
            at: RefCell::default(),
        });
        if let Err(error) = start(&shared) {
            shared.not_started(&error);
        }
        Page { shared }
    }

    /// Поставить страницу. Зовут на каждый кадр: место меняется, только когда оно другое.
    pub fn place(&self, place: Place) {
        self.shared.place.set(place);
        self.shared.put();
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
        if let (true, Some(control)) = (away, self.shared.control()) {
            // SAFETY: страница жива, вызов из потока окна.
            let _ = unsafe { control.view.Navigate(&HSTRING::from(&self.shared.setup.url)) };
        }
    }

    /// Что случилось со страницей с прошлого раза.
    pub fn events(&mut self) -> Vec<Event> {
        self.shared.events.take()
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        if let Some(control) = self.shared.control.take() {
            self.shared.take_the_keyboard_back();
            // SAFETY: страница жива и закрывается один раз, из потока окна.
            let _ = unsafe { control.controller.Close() };
        }
    }
}

/// Страница, которую WebView2 положил в окно.
#[derive(Clone)]
struct Control {
    controller: ICoreWebView2Controller,
    view: ICoreWebView2,
    /// Как она стоит сейчас.
    placed: Rc<Cell<Option<Place>>>,
    /// Где стояло окно: списки и подсказки страницы Windows ставит от этого места.
    window_at: Rc<Cell<(i32, i32)>>,
}

/// Общее у окна и обработчиков WebView2. Держит его [`Page`]; обработчики знают его только слабо.
struct Shared {
    window: HWND,
    setup: Setup,
    wake: Box<dyn Fn()>,
    events: RefCell<Vec<Event>>,
    control: RefCell<Option<Control>>,
    place: Cell<Place>,
    /// Какой адрес открыт.
    at: RefCell<Option<String>>,
}

impl Shared {
    fn control(&self) -> Option<Control> {
        self.control.borrow().clone()
    }

    fn tell(&self, event: Event) {
        self.events.borrow_mut().push(event);
        (self.wake)();
    }

    fn not_started(&self, error: &Error) {
        let missing = error.code() == HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0);
        self.tell(Event::Failed(if missing {
            Failure::NoRuntime
        } else {
            Failure::Start(format!(
                "{} ({:#010x})",
                error.message().trim_end(),
                error.code().0
            ))
        }));
    }

    /// Ссылку, которой не место в окне, открывает программа.
    fn outside(&self, url: String) {
        if url.starts_with("http://") || url.starts_with("https://") {
            self.tell(Event::Outside(url));
        }
    }

    /// Поставить страницу туда, где ей сейчас место.
    fn put(&self) {
        let Some(control) = self.control() else {
            return;
        };
        let place = self.place.get();
        if control.placed.get() != Some(place) {
            control.placed.set(Some(place));
            let area = match place {
                Place::Hidden => None,
                Place::Shown(area) => Some(area),
                Place::Aside(area) => Some(Area {
                    left: self.width(),
                    ..area
                }),
            };
            // SAFETY: страница жива, вызовы из потока окна.
            unsafe {
                if let Some(area) = area {
                    let _ = control.controller.SetBounds(RECT {
                        left: area.left,
                        top: area.top,
                        right: area.left + area.width,
                        bottom: area.top + area.height,
                    });
                } else {
                    self.take_the_keyboard_back();
                }
                let _ = control.controller.SetIsVisible(area.is_some());
            }
        }
        let at = self.window_at();
        if control.window_at.replace(at) != at {
            // SAFETY: то же.
            let _ = unsafe { control.controller.NotifyParentWindowPositionChanged() };
        }
    }

    /// Ширина окна без рамки.
    fn width(&self) -> i32 {
        let mut rect = RECT::default();
        // SAFETY: окно живо, пока жива страница.
        match unsafe { GetClientRect(self.window, &mut rect) } {
            Ok(()) => rect.right,
            Err(_) => i32::from(i16::MAX) / 2,
        }
    }

    fn window_at(&self) -> (i32, i32) {
        let mut rect = RECT::default();
        // SAFETY: то же.
        match unsafe { GetWindowRect(self.window, &mut rect) } {
            Ok(()) => (rect.left, rect.top),
            Err(_) => (0, 0),
        }
    }

    /// Страницу прячут или закрывают: клавиатура, если она была у страницы, — снова у окна.
    fn take_the_keyboard_back(&self) {
        // SAFETY: вызовы из потока окна; окно живо, пока жива страница.
        unsafe {
            if IsChild(self.window, GetFocus()).as_bool() {
                let _ = SetFocus(Some(self.window));
            }
        }
    }
}

/// Шаг первый: браузер WebView2 со своей папкой.
fn start(shared: &Rc<Shared>) -> Result<()> {
    let options = CoreWebView2EnvironmentOptions::default();
    // SAFETY: настройки ещё никому не отданы.
    unsafe {
        options.set_target_compatible_browser_version(OLDEST.to_owned());
        options.set_additional_browser_arguments(ARGUMENTS.to_owned());
    }
    let page = Rc::downgrade(shared);
    let ready =
        CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |result, environment| {
            if let Some(shared) = page.upgrade() {
                let made = result
                    .and_then(|()| environment.ok_or_else(|| Error::from(E_POINTER)))
                    .and_then(|environment| lay(&shared, &environment));
                if let Err(error) = made {
                    shared.not_started(&error);
                }
            }
            Ok(())
        }));
    // SAFETY: поток окна — однопоточный, как нужно WebView2. Цикл окна уже попросил у Windows то же,
    // тогда вызов ничего не меняет.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            &HSTRING::from(shared.setup.folder.as_os_str()),
            &ICoreWebView2EnvironmentOptions::from(options),
            &ready,
        )
    }
}

/// Шаг второй: страница в окне.
fn lay(shared: &Rc<Shared>, environment: &ICoreWebView2Environment) -> Result<()> {
    let page = Rc::downgrade(shared);
    let ready = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |result, controller| {
        let Some(shared) = page.upgrade() else {
            // пока страница открывалась, она стала не нужна
            if let Some(controller) = controller {
                // SAFETY: страница жива и закрывается один раз.
                let _ = unsafe { controller.Close() };
            }
            return Ok(());
        };
        let made = result
            .and_then(|()| controller.ok_or_else(|| Error::from(E_POINTER)))
            .and_then(|controller| open(&shared, controller));
        if let Err(error) = made {
            shared.not_started(&error);
        }
        Ok(())
    }));
    // SAFETY: окно живо, пока жива страница.
    unsafe { environment.CreateCoreWebView2Controller(shared.window, &ready) }
}

/// Страница в окне: настроить, поставить на место и открыть адрес.
fn open(shared: &Rc<Shared>, controller: ICoreWebView2Controller) -> Result<()> {
    // SAFETY: страница жива, вызовы из потока окна.
    let view = unsafe { controller.CoreWebView2()? };
    settle(&view, &controller, shared.setup.background)?;
    listen(shared, &view, &controller)?;
    *shared.control.borrow_mut() = Some(Control {
        controller,
        view: view.clone(),
        placed: Rc::default(),
        window_at: Rc::default(),
    });
    shared.put();
    let url = HSTRING::from(&shared.setup.url);
    if shared.setup.script.is_empty() {
        // SAFETY: то же.
        return unsafe { view.Navigate(&url) };
    }
    // адрес открывается, когда программа страницы уже на месте
    let added = {
        let view = view.clone();
        AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |result, _| {
            result?;
            // SAFETY: то же.
            unsafe { view.Navigate(&url) }
        }))
    };
    // SAFETY: то же.
    unsafe { view.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(&shared.setup.script), &added) }
}

/// Страница ведёт себя как часть окна, а не как браузер: без масштаба, меню правой кнопки, F5 и
/// поиска по странице, без своих окон с вопросами и без проверки адреса пульта на сайте Microsoft.
fn settle(view: &ICoreWebView2, controller: &ICoreWebView2Controller, [r, g, b]: [u8; 3]) -> Result<()> {
    // SAFETY: страница жива, вызовы из потока окна.
    unsafe {
        let settings = view.Settings()?;
        settings.SetAreDefaultContextMenusEnabled(false)?;
        settings.SetAreDefaultScriptDialogsEnabled(false)?;
        settings.SetAreDevToolsEnabled(cfg!(debug_assertions))?;
        settings.SetAreHostObjectsAllowed(false)?;
        settings.SetIsBuiltInErrorPageEnabled(false)?;
        settings.SetIsStatusBarEnabled(false)?;
        settings.SetIsZoomControlEnabled(false)?;
        if let Ok(settings) = settings.cast::<ICoreWebView2Settings3>() {
            settings.SetAreBrowserAcceleratorKeysEnabled(false)?;
        }
        if let Ok(settings) = settings.cast::<ICoreWebView2Settings4>() {
            settings.SetIsGeneralAutofillEnabled(false)?;
            settings.SetIsPasswordAutosaveEnabled(false)?;
        }
        if let Ok(settings) = settings.cast::<ICoreWebView2Settings5>() {
            settings.SetIsPinchZoomEnabled(false)?;
        }
        if let Ok(settings) = settings.cast::<ICoreWebView2Settings6>() {
            settings.SetIsSwipeNavigationEnabled(false)?;
        }
        if let Ok(settings) = settings.cast::<ICoreWebView2Settings8>() {
            settings.SetIsReputationCheckingRequired(false)?;
        }
        if let Ok(controller) = controller.cast::<ICoreWebView2Controller2>() {
            controller.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR {
                A: 255,
                R: r,
                G: g,
                B: b,
            })?;
        }
    }
    Ok(())
}

/// Слушать страницу. Обработчики живут вместе с ней, поэтому их номера не нужны.
fn listen(shared: &Rc<Shared>, view: &ICoreWebView2, controller: &ICoreWebView2Controller) -> Result<()> {
    let mut token = 0;
    let page = Rc::downgrade(shared);
    let starting = NavigationStartingEventHandler::create(Box::new(move |_, args| {
        let (Some(shared), Some(args)) = (page.upgrade(), args) else {
            return Ok(());
        };
        // SAFETY: события приходят в поток окна, их данные живы до конца обработчика. Так же и ниже.
        let url = text(|value| unsafe { args.Uri(value) })?;
        if stays(&shared.setup.url, &url) {
            *shared.at.borrow_mut() = Some(url);
        } else {
            // SAFETY: см. выше.
            unsafe { args.SetCancel(true)? };
            shared.outside(url);
        }
        Ok(())
    }));
    let page = Rc::downgrade(shared);
    let completed = NavigationCompletedEventHandler::create(Box::new(move |_, args| {
        if let (Some(shared), Some(args)) = (page.upgrade(), args) {
            match address_error(&args)? {
                Loading::Done => shared.tell(Event::Loaded),
                Loading::Replaced => {}
                Loading::Failed(why) => shared.tell(Event::Failed(Failure::Address(why))),
            }
        }
        Ok(())
    }));
    let page = Rc::downgrade(shared);
    let message = WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
        if let (Some(shared), Some(args)) = (page.upgrade(), args) {
            // не строка — не наша программа
            // SAFETY: см. выше.
            if let Ok(line) = text(|value| unsafe { args.TryGetWebMessageAsString(value) }) {
                shared.tell(Event::Message(line));
            }
        }
        Ok(())
    }));
    let page = Rc::downgrade(shared);
    let new_window = NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
        if let (Some(shared), Some(args)) = (page.upgrade(), args) {
            // SAFETY: см. выше.
            unsafe { args.SetHandled(true)? };
            // SAFETY: см. выше.
            shared.outside(text(|value| unsafe { args.Uri(value) })?);
        }
        Ok(())
    }));
    let page = Rc::downgrade(shared);
    let failed = ProcessFailedEventHandler::create(Box::new(move |_, args| {
        if let (Some(shared), Some(args)) = (page.upgrade(), args) {
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            // SAFETY: см. выше.
            unsafe { args.ProcessFailedKind(&mut kind)? };
            // остальные процессы WebView2 поднимает сам
            if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED
                || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
            {
                shared.tell(Event::Failed(Failure::Stopped));
            }
        }
        Ok(())
    }));
    let page = Rc::downgrade(shared);
    let key = AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
        if let (Some(shared), Some(args)) = (page.upgrade(), args) {
            let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
            let mut key = 0;
            // SAFETY: см. выше.
            unsafe {
                args.KeyEventKind(&mut kind)?;
                args.VirtualKey(&mut key)?;
                // Alt+F4 закрывает всё окно, даже когда клавиатура у страницы
                if kind == COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN && key == u32::from(VK_F4.0) {
                    args.SetHandled(true)?;
                    PostMessageW(
                        Some(shared.window),
                        WM_SYSCOMMAND,
                        WPARAM(SC_CLOSE as usize),
                        LPARAM(0),
                    )?;
                }
            }
        }
        Ok(())
    }));
    // SAFETY: страница жива, вызовы из потока окна.
    unsafe {
        view.add_NavigationStarting(&starting, &mut token)?;
        view.add_NavigationCompleted(&completed, &mut token)?;
        view.add_WebMessageReceived(&message, &mut token)?;
        view.add_NewWindowRequested(&new_window, &mut token)?;
        view.add_ProcessFailed(&failed, &mut token)?;
        controller.add_AcceleratorKeyPressed(&key, &mut token)?;
    }
    Ok(())
}

/// Чем кончилась загрузка страницы.
enum Loading {
    Done,
    /// Вместо неё уже открывается другая.
    Replaced,
    Failed(String),
}

fn address_error(args: &ICoreWebView2NavigationCompletedEventArgs) -> Result<Loading> {
    let mut good = BOOL::default();
    let mut status = COREWEBVIEW2_WEB_ERROR_STATUS::default();
    let mut answer = 0;
    // SAFETY: данные события живы до конца обработчика.
    unsafe {
        args.IsSuccess(&mut good)?;
        args.WebErrorStatus(&mut status)?;
        if let Ok(args) = args.cast::<ICoreWebView2NavigationCompletedEventArgs2>() {
            args.HttpStatusCode(&mut answer)?;
        }
    }
    Ok(if good.as_bool() {
        Loading::Done
    } else if answer >= 400 {
        Loading::Failed(format!("ответ {answer}"))
    } else if status == COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED {
        Loading::Replaced
    } else if status == COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED {
        Loading::Failed("такого адреса нет".into())
    } else if status == COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT {
        Loading::Failed("ответа нет слишком долго".into())
    } else {
        Loading::Failed("нет связи".into())
    })
}

/// Строка, которую отдаёт WebView2: он её выделяет, а освобождаем мы.
fn text(get: impl FnOnce(*mut PWSTR) -> Result<()>) -> Result<String> {
    let mut value = PWSTR::null();
    get(&mut value)?;
    Ok(CoTaskMemPWSTR::from(value).to_string())
}
