//! Транспорт: кнопки пуска, паузы и стопа, повтор (R, кнопка у паузы, галочка в меню
//! «Транспорт») и время курсора, которое набирают в часах (двойной щелчок по ним, Ctrl+J или
//! «Перейти ко времени…»).
//!
//! Окно здесь с настоящим временем между кадрами: иначе два щелчка подряд не стали бы двойным.

mod common;

use common::window::{
    add_recording, click, double_click, key, live_window, press, stroke, type_text, window_with_card, Window,
    CTRL,
};
use common::{secs, RATE};
use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_editor::editor::NoticeKind;
use mixpilot_editor_core::Time;

/// Окно с записью в 4 с, курсор на 0,2 с.
fn tape(name: &str) -> Window {
    let (mut harness, _) = live_window(vec![]);
    add_recording(&mut harness, name, 4.0);
    harness.state_mut().editor.set_cursor(secs(0.2));
    harness.run_steps(2);
    harness
}

fn repeat(harness: &Window) -> bool {
    harness.state().editor.repeat()
}

fn looped(harness: &Window) -> Option<(Time, Time)> {
    harness.state().editor.player().loop_range()
}

fn notice(harness: &Window) -> (NoticeKind, String) {
    let notice = harness.state().editor.notice().expect("редактор что-то сообщил");
    (notice.kind, notice.text.clone())
}

fn cursor(harness: &Window) -> Time {
    harness.state().editor.cursor()
}

fn field_is_open(harness: &Window) -> bool {
    harness.query_by_role(Role::TextInput).is_some()
}

/// Кнопки под дорожками: «Пуск» пускает звук с курсора, «Пауза» останавливает его там, где он
/// идёт, и горит, а второе нажатие продолжает с того же места; «Стоп» возвращает курсор туда,
/// откуда пускали. Пока звука нет, стоп и пауза ничего не делают.
#[test]
fn play_pause_and_stop_buttons() {
    let (mut harness, mut card) = window_with_card(1.0);
    add_recording(&mut harness, "transport-buttons", 4.0);
    harness.state_mut().editor.set_cursor(secs(0.5));
    harness.run_steps(2);
    let playing = |harness: &Window| harness.state().editor.playing();
    let lit = |harness: &Window| {
        harness
            .get_by_role_and_label(Role::Button, "Пауза")
            .accesskit_node()
            .toggled()
            == Some(Toggled::True)
    };
    click(&mut harness, "Стоп");
    click(&mut harness, "Пауза");
    assert!(!playing(&harness));
    assert_eq!(cursor(&harness), secs(0.5));
    assert!(!lit(&harness));

    click(&mut harness, "Пуск");
    assert!(playing(&harness));
    let half = RATE as usize / 2;
    assert_eq!(card.play(harness.state().editor.player(), half), half);
    harness.run_steps(2);
    click(&mut harness, "Пауза");
    assert!(!playing(&harness));
    assert_eq!(cursor(&harness), secs(1.0), "курсор там, где звук встал");
    assert!(lit(&harness), "пауза горит");

    click(&mut harness, "Пауза");
    assert!(playing(&harness), "второе нажатие продолжает");
    assert!(!lit(&harness));
    let quarter = RATE as usize / 4;
    assert_eq!(card.play(harness.state().editor.player(), quarter), quarter);
    harness.run_steps(2);
    click(&mut harness, "Стоп");
    assert!(!playing(&harness));
    assert_eq!(
        cursor(&harness),
        secs(1.0),
        "стоп вернул курсор туда, откуда пускали"
    );
    assert!(!lit(&harness));
}

#[test]
fn r_the_button_and_the_menu_turn_repeat_on_and_off() {
    let mut harness = tape("repeat-switch");
    assert!(!repeat(&harness) && looped(&harness).is_none());

    // R: без выделения по кругу идёт весь проект
    key(&mut harness, Modifiers::NONE, Key::R);
    assert!(repeat(&harness));
    assert_eq!(looped(&harness), Some((Time::ZERO, secs(4.0))));
    assert!(notice(&harness).1.starts_with("Повтор включён"));

    // выделили время: по кругу идёт оно. Shift+R при этом кладёт регион, повтор не трогает
    harness.state_mut().editor.select_time(secs(1.0), secs(2.5));
    harness.run_steps(2);
    assert_eq!(looped(&harness), Some((secs(1.0), secs(2.5))));
    key(&mut harness, Modifiers::SHIFT, Key::R);
    assert!(repeat(&harness));
    assert_eq!(harness.state().editor.project().markers.len(), 1);

    // кнопка у пуска выключает повтор, галочка в меню «Транспорт» включает обратно
    click(&mut harness, "Повтор");
    assert!(!repeat(&harness) && looped(&harness).is_none());
    assert_eq!(notice(&harness), (NoticeKind::Info, "Повтор выключен".into()));
    click(&mut harness, "Транспорт");
    click(&mut harness, "Повтор по кругу");
    assert!(repeat(&harness));
    assert_eq!(
        notice(&harness).1,
        "Повтор включён: звук идёт по кругу в выделенном времени"
    );
    // повтор — не правка: отменять нечего, кроме региона
    assert_eq!(
        harness.state().editor.session().undo_label(),
        Some("Создать регион")
    );
    // R выключает повтор так же, как включает
    key(&mut harness, Modifiers::NONE, Key::R);
    assert!(!repeat(&harness) && looped(&harness).is_none());
}

#[test]
fn the_cursor_time_is_typed_in_the_clock() {
    let mut harness = tape("clock");
    let at = harness.get_by_label("0:00.200").rect().center();

    // двойной щелчок по часам: поле с прежним временем, выделенным целиком
    double_click(&mut harness, at);
    let field = harness.get_by_role(Role::TextInput);
    assert!(field.is_focused(), "поле сразу принимает клавиши");
    assert_eq!(field.value().as_deref(), Some("0:00.200"));
    type_text(&mut harness, "0:03,5");
    key(&mut harness, Modifiers::NONE, Key::Enter);
    assert!(!field_is_open(&harness));
    assert_eq!(cursor(&harness), secs(3.5));
    assert_eq!(notice(&harness), (NoticeKind::Info, "Курсор на 0:03.500".into()));
    harness.get_by_label("0:03.500");

    // Ctrl+J открывает то же поле; Escape оставляет курсор на месте
    key(&mut harness, CTRL, Key::J);
    assert!(harness.get_by_role(Role::TextInput).is_focused());
    type_text(&mut harness, "1");
    key(&mut harness, Modifiers::NONE, Key::Escape);
    assert!(!field_is_open(&harness));
    assert_eq!(cursor(&harness), secs(3.5));

    // пока набирают время, клавиши — буквы: M не ставит маркер, R не включает повтор
    key(&mut harness, CTRL, Key::J);
    stroke(&mut harness, Modifiers::NONE, Key::M, "m");
    stroke(&mut harness, Modifiers::NONE, Key::R, "r");
    key(&mut harness, Modifiers::NONE, Key::Enter);
    let editor = &harness.state().editor;
    assert!(editor.project().markers.is_empty() && !editor.repeat());
    assert_eq!(cursor(&harness), secs(3.5), "непонятное время курсор не двигает");
    assert_eq!(
        notice(&harness),
        (
            NoticeKind::Warning,
            "Время «mr» не понято: наберите минуты и секунды через двоеточие (12:34) или секунды \
             числом (754)"
                .into()
        )
    );

    // «Перейти ко времени…» в меню «Транспорт»; секунды числом
    click(&mut harness, "Транспорт");
    click(&mut harness, "Перейти ко времени… Ctrl+J");
    assert!(harness.get_by_role(Role::TextInput).is_focused());
    type_text(&mut harness, "2");
    key(&mut harness, Modifiers::NONE, Key::Enter);
    assert_eq!(cursor(&harness), secs(2.0));

    // щелчок мимо поля тоже принимает набранное
    key(&mut harness, CTRL, Key::J);
    type_text(&mut harness, "1:00");
    let away = harness.get_by_label("нет выхода").rect().center();
    press(&mut harness, away, Modifiers::NONE);
    assert!(!field_is_open(&harness));
    assert_eq!(cursor(&harness), secs(60.0));

    // поле открыли и закрыли, ничего не набрав: курсор стоит где стоял, даже между миллисекундами
    let between = Time::from_frames(59_256, common::RATE);
    harness.state_mut().editor.set_cursor(between);
    harness.run_steps(2);
    let said = notice(&harness);
    key(&mut harness, CTRL, Key::J);
    key(&mut harness, Modifiers::NONE, Key::Enter);
    assert!(!field_is_open(&harness));
    assert_eq!(cursor(&harness), between);
    assert_eq!(notice(&harness), said);
}
