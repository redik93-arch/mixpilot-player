//! Программа на Mac: меню, «Завершить» и то, что открывают из Finder.
//!
//! Окно и ввод на Mac даёт winit, но четыре вещи он оставляет такими, какие нам не подходят:
//!
//! * меню программы у него английское;
//! * «Завершить» (⌘Q, меню в Dock, выключение компьютера) обрывает программу сразу: без вопроса о
//!   несохранённом проекте и мимо всего, что она делает после закрытия окна;
//! * файлы, которые открывают двойным щелчком, и ссылки система передаёт не в командной строке, а
//!   сообщением работающей программе, и слушать его некому;
//! * программу, окна которой не видно, macOS усыпляет (App Nap): экспорт и скачивание записей шли бы
//!   в разы дольше.
//!
//! [`listen`] зовут до открытия окна, [`menu`] — когда оно открылось, [`alert`] — когда окна нет. Вне
//! Mac делать нечего, и эти функции ничего не делают.

use std::path::PathBuf;

/// Что система просит программу открыть.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Opened {
    /// Файл: двойной щелчок в Finder или «Открыть с помощью».
    File(PathBuf),
    /// Ссылка со своей схемой, целиком.
    Link(String),
}

/// Слушать систему: «Завершить» закрывает окно так же, как его красная кнопка, а файлы и ссылки
/// уходят в `opened`. Файл, с которым программу запустили, приходит раньше, чем откроется окно.
/// Заодно просит систему не усыплять программу. Зовут один раз, из главного потока.
pub fn listen(opened: impl Fn(Opened) + Send + Sync + 'static) {
    #[cfg(target_os = "macos")]
    cocoa::listen(Box::new(opened));
    #[cfg(not(target_os = "macos"))]
    let _ = opened;
}

/// Меню программы `name` на русском. Зовут, когда окно создано: до этого меню ставит winit.
pub fn menu(name: &str) {
    #[cfg(target_os = "macos")]
    cocoa::menu(name);
    #[cfg(not(target_os = "macos"))]
    let _ = name;
}

/// Сообщение отдельным окном системы: о том, что окно программы не открылось или она остановилась.
/// Ждёт, пока его прочтут; звать можно из любого потока.
pub fn alert(title: &str, text: &str) {
    #[cfg(target_os = "macos")]
    cocoa::alert(title, text);
    #[cfg(not(target_os = "macos"))]
    let _ = (title, text);
}

/// Есть ли, о чём спросить человека, прежде чем закрыться. Пока не о чем, выключение компьютера и
/// выход из системы программа не задерживает.
pub fn has_a_question(has: bool) {
    #[cfg(target_os = "macos")]
    cocoa::HAS_A_QUESTION.store(has, std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(target_os = "macos"))]
    let _ = has;
}

#[cfg(target_os = "macos")]
mod cocoa {
    use super::Opened;
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Imp, Sel};
    use objc2::{ffi, msg_send, sel, MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{
        NSApplication, NSApplicationTerminateReply, NSApplicationWillFinishLaunchingNotification,
        NSEventModifierFlags, NSMenu, NSMenuItem, NSWindowStyleMask,
    };
    use objc2_core_foundation::{kCFUserNotificationNoteAlertLevel, CFString, CFUserNotification};
    use objc2_foundation::{
        ns_string, NSActivityOptions, NSAppleEventDescriptor, NSAppleEventManager, NSArray, NSNotification,
        NSNotificationCenter, NSProcessInfo, NSString, NSURL,
    };
    use std::ffi::CStr;
    use std::ptr::NonNull;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use std::sync::OnceLock;

    type Listener = Box<dyn Fn(Opened) + Send + Sync>;

    static LISTENER: OnceLock<Listener> = OnceLock::new();
    pub(super) static HAS_A_QUESTION: AtomicBool = AtomicBool::new(false);

    /// Почему просят закрыться: свойство `kAEQuitReason`. Оно есть, только когда человек выходит из
    /// системы, перезагружает или выключает компьютер.
    const QUIT_REASON: u32 = u32::from_be_bytes(*b"why?");

    pub(super) fn listen(opened: Listener) {
        if LISTENER.set(opened).is_err() {
            return;
        }
        // просьба не усыплять действует, пока жив этот предмет: он нужен до конца программы. Самому
        // компьютеру засыпать можно
        std::mem::forget(NSProcessInfo::processInfo().beginActivityWithOptions_reason(
            NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
            ns_string!("звук и работа в фоне"),
        ));
        // Делегата программы создаёт winit, когда открывает окно, а файл, с которым программу
        // запустили, система отдаёт делегату сразу после этого уведомления.
        let ready = RcBlock::new(|_: NonNull<NSNotification>| {
            if let Some(mtm) = MainThreadMarker::new() {
                teach(&NSApplication::sharedApplication(mtm));
            }
        });
        let center = NSNotificationCenter::defaultCenter();
        // SAFETY: уведомление приходит в главный поток, блок ничего не держит. Он один на всю жизнь
        // программы, поэтому снимать его не нужно.
        unsafe {
            center.addObserverForName_object_queue_usingBlock(
                Some(NSApplicationWillFinishLaunchingNotification),
                None,
                None,
                &ready,
            );
        }
    }

    /// Научить делегата winit отвечать на две просьбы системы, о которых он не знает.
    fn teach(app: &NSApplication) {
        let Some(delegate) = app.delegate() else {
            return;
        };
        let object: &AnyObject = delegate.as_ref();
        let class = std::ptr::from_ref(object.class()).cast_mut();
        // SAFETY: класс уже зарегистрирован, методов с такими именами в нём нет (иначе вызов ничего
        // не меняет), а описания аргументов совпадают с тем, как эти методы объявлены в AppKit.
        unsafe {
            let quit = std::mem::transmute::<ShouldTerminate, Imp>(should_terminate);
            let open = std::mem::transmute::<OpenUrls, Imp>(open_urls);
            let add = |name: Sel, method: Imp, types: &CStr| {
                ffi::class_addMethod(class, name, method, types.as_ptr());
            };
            add(sel!(applicationShouldTerminate:), quit, c"Q@:@");
            add(sel!(application:openURLs:), open, c"v@:@@");
        }
        // что делегат умеет, система могла запомнить, когда он появился
        app.setDelegate(None);
        app.setDelegate(Some(&delegate));
    }

    type ShouldTerminate =
        unsafe extern "C-unwind" fn(&AnyObject, Sel, &NSApplication) -> NSApplicationTerminateReply;
    type OpenUrls = unsafe extern "C-unwind" fn(&AnyObject, Sel, &NSApplication, &NSArray<NSURL>);

    /// «Завершить»: окно закрывается так, как его закрывает красная кнопка, — программа спросит о
    /// несохранённом и уйдёт сама.
    unsafe extern "C-unwind" fn should_terminate(
        _delegate: &AnyObject,
        _name: Sel,
        app: &NSApplication,
    ) -> NSApplicationTerminateReply {
        if (leaving_the_system() && !HAS_A_QUESTION.load(Relaxed)) || !close(app) {
            return NSApplicationTerminateReply::TerminateNow;
        }
        NSApplicationTerminateReply::TerminateCancel
    }

    unsafe extern "C-unwind" fn open_urls(
        _delegate: &AnyObject,
        _name: Sel,
        _app: &NSApplication,
        urls: &NSArray<NSURL>,
    ) {
        let Some(listener) = LISTENER.get() else {
            return;
        };
        for url in urls {
            let opened = if url.isFileURL() {
                url.path().map(|path| Opened::File(path.to_string().into()))
            } else {
                url.absoluteString().map(|link| Opened::Link(link.to_string()))
            };
            if let Some(opened) = opened {
                listener(opened);
            }
        }
    }

    /// Программу закрывают вместе с системой, а не её одну.
    fn leaving_the_system() -> bool {
        let Some(event) = NSAppleEventManager::sharedAppleEventManager().currentAppleEvent() else {
            return false;
        };
        // SAFETY: метод принимает четырёхбуквенный ключ и отдаёт описание или ничего.
        let reason: Option<Retained<NSAppleEventDescriptor>> =
            unsafe { msg_send![&event, attributeDescriptorForKeyword: QUIT_REASON] };
        reason.is_some()
    }

    /// Закрыть окно программы. `false` — окна нет: закрывать нечего.
    fn close(app: &NSApplication) -> bool {
        let windows = app.windows();
        let own = windows.iter().find(|window| {
            window.styleMask().contains(NSWindowStyleMask::Closable) && window.canBecomeMainWindow()
        });
        let Some(window) = own else {
            return false;
        };
        // вопрос о несохранённом проекте должно быть видно
        if window.isMiniaturized() {
            window.deminiaturize(None);
        }
        window.performClose(None);
        true
    }

    pub(super) fn alert(title: &str, text: &str) {
        let (title, text) = (CFString::from_str(title), CFString::from_str(text));
        let mut answer = 0;
        // SAFETY: строки живут до конца вызова, ответ пишется в свою переменную. Окно показывает
        // система, поэтому главный поток и цикл событий программы ему не нужны.
        unsafe {
            CFUserNotification::display_alert(
                0.0,
                kCFUserNotificationNoteAlertLevel,
                None,
                None,
                None,
                Some(&title),
                Some(&text),
                None,
                None,
                None,
                &mut answer,
            );
        }
    }

    pub(super) fn menu(name: &str) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let item = |title: &str, action: Sel, key: &str| {
            let (title, key) = (NSString::from_str(title), NSString::from_str(key));
            // SAFETY: действия — обычные методы NSApplication.
            unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(mtm),
                    &title,
                    Some(action),
                    &key,
                )
            }
        };
        let others = item("Скрыть остальные", sel!(hideOtherApplications:), "h");
        others.setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Option);
        let list = NSMenu::new(mtm);
        for item in [
            item(
                &format!("О программе {name}"),
                sel!(orderFrontStandardAboutPanel:),
                "",
            ),
            NSMenuItem::separatorItem(mtm),
            item(&format!("Скрыть {name}"), sel!(hide:), "h"),
            others,
            item("Показать все", sel!(unhideAllApplications:), ""),
            NSMenuItem::separatorItem(mtm),
            item(&format!("Завершить {name}"), sel!(terminate:), "q"),
        ] {
            list.addItem(&item);
        }
        let program = NSMenuItem::new(mtm);
        program.setSubmenu(Some(&list));
        let bar = NSMenu::new(mtm);
        bar.addItem(&program);
        NSApplication::sharedApplication(mtm).setMainMenu(Some(&bar));
    }
}
