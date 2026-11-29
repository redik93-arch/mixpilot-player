//! Привязка: кнопка «Привязка» на панели и галочка в меню «Правка»; Alt на время жеста меняет её.

mod common;

use common::secs;
use common::window::{add_recording, click, drag, key, press, window, Window, CTRL};
use egui::{pos2, vec2, Key, Modifiers, Pos2, Rect};
use egui_kittest::kittest::Queryable;
use mixpilot_editor::editor::NoticeKind;
use mixpilot_editor_core::{MarkerId, Time};

/// Окно с записью в 4 с и маркером на 2 с. Курсор стоит на 0,2 с.
fn tape(name: &str) -> (Window, MarkerId) {
    let (mut harness, _) = window(vec![]);
    add_recording(&mut harness, name, 4.0);
    let editor = &mut harness.state_mut().editor;
    editor.clear_selection();
    editor.set_cursor(secs(2.0));
    let marker = editor.add_marker().expect("маркер встал");
    editor.set_cursor(secs(0.2));
    harness.run_steps(2);
    (harness, marker)
}

fn ruler(harness: &Window) -> Rect {
    harness.get_by_label("Линейка времени").rect()
}

fn x_of(harness: &Window, seconds: f64) -> f32 {
    ruler(harness).left() + harness.state().editor.view.x_of(secs(seconds)) as f32
}

/// Точка на линейке под моментом `seconds`, ниже полосы маркеров, и правее на `dx` точек.
fn on_ruler(harness: &Window, seconds: f64, dx: f32) -> Pos2 {
    pos2(x_of(harness, seconds) + dx, ruler(harness).bottom() - 6.0)
}

fn px(harness: &Window, points: f32) -> Time {
    Time::from_secs_f64(points as f64 / harness.state().editor.view.px_per_sec)
}

/// Место совпало с точностью до пары сэмплов: путь указателя считается в точках экрана.
#[track_caller]
fn assert_near(actual: Time, expected: Time) {
    let frame = Time::from_frames(1, common::RATE).0;
    assert!(
        (actual - expected).0.abs() <= 2 * frame,
        "{} с вместо {} с",
        actual.as_secs_f64(),
        expected.as_secs_f64()
    );
}

fn cursor(harness: &Window) -> Time {
    harness.state().editor.cursor()
}

fn marker_pos(harness: &Window, marker: MarkerId) -> Time {
    harness
        .state()
        .editor
        .project()
        .marker(marker)
        .expect("маркер в проекте")
        .pos
}

fn notice(harness: &Window) -> (NoticeKind, String) {
    let notice = harness.state().editor.notice().expect("редактор что-то сообщил");
    (notice.kind, notice.text.clone())
}

#[test]
fn the_snap_switch_turns_sticking_off_and_alt_turns_it_over() {
    let (mut harness, marker) = tape("snap-switch");
    assert!(harness.state().editor.snap(), "привязка включена сразу");

    // кнопка на панели выключает привязку: щелчок рядом с маркером ставит курсор под указатель
    click(&mut harness, "Привязка");
    assert!(!harness.state().editor.snap());
    assert_eq!(
        notice(&harness),
        (
            NoticeKind::Info,
            "Привязка выключена: ничего не прилипает; с Alt прилипает".into()
        )
    );
    let near = on_ruler(&harness, 2.0, 5.0);
    press(&mut harness, near, Modifiers::NONE);
    assert_ne!(cursor(&harness), secs(2.0));
    assert_near(cursor(&harness), secs(2.0) + px(&harness, 5.0));
    // с Alt прилипает (курсор уведён: к самому себе он прилип бы раньше, чем к маркеру)
    harness.state_mut().editor.set_cursor(secs(0.2));
    press(&mut harness, near, Modifiers::ALT);
    assert_eq!(cursor(&harness), secs(2.0));

    // маркер несут к курсору: без привязки он встаёт под указатель, с Alt прилипает к курсору
    harness.state_mut().editor.set_cursor(secs(3.0));
    harness.run_steps(2);
    let grab = harness.get_by_label("Маркер 1").rect().center();
    let to = grab + vec2(x_of(&harness, 3.0) - x_of(&harness, 2.0) + 5.0, 0.0);
    drag(&mut harness, grab, to, Modifiers::NONE);
    assert_near(marker_pos(&harness, marker), secs(3.0) + px(&harness, 5.0));
    key(&mut harness, CTRL, Key::Z);
    drag(&mut harness, grab, to, Modifiers::ALT);
    assert_eq!(marker_pos(&harness, marker), secs(3.0));
    key(&mut harness, CTRL, Key::Z);

    // край выделения времени у маркера: без привязки встаёт под указатель, с Alt прилипает
    let (from, end) = (on_ruler(&harness, 0.5, 0.0), on_ruler(&harness, 2.0, 5.0));
    drag(&mut harness, from, end, Modifiers::NONE);
    let (_, edge) = harness.state().editor.time_selection().expect("время выделено");
    assert_near(edge, secs(2.0) + px(&harness, 5.0));
    key(&mut harness, Modifiers::NONE, Key::Escape);
    drag(&mut harness, from, end, Modifiers::ALT);
    let (_, edge) = harness.state().editor.time_selection().expect("время выделено");
    assert_eq!(edge, secs(2.0));
    key(&mut harness, Modifiers::NONE, Key::Escape);

    // галочка в меню «Правка» включает привязку обратно
    click(&mut harness, "Правка");
    click(&mut harness, "Привязка к маркерам и краям");
    assert!(harness.state().editor.snap());
    assert!(notice(&harness).1.starts_with("Привязка включена"));
    press(&mut harness, near, Modifiers::NONE);
    assert_eq!(cursor(&harness), secs(2.0));
    // а с Alt теперь не прилипает
    press(&mut harness, near, Modifiers::ALT);
    assert_near(cursor(&harness), secs(2.0) + px(&harness, 5.0));
}
