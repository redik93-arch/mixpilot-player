//! Выделение времени на линейке и «Удалить выделенную область»: мышь, клавиши, меню и кнопки.

mod common;

use common::secs;
use common::window::{
    add_recording, click, down, drag, key, move_to, press, right_click, stroke, type_text, up, window,
    Window, CTRL,
};
use egui::{pos2, Key, Modifiers, Pos2, Rect};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_editor::editor::NoticeKind;
use mixpilot_editor_core::Time;

/// Окно с записью в 4 с. Курсор стоит на 0,2 с, выделения нет.
fn tape(name: &str) -> Window {
    let (mut harness, _) = window(vec![]);
    add_recording(&mut harness, name, 4.0);
    let editor = &mut harness.state_mut().editor;
    editor.clear_selection();
    editor.set_cursor(secs(0.2));
    harness.run_steps(2);
    harness
}

fn ruler(harness: &Window) -> Rect {
    harness.get_by_label("Линейка времени").rect()
}

/// Точка на линейке под моментом `seconds`: ниже полосы маркеров, там, где подписи времени.
fn on_ruler(harness: &Window, seconds: f64) -> Pos2 {
    let rect = ruler(harness);
    let x = rect.left() + harness.state().editor.view.x_of(secs(seconds)) as f32;
    pos2(x, rect.bottom() - 6.0)
}

/// Сколько времени занимает точка экрана.
fn px(harness: &Window, points: f32) -> Time {
    Time::from_secs_f64(points as f64 / harness.state().editor.view.px_per_sec)
}

fn selection(harness: &Window) -> Option<(Time, Time)> {
    harness.state().editor.time_selection()
}

/// Края выделения стоят там, где отпустили мышь, с точностью до точки экрана.
fn assert_selected(harness: &Window, from: f64, to: f64) {
    let (a, b) = selection(harness).expect("время выделено");
    let slack = px(harness, 1.0);
    assert!(
        (a - secs(from)).0.abs() <= slack.0 && (b - secs(to)).0.abs() <= slack.0,
        "выделено {a:?}–{b:?}, а ждали {from}–{to}"
    );
}

fn notice(harness: &Window) -> (NoticeKind, String) {
    let notice = harness.state().editor.notice().expect("редактор что-то сообщил");
    (notice.kind, notice.text.clone())
}

fn starts(harness: &Window) -> Vec<Time> {
    let project = harness.state().editor.project();
    project.tracks[0].items.iter().map(|item| item.pos).collect()
}

#[test]
fn a_drag_along_the_ruler_selects_time() {
    let mut harness = tape("span-drag");

    // слева направо: курсор встаёт в начало выделения, оттуда пойдёт звук
    let (from, to) = (on_ruler(&harness, 1.0), on_ruler(&harness, 2.0));
    drag(&mut harness, from, to, Modifiers::NONE);
    assert_selected(&harness, 1.0, 2.0);
    let (start, _) = selection(&harness).unwrap();
    assert_eq!(harness.state().editor.cursor(), start);

    // пока тянут, у указателя написано, что выделено
    let (from, to) = (on_ruler(&harness, 3.0), on_ruler(&harness, 2.5));
    down(&mut harness, from, Modifiers::NONE);
    move_to(&mut harness, pos2((from.x + to.x) / 2.0, from.y));
    move_to(&mut harness, to);
    let readout = harness.state().readout().expect("подпись у указателя");
    assert!(
        readout.starts_with("Выделено 0:02.") && readout.contains(", длина 0,"),
        "{readout}"
    );
    up(&mut harness, to);
    // справа налево выходит то же: начало раньше конца
    assert_selected(&harness, 2.5, 3.0);
    let (start, _) = selection(&harness).unwrap();
    assert_eq!(harness.state().editor.cursor(), start);

    // щелчок без протяжки ставит курсор, а выделение не трогает
    let at = on_ruler(&harness, 0.5);
    press(&mut harness, at, Modifiers::NONE);
    assert_selected(&harness, 2.5, 3.0);
    let cursor = harness.state().editor.cursor();
    assert!((cursor - secs(0.5)).0.abs() <= px(&harness, 1.0).0, "{cursor:?}");

    // Escape снимает выделение
    key(&mut harness, Modifiers::NONE, Key::Escape);
    assert_eq!(selection(&harness), None);
    assert_eq!(
        notice(&harness),
        (NoticeKind::Info, "Выделение времени снято".into())
    );
}

#[test]
fn selection_edges_stick_to_markers_unless_alt_is_held() {
    let mut harness = tape("span-snap");
    harness.state_mut().editor.set_cursor(secs(3.5));
    harness.state_mut().editor.add_marker().expect("маркер встал");
    harness.state_mut().editor.set_cursor(secs(0.2));
    harness.run_steps(2);

    // в 4 точках от маркера край прилипает к нему ровно
    let from = on_ruler(&harness, 1.0);
    let near = on_ruler(&harness, 3.5) + egui::vec2(4.0, 0.0);
    drag(&mut harness, from, near, Modifiers::NONE);
    assert_eq!(selection(&harness).map(|(_, end)| end), Some(secs(3.5)));

    // с Alt не прилипает: край встаёт под указатель
    drag(&mut harness, from, near, Modifiers::ALT);
    let (_, end) = selection(&harness).expect("время выделено");
    assert_ne!(end, secs(3.5));
    assert!((end - secs(3.5) - px(&harness, 4.0)).0.abs() <= px(&harness, 1.0).0);

    // начало прилипает так же: протяжка от маркера влево
    harness.state_mut().editor.clear_time_selection();
    drag(&mut harness, near, from, Modifiers::NONE);
    assert_eq!(selection(&harness).map(|(_, end)| end), Some(secs(3.5)));
}

#[test]
fn during_playback_the_sound_goes_on_from_where_the_ruler_was_pressed() {
    let mut harness = tape("span-playing");
    harness.state_mut().editor.toggle_play();
    harness.run_steps(2);
    assert!(harness.state().editor.playing());

    // справа налево: звук перескакивает туда, где нажали, а не в начало выделения
    let (from, to) = (on_ruler(&harness, 3.0), on_ruler(&harness, 2.0));
    drag(&mut harness, from, to, Modifiers::NONE);
    assert_selected(&harness, 2.0, 3.0);
    assert!(harness.state().editor.playing());
    let cursor = harness.state().editor.cursor();
    assert!((cursor - secs(3.0)).0.abs() <= px(&harness, 1.0).0, "{cursor:?}");
    harness.state_mut().editor.toggle_play();
}

#[test]
fn the_edges_of_a_selection_are_dragged_on_the_ruler() {
    let mut harness = tape("span-edges");
    harness.state_mut().editor.select_time(secs(1.0), secs(2.0));
    harness.run_steps(2);

    // за конец: начало стоит на месте, курсор тоже
    let (edge, to) = (on_ruler(&harness, 2.0), on_ruler(&harness, 2.5));
    drag(&mut harness, edge, to, Modifiers::NONE);
    let (start, _) = selection(&harness).unwrap();
    assert_eq!(start, secs(1.0));
    assert_selected(&harness, 1.0, 2.5);
    assert_eq!(harness.state().editor.cursor(), secs(0.2));

    // за начало, взяв чуть правее края
    let edge = on_ruler(&harness, 1.0) + egui::vec2(3.0, 0.0);
    let to = on_ruler(&harness, 0.5);
    drag(&mut harness, edge, to, Modifiers::NONE);
    assert_selected(&harness, 0.5, 2.5);

    // начало протащили за конец: края меняются местами, выделение не пропадает
    let (start, end) = selection(&harness).unwrap();
    let edge = on_ruler(&harness, start.as_secs_f64());
    let to = on_ruler(&harness, 3.0);
    drag(&mut harness, edge, to, Modifiers::NONE);
    let (new_start, _) = selection(&harness).unwrap();
    assert_eq!(new_start, end);
    assert_selected(&harness, end.as_secs_f64(), 3.0);
}

#[test]
fn escape_drops_the_drag_and_keeps_the_selection_it_had() {
    let mut harness = tape("span-escape");
    harness.state_mut().editor.select_time(secs(1.0), secs(2.0));
    harness.run_steps(2);
    let was = selection(&harness);

    // за край: край возвращается на место, выделение остаётся
    let (edge, to) = (on_ruler(&harness, 2.0), on_ruler(&harness, 3.0));
    down(&mut harness, edge, Modifiers::NONE);
    move_to(&mut harness, to);
    assert_selected(&harness, 1.0, 3.0);
    key(&mut harness, Modifiers::NONE, Key::Escape);
    assert_eq!(selection(&harness), was);
    assert_eq!(harness.state().readout(), None, "подпись у указателя пропала");
    // до отпускания указатель ходит без толку
    let further = on_ruler(&harness, 3.5);
    move_to(&mut harness, further);
    up(&mut harness, further);
    assert_eq!(selection(&harness), was);
    assert_eq!(harness.state().editor.cursor(), secs(0.2));
    let said = harness.state().editor.notice().map(|notice| notice.text.clone());
    assert_ne!(said.as_deref(), Some("Выделение времени снято"));

    // новое выделение поверх старого: остаётся старое
    let (from, to) = (on_ruler(&harness, 2.5), on_ruler(&harness, 3.5));
    down(&mut harness, from, Modifiers::NONE);
    move_to(&mut harness, to);
    assert_selected(&harness, 2.5, 3.5);
    key(&mut harness, Modifiers::NONE, Key::Escape);
    up(&mut harness, to);
    assert_eq!(selection(&harness), was);

    // выделения не было: его и нет
    harness.state_mut().editor.clear_time_selection();
    drag(&mut harness, from, to, Modifiers::NONE);
    harness.state_mut().editor.clear_time_selection();
    down(&mut harness, from, Modifiers::NONE);
    move_to(&mut harness, to);
    key(&mut harness, Modifiers::NONE, Key::Escape);
    up(&mut harness, to);
    assert_eq!(selection(&harness), None);
}

#[test]
fn escape_in_a_field_or_a_menu_leaves_the_selection_alone() {
    let mut harness = tape("span-busy-escape");
    harness.state_mut().editor.select_time(secs(1.0), secs(2.0));
    harness.run_steps(2);
    let was = selection(&harness);

    // Escape бросает набранное имя маркера, выделение стоит
    stroke(&mut harness, Modifiers::SHIFT, Key::M, "M");
    assert!(harness.state().naming_marker().is_some());
    type_text(&mut harness, "лишнее");
    key(&mut harness, Modifiers::NONE, Key::Escape);
    assert_eq!(harness.state().naming_marker(), None);
    assert_eq!(selection(&harness), was);

    // Escape закрывает меню линейки, выделение стоит
    let inside = on_ruler(&harness, 1.5);
    right_click(&mut harness, inside);
    assert!(harness.query_by_label("Снять выделение").is_some());
    key(&mut harness, Modifiers::NONE, Key::Escape);
    assert!(harness.query_by_label("Снять выделение").is_none());
    assert_eq!(selection(&harness), was);

    // и только следующий Escape снимает выделение
    key(&mut harness, Modifiers::NONE, Key::Escape);
    assert_eq!(selection(&harness), None);
}

#[test]
fn the_ruler_menu_cuts_or_drops_the_selection() {
    let mut harness = tape("span-menu");

    // без выделения пункты меню серые
    let inside = on_ruler(&harness, 1.5);
    right_click(&mut harness, inside);
    assert!(harness
        .get_by_label("Удалить выделенную область")
        .accesskit_node()
        .is_disabled());
    assert!(harness
        .get_by_label("Снять выделение")
        .accesskit_node()
        .is_disabled());
    key(&mut harness, Modifiers::NONE, Key::Escape);

    // «Снять выделение»
    harness.state_mut().editor.select_time(secs(1.0), secs(2.0));
    right_click(&mut harness, inside);
    click(&mut harness, "Снять выделение");
    assert_eq!(selection(&harness), None);
    assert_eq!(starts(&harness), vec![Time::ZERO], "проект не тронут");

    // «Удалить выделенную область»: кусок уходит, правая часть подтягивается с кроссфейдом
    harness.state_mut().editor.select_time(secs(1.0), secs(2.0));
    right_click(&mut harness, inside);
    click(&mut harness, "Удалить выделенную область");
    assert_eq!(
        starts(&harness),
        vec![Time::ZERO, secs(1.0) - Time::from_millis(5)]
    );
    assert_eq!(selection(&harness), None);
    assert!(
        harness.query_by_label("Снять выделение").is_none(),
        "меню закрылось"
    );
}

#[test]
fn ctrl_delete_the_toolbar_and_the_edit_menu_cut_the_selection() {
    let mut harness = tape("span-keys");
    let xfade_start = secs(1.0) - Time::from_millis(5);
    let before = harness.state().editor.session().serial();

    // Ctrl+Delete без выделения ничего не режет, а подсказывает, как выделить время
    key(&mut harness, CTRL, Key::Delete);
    assert_eq!(starts(&harness), vec![Time::ZERO]);
    assert_eq!(
        notice(&harness),
        (
            NoticeKind::Info,
            "Выделения времени нет: протяните мышью по линейке над дорожками".into()
        )
    );
    assert_eq!(harness.state().editor.session().serial(), before);

    harness.state_mut().editor.select_time(secs(1.0), secs(2.0));
    key(&mut harness, CTRL, Key::Delete);
    assert_eq!(starts(&harness), vec![Time::ZERO, xfade_start]);
    key(&mut harness, CTRL, Key::Z);
    assert_eq!(starts(&harness), vec![Time::ZERO]);

    // «Кроссфейд» на панели выключает автокроссфейд: куски встают встык
    assert!(harness.state().editor.auto_crossfade());
    click(&mut harness, "Кроссфейд");
    assert!(!harness.state().editor.auto_crossfade());
    assert!(harness
        .get_by_label("Удалить область")
        .accesskit_node()
        .is_disabled());
    harness.state_mut().editor.select_time(secs(1.0), secs(2.0));
    harness.run_steps(2);
    click(&mut harness, "Удалить область");
    assert_eq!(starts(&harness), vec![Time::ZERO, secs(1.0)]);
    key(&mut harness, CTRL, Key::Z);

    // в меню «Правка» команда с клавишами и галочка автокроссфейда
    click(&mut harness, "Правка");
    assert!(harness
        .get_by_label("Удалить выделенную область Ctrl+Delete")
        .accesskit_node()
        .is_disabled());
    click(&mut harness, "Автокроссфейд на стыках");
    assert!(harness.state().editor.auto_crossfade());
    key(&mut harness, Modifiers::NONE, Key::Escape);
    harness.state_mut().editor.select_time(secs(1.0), secs(2.0));
    click(&mut harness, "Правка");
    click(&mut harness, "Удалить выделенную область Ctrl+Delete");
    assert_eq!(starts(&harness), vec![Time::ZERO, xfade_start]);
}

#[test]
fn shift_s_and_the_menus_split_at_both_edges_of_the_selection() {
    let mut harness = tape("span-split");
    let before = harness.state().editor.session().serial();
    let selected = |harness: &Window| -> Vec<Time> {
        let editor = &harness.state().editor;
        let project = editor.project();
        let items = project.tracks[0].items.iter();
        items
            .filter(|item| editor.is_selected(item.id))
            .map(|item| item.pos)
            .collect()
    };
    let cut = vec![Time::ZERO, secs(1.0), secs(2.0)];

    // без выделения Shift+S подсказывает, как выделить время, а по курсору не режет
    stroke(&mut harness, Modifiers::SHIFT, Key::S, "S");
    assert_eq!(starts(&harness), vec![Time::ZERO]);
    assert_eq!(
        notice(&harness),
        (
            NoticeKind::Info,
            "Выделения времени нет: протяните мышью по линейке над дорожками".into()
        )
    );
    assert_eq!(harness.state().editor.session().serial(), before);

    // Shift+S режет по обоим краям одним шагом; выделен кусок внутри, выделение времени стоит
    harness.state_mut().editor.select_time(secs(1.0), secs(2.0));
    stroke(&mut harness, Modifiers::SHIFT, Key::S, "S");
    assert_eq!(starts(&harness), cut);
    assert_eq!(selected(&harness), vec![secs(1.0)]);
    assert_eq!(selection(&harness), Some((secs(1.0), secs(2.0))));
    assert_eq!(
        notice(&harness),
        (
            NoticeKind::Info,
            "Разрезано по краям выделения 0:01.000–0:02.000, кусок внутри выделен".into()
        )
    );
    key(&mut harness, CTRL, Key::Z);
    assert_eq!(starts(&harness), vec![Time::ZERO]);

    // в меню «Элемент» команда стоит с клавишами и без выделения серая
    harness.state_mut().editor.clear_time_selection();
    harness.run_steps(2);
    click(&mut harness, "Элемент");
    assert!(harness
        .get_by_label("Разрезать по выделению Shift+S")
        .accesskit_node()
        .is_disabled());
    key(&mut harness, Modifiers::NONE, Key::Escape);
    harness.state_mut().editor.select_time(secs(1.0), secs(2.0));
    click(&mut harness, "Элемент");
    click(&mut harness, "Разрезать по выделению Shift+S");
    assert_eq!(starts(&harness), cut);
    key(&mut harness, CTRL, Key::Z);

    // меню линейки: без выделения пункт серый, с выделением режет и закрывается
    harness.state_mut().editor.clear_time_selection();
    harness.run_steps(2);
    let inside = on_ruler(&harness, 1.5);
    right_click(&mut harness, inside);
    assert!(harness
        .get_by_label("Разрезать по выделению")
        .accesskit_node()
        .is_disabled());
    key(&mut harness, Modifiers::NONE, Key::Escape);
    harness.state_mut().editor.select_time(secs(1.0), secs(2.0));
    right_click(&mut harness, inside);
    click(&mut harness, "Разрезать по выделению");
    assert_eq!(starts(&harness), cut);
    assert_eq!(selected(&harness), vec![secs(1.0)]);
    assert!(
        harness.query_by_label("Снять выделение").is_none(),
        "меню закрылось"
    );
}
