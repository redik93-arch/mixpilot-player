//! Клавиатура окна.
//!
//! В Windows окно может выйти на передний план, а фокуса клавиатуры не получить: он тогда ни у
//! кого. Буквы при этом печатаются, но приходят системными сообщениями (`WM_SYSKEYDOWN` и
//! `WM_SYSCHAR` без Alt), и на каждую Windows играет звук ошибки: winit 0.30 отдаёт `WM_SYSCHAR`
//! стандартному обработчику, а тот отвечает сигналом. Проверено на имени дорожки в MixPilot
//! Studio: без фокуса имя набирается, и на каждую букву звучит сигнал.
//!
//! [`hold`] ставит перед обработчиком окна свой. По щелчку в окне и по нажатию клавиши окно
//! забирает клавиатуру себе, а буква без Alt идёт дальше обычным `WM_CHAR`, на него сигнала нет.
//! Сочетания с Alt и F10 Windows получает как прежде.
//!
//! Внутри окна может лежать чужое — страница пульта в уроке MixPilot. Щёлкнули по ней, и клавиатура
//! у неё; щёлкнули рядом, по самому окну, — окно забирает клавиатуру и у неё.

use raw_window_handle::HasWindowHandle;

/// Держать клавиатуру у окна. Зовут один раз, как только окно создано, из его же потока. Вне
/// Windows делать нечего.
pub fn hold(window: &impl HasWindowHandle) {
    #[cfg(windows)]
    guard::install(window);
    #[cfg(not(windows))]
    let _ = window;
}

#[cfg(windows)]
mod guard {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::core::PCWSTR;
    use windows_sys::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetActiveWindow, GetFocus, SetFocus, VK_F10};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, GetPropW, GetWindowLongPtrW, IsChild, RemovePropW, SetPropW, SetWindowLongPtrW,
        GWLP_WNDPROC, WM_CHAR, WM_DEADCHAR, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_NCDESTROY, WM_POINTERDOWN,
        WM_RBUTTONDOWN, WM_SYSCHAR, WM_SYSDEADCHAR, WM_SYSKEYDOWN, WNDPROC,
    };

    /// Свойство окна, в котором лежит обработчик, стоявший до нашего.
    const PREVIOUS: PCWSTR = windows_sys::w!("MixPilotKeyboardPrevious");
    /// Бит `lparam` у сообщений клавиатуры: клавиша нажата вместе с Alt.
    const WITH_ALT: LPARAM = 1 << 29;

    pub(super) fn install(window: &impl HasWindowHandle) {
        let Ok(handle) = window.window_handle() else {
            return;
        };
        if let RawWindowHandle::Win32(handle) = handle.as_raw() {
            put(handle.hwnd.get() as HWND);
        }
    }

    /// Поставить обработчик на окно этого потока. Если он уже стоит, ничего не меняется.
    pub(super) fn put(hwnd: HWND) {
        // SAFETY: окно живо и создано этим потоком. Прежний обработчик окно хранит в своём
        // свойстве, пока его не уничтожат.
        unsafe {
            if !GetPropW(hwnd, PREVIOUS).is_null() {
                return;
            }
            let previous = GetWindowLongPtrW(hwnd, GWLP_WNDPROC);
            if previous == 0 || SetPropW(hwnd, PREVIOUS, previous as HANDLE) == 0 {
                return;
            }
            if SetWindowLongPtrW(hwnd, GWLP_WNDPROC, handle as *const () as isize) == 0 {
                RemovePropW(hwnd, PREVIOUS);
            }
        }
    }

    unsafe extern "system" fn handle(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        // SAFETY: обработчик зовёт Windows для окна, на которое его поставил `put`: в свойстве
        // PREVIOUS лежит прежний обработчик этого же окна.
        unsafe {
            let previous = std::mem::transmute::<HANDLE, WNDPROC>(GetPropW(hwnd, PREVIOUS));
            let alone = lparam & WITH_ALT == 0;
            let msg = match msg {
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_POINTERDOWN => {
                    take(hwnd);
                    msg
                }
                // клавиша без Alt пришла системной: фокуса клавиатуры ни у кого нет. Только F10
                // системная всегда
                WM_SYSKEYDOWN if alone && wparam != usize::from(VK_F10) => {
                    take(hwnd);
                    msg
                }
                WM_SYSCHAR if alone => WM_CHAR,
                WM_SYSDEADCHAR if alone => WM_DEADCHAR,
                WM_NCDESTROY => {
                    RemovePropW(hwnd, PREVIOUS);
                    msg
                }
                _ => msg,
            };
            CallWindowProcW(previous, hwnd, msg, wparam, lparam)
        }
    }

    /// Забрать клавиатуру, если окно активно, а фокуса нет ни у кого или он у того, что лежит внутри
    /// окна.
    unsafe fn take(hwnd: HWND) {
        // SAFETY: зовёт обработчик этого же окна, в его потоке.
        unsafe {
            let focus = GetFocus();
            if (focus.is_null() || IsChild(hwnd, focus) != 0) && GetActiveWindow() == hwnd {
                SetFocus(hwnd);
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::cell::RefCell;
        use std::ptr::null_mut;
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetActiveWindow;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SendMessageW, WM_KEYDOWN,
            WNDCLASSW, WS_CHILD, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
        };

        thread_local! {
            /// Что дошло до обработчика окна: сообщение и `wparam`.
            static SEEN: RefCell<Vec<(u32, WPARAM)>> = const { RefCell::new(Vec::new()) };
        }

        unsafe extern "system" fn window(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
            if matches!(
                msg,
                WM_CHAR
                    | WM_DEADCHAR
                    | WM_SYSCHAR
                    | WM_SYSDEADCHAR
                    | WM_SYSKEYDOWN
                    | WM_KEYDOWN
                    | WM_LBUTTONDOWN
            ) {
                SEEN.with_borrow_mut(|seen| seen.push((msg, wparam)));
                return 0;
            }
            // SAFETY: обычный ответ окна на остальные сообщения.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }

        /// Окно этого потока с нашим обработчиком. Закрывается, когда больше не нужно.
        struct Probe(HWND);

        impl Probe {
            fn new(name: PCWSTR) -> Probe {
                // SAFETY: класс и окно создаёт этот поток, имя — строка с нулём в конце.
                let hwnd = unsafe {
                    let instance = GetModuleHandleW(null_mut());
                    let class = WNDCLASSW {
                        style: 0,
                        lpfnWndProc: Some(window),
                        cbClsExtra: 0,
                        cbWndExtra: 0,
                        hInstance: instance,
                        hIcon: null_mut(),
                        hCursor: null_mut(),
                        hbrBackground: null_mut(),
                        lpszMenuName: null_mut(),
                        lpszClassName: name,
                    };
                    assert_ne!(RegisterClassW(&class), 0);
                    CreateWindowExW(
                        0,
                        name,
                        name,
                        WS_OVERLAPPEDWINDOW,
                        0,
                        0,
                        200,
                        100,
                        null_mut(),
                        null_mut(),
                        instance,
                        null_mut(),
                    )
                };
                assert!(!hwnd.is_null());
                put(hwnd);
                // второй раз ничего не меняет: сообщение по-прежнему доходит один раз
                put(hwnd);
                Probe(hwnd)
            }

            fn send(&self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Vec<(u32, WPARAM)> {
                SEEN.with_borrow_mut(Vec::clear);
                // SAFETY: окно создано этим потоком и ещё не закрыто.
                unsafe { SendMessageW(self.0, msg, wparam, lparam) };
                SEEN.with_borrow(Vec::clone)
            }
        }

        impl Drop for Probe {
            fn drop(&mut self) {
                // SAFETY: окно создано этим потоком и закрывается один раз.
                unsafe { DestroyWindow(self.0) };
            }
        }

        #[test]
        fn a_letter_without_the_focus_does_not_beep() {
            let probe = Probe::new(windows_sys::w!("MixPilotKeyboardLetters"));
            let letter = usize::from(b'P');
            // на WM_SYSCHAR без Alt стандартный обработчик Windows играет звук ошибки
            assert_eq!(probe.send(WM_SYSCHAR, 0x043f, 1), [(WM_CHAR, 0x043f)]);
            assert_eq!(probe.send(WM_SYSDEADCHAR, 0x5e, 1), [(WM_DEADCHAR, 0x5e)]);
            // нажатие winit понимает и системным, а Alt с буквой остаётся сочетанием
            assert_eq!(probe.send(WM_SYSKEYDOWN, letter, 1), [(WM_SYSKEYDOWN, letter)]);
            assert_eq!(
                probe.send(WM_SYSCHAR, letter, WITH_ALT | 1),
                [(WM_SYSCHAR, letter)]
            );
            assert_eq!(probe.send(WM_CHAR, letter, 1), [(WM_CHAR, letter)]);
        }

        #[test]
        fn a_click_and_a_key_bring_the_focus_back() {
            let probe = Probe::new(windows_sys::w!("MixPilotKeyboardFocus"));
            // SAFETY: окно этого потока.
            unsafe {
                // окно остаётся скрытым и передний план ни у кого не забирает
                SetActiveWindow(probe.0);
                if GetActiveWindow() != probe.0 {
                    eprintln!("окно не стало активным, проверка фокуса пропущена");
                    return;
                }
                for (msg, wparam, back) in [
                    (WM_LBUTTONDOWN, 1, true),
                    (WM_SYSKEYDOWN, usize::from(b'P'), true),
                    (WM_SYSKEYDOWN, usize::from(VK_F10), false),
                ] {
                    SetFocus(null_mut());
                    assert!(GetFocus().is_null());
                    probe.send(msg, wparam, 1);
                    assert_eq!(
                        GetFocus() == probe.0,
                        back,
                        "сообщение {msg:#x}, клавиша {wparam:#x}"
                    );
                }
            }
        }

        #[test]
        fn a_click_beside_a_page_takes_the_keyboard_from_it() {
            let probe = Probe::new(windows_sys::w!("MixPilotKeyboardPage"));
            // SAFETY: окна этого потока; вложенное закроется вместе с внешним.
            unsafe {
                SetActiveWindow(probe.0);
                if GetActiveWindow() != probe.0 {
                    eprintln!("окно не стало активным, проверка фокуса пропущена");
                    return;
                }
                let edit = windows_sys::w!("EDIT");
                let page = CreateWindowExW(
                    0,
                    edit,
                    edit,
                    WS_CHILD | WS_VISIBLE,
                    0,
                    0,
                    100,
                    20,
                    probe.0,
                    null_mut(),
                    GetModuleHandleW(null_mut()),
                    null_mut(),
                );
                assert!(!page.is_null());
                SetFocus(page);
                assert_eq!(GetFocus(), page, "щёлкнули по странице — клавиатура у неё");
                probe.send(WM_LBUTTONDOWN, 1, 1);
                assert_eq!(GetFocus(), probe.0, "щёлкнули рядом — клавиатура у окна");
            }
        }
    }
}
