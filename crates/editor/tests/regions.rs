//! Регионы на линейке: регион из выделения времени (Shift+R, меню линейки, меню «Вставка»),
//! щелчок и двойной щелчок по региону, его меню, перенос мышью, выделение от курсора с Shift.
//!
//! Окно здесь с настоящим временем между кадрами: иначе два щелчка подряд не стали бы двойным.

mod common;

use common::secs;
use common::window::{
    add_recording, click, double_click, down, drag, key, live_window, move_to, press, right_click, stroke,
    type_text, up, Window, CTRL,
};
use egui::{accesskit::Role, pos2, vec2, Key, Modifiers, Pos2, Rect};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_editor::drag::Held;
use mixpilot_editor::editor::NoticeKind;
use mixpilot_editor_core::{Marker, MarkerId, Time};

/// Окно с записью в 4 с. Курсор стоит на 0,2 с, выделения нет.
fn tape(name: &str) -> Window {
    let (mut harness, _) = live_window(vec![]);
    add_recording(&mut harness, name, 4.0);
    let editor = &mut harness.state_mut().editor;
    editor.clear_selection();
    editor.set_cursor(secs(0.2));
    harness.run_steps(2);
    harness
}

/// То же окно с регионом без имени с 1 по 2 с.
fn tape_with_region(name: &str) -> (Window, MarkerId) {
    let mut harness = tape(name);
    let editor = &mut harness.state_mut().editor;
    editor.select_time(secs(1.0), secs(2.0));
    let region = editor.add_region().expect("регион встал");
    editor.clear_time_selection();
    harness.run_steps(2);
    (harness, region)
}

fn ruler(harness: &Window) -> Rect {
    harness.get_by_label("Линейка времени").rect()
}

/// Где на экране стоит момент `seconds`.
fn x_of(harness: &Window, seconds: f64) -> f32 {
    ruler(harness).left() + harness.state().editor.view.x_of(secs(seconds)) as f32
}

/// Точка в полосе маркеров над моментом `seconds`: там лежат флажки и полосы регионов.
fn in_band(harness: &Window, seconds: f64) -> Pos2 {
    pos2(x_of(harness, seconds), ruler(harness).top() + 8.0)
}

/// Точка на линейке ниже полосы маркеров, там, где подписи времени.
fn on_ruler(harness: &Window, seconds: f64) -> Pos2 {
    pos2(x_of(harness, seconds), ruler(harness).bottom() - 6.0)
}

/// Сколько времени занимает точка экрана.
fn px(harness: &Window, points: f32) -> Time {
    Time::from_secs_f64(points as f64 / harness.state().editor.view.px_per_sec)
}

/// Место совпало с точностью до сэмпла: путь указателя считается в точках экрана.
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

fn region_of(harness: &Window, id: MarkerId) -> Marker {
    harness
        .state()
        .editor
        .project()
        .marker(id)
        .expect("регион в проекте")
        .clone()
}

fn markers(harness: &Window) -> Vec<Marker> {
    harness.state().editor.project().markers.clone()
}

fn steps(harness: &Window) -> u64 {
    harness.state().editor.session().serial()
}

fn cursor(harness: &Window) -> Time {
    harness.state().editor.cursor()
}

fn selection(harness: &Window) -> Option<(Time, Time)> {
    harness.state().editor.time_selection()
}

fn notice(harness: &Window) -> (NoticeKind, String) {
    let notice = harness.state().editor.notice().expect("редактор что-то сообщил");
    (notice.kind, notice.text.clone())
}

fn undo_label(harness: &Window) -> Option<&'static str> {
    harness.state().editor.session().undo_label()
}

fn is_disabled(harness: &Window, label: &str) -> bool {
    harness.get_by_label(label).accesskit_node().is_disabled()
}

#[test]
fn shift_r_makes_a_region_from_the_selected_time() {
    let mut harness = tape("regions-shift-r");
    let before = steps(&harness);

    // без выделения региону не на что лечь: клавиша подсказывает, как выделить время
    stroke(&mut harness, Modifiers::SHIFT, Key::R, "R");
    assert!(markers(&harness).is_empty());
    assert_eq!(
        notice(&harness),
        (
            NoticeKind::Info,
            "Выделения времени нет: протяните мышью по линейке, потом Shift+R".into()
        )
    );
    assert_eq!(steps(&harness), before);

    // протянули по линейке и нажали Shift+R: регион лёг ровно на выделенное время
    let (from, to) = (on_ruler(&harness, 1.0), on_ruler(&harness, 2.0));
    drag(&mut harness, from, to, Modifiers::NONE);
    let (start, end) = selection(&harness).expect("время выделено");
    let cursor_before = cursor(&harness);
    stroke(&mut harness, Modifiers::SHIFT, Key::R, "R");
    let made = markers(&harness);
    assert_eq!(made.len(), 1);
    assert_eq!(
        (made[0].pos, made[0].end, made[0].name.as_str()),
        (start, Some(end), "")
    );
    let (kind, text) = notice(&harness);
    assert_eq!(kind, NoticeKind::Info);
    assert!(
        text.starts_with("Регион 0:01.") && text.ends_with("имя даёт двойной щелчок по нему на линейке"),
        "{text}"
    );
    assert_eq!(undo_label(&harness), Some("Создать регион"));
    assert_eq!(steps(&harness), before + 1);
    assert_eq!(selection(&harness), Some((start, end)), "выделение остаётся");
    assert_eq!(cursor(&harness), cursor_before);

    // полоса региона лежит в полосе маркеров от начала до конца региона
    let band = harness.get_by_label("Регион 1").rect();
    let ruler_rect = ruler(&harness);
    assert!((band.left() - x_of(&harness, start.as_secs_f64())).abs() < 0.5);
    assert!((band.right() - x_of(&harness, end.as_secs_f64())).abs() < 0.5);
    assert!(band.top() >= ruler_rect.top() && band.bottom() < ruler_rect.center().y);

    key(&mut harness, CTRL, Key::Z);
    assert!(markers(&harness).is_empty());
    assert!(harness.query_by_label("Регион 1").is_none());
    assert_eq!(selection(&harness), Some((start, end)));

    // та же команда в меню «Вставка»: без выделения пункт серый
    click(&mut harness, "Вставка");
    click(&mut harness, "Создать регион из выделения Shift+R");
    assert_eq!(markers(&harness).len(), 1);
    key(&mut harness, Modifiers::NONE, Key::Escape);
    assert_eq!(selection(&harness), None);
    click(&mut harness, "Вставка");
    assert!(is_disabled(&harness, "Создать регион из выделения Shift+R"));
    key(&mut harness, Modifiers::NONE, Key::Escape);
    assert_eq!(markers(&harness).len(), 1);
}

#[test]
fn the_ruler_menu_makes_a_region() {
    let mut harness = tape("regions-ruler-menu");
    let inside = on_ruler(&harness, 2.5);

    // без выделения пункт серый
    right_click(&mut harness, inside);
    assert!(is_disabled(&harness, "Создать регион из выделения"));
    key(&mut harness, Modifiers::NONE, Key::Escape);

    harness.state_mut().editor.select_time(secs(2.0), secs(3.0));
    right_click(&mut harness, inside);
    click(&mut harness, "Создать регион из выделения");
    let made = markers(&harness);
    assert_eq!(made.len(), 1);
    assert_eq!((made[0].pos, made[0].end), (secs(2.0), Some(secs(3.0))));
    assert_eq!(selection(&harness), Some((secs(2.0), secs(3.0))));
    assert!(
        harness.query_by_label("Создать регион из выделения").is_none(),
        "меню закрылось"
    );
}

#[test]
fn a_click_on_a_region_puts_the_cursor_at_its_start() {
    let (mut harness, region) = tape_with_region("regions-click");
    let before = steps(&harness);

    // указатель постоял над регионом: подсказка говорит, что с ним можно сделать
    let at = in_band(&harness, 1.6);
    move_to(&mut harness, at);
    harness.run_steps(60);
    assert!(harness
        .query_by_label_contains("Щелчок — курсор в начало региона")
        .is_some());

    // щелчок в любом месте полосы региона, даже у самого конца: курсор в начало региона
    for seconds in [1.5, 1.95] {
        harness.state_mut().editor.set_cursor(secs(0.2));
        harness.run_steps(30);
        let at = in_band(&harness, seconds);
        press(&mut harness, at, Modifiers::NONE);
        assert_eq!(cursor(&harness), secs(1.0));
        assert_eq!(
            harness.state().naming_marker(),
            None,
            "один щелчок имени не спрашивает"
        );
    }

    // щелчок по линейке ниже полосы ставит курсор под указатель
    harness.run_steps(30);
    let at = on_ruler(&harness, 1.5);
    press(&mut harness, at, Modifiers::NONE);
    assert_near(cursor(&harness), secs(1.5));

    // правее конца региона полосы нет: щелчок там ставит курсор под указатель
    harness.run_steps(30);
    let at = in_band(&harness, 2.5);
    press(&mut harness, at, Modifiers::NONE);
    assert_near(cursor(&harness), secs(2.5));

    // лента ушла вправо, начало региона с его флажком за левым краем окна: полоса всё ещё
    // принимает щелчок
    let editor = &mut harness.state_mut().editor;
    editor.view.left = 1.3;
    editor.set_cursor(secs(3.0));
    harness.run_steps(30);
    assert!(x_of(&harness, 1.0) < ruler(&harness).left());
    let at = in_band(&harness, 1.6);
    press(&mut harness, at, Modifiers::NONE);
    assert_eq!(cursor(&harness), secs(1.0));

    assert_eq!(region_of(&harness, region).pos, secs(1.0));
    assert_eq!(steps(&harness), before, "щелчки проект не меняют");
    assert!(harness.state().editor.drag().is_none());
}

#[test]
fn a_double_click_on_a_region_names_it() {
    let (mut harness, region) = tape_with_region("regions-name");
    let before = steps(&harness);

    let at = in_band(&harness, 1.5);

    double_click(&mut harness, at);
    assert_eq!(harness.state().naming_marker(), Some(region));
    let field = harness.get_by_role(Role::TextInput);
    assert!(field.is_focused(), "поле сразу принимает клавиши");
    // поле стоит на линейке у начала региона, пустое поле подсказывает, что в нём набирают
    assert!((field.rect().left() - x_of(&harness, 1.0)).abs() < 0.5);
    assert_eq!(field.accesskit_node().placeholder(), Some("имя региона"));
    assert_eq!(steps(&harness), before);

    type_text(&mut harness, "припев");
    key(&mut harness, Modifiers::NONE, Key::Enter);
    assert_eq!(harness.state().naming_marker(), None);
    assert_eq!(region_of(&harness, region).name, "припев");
    assert_eq!(notice(&harness).1, "Регион назван «припев»");
    assert_eq!(undo_label(&harness), Some("Переименовать регион"));
    assert_eq!(steps(&harness), before + 1);
    assert!(harness.query_by_label("Регион припев").is_some());

    // пустое имя убирает прежнее: на полосе снова номер
    let at = in_band(&harness, 1.5);
    double_click(&mut harness, at);
    key(&mut harness, Modifiers::NONE, Key::Backspace);
    key(&mut harness, Modifiers::NONE, Key::Enter);
    assert_eq!(region_of(&harness, region).name, "");
    assert_eq!(notice(&harness).1, "Имя региона убрано");
    assert!(harness.query_by_label("Регион 1").is_some());
}

/// Регион от маркера к маркеру: флажок маркера в его начале остаётся маркеру, он поверх полосы
/// региона, а флажок региона стоит правее.
#[test]
fn a_marker_at_the_start_of_a_region_keeps_its_flag() {
    let mut harness = tape("regions-marker-first");
    let editor = &mut harness.state_mut().editor;
    editor.set_cursor(secs(1.0));
    let marker = editor.add_marker().expect("маркер встал");
    editor.select_time(secs(1.0), secs(2.0));
    let region = editor.add_region().expect("регион встал");
    editor.clear_time_selection();
    harness.run_steps(2);

    // маркер поставлен раньше, но под ним полоса региона: двойной щелчок по флажку — его имя
    let flag = harness.get_by_label("Маркер 1").rect();
    assert!((flag.left() - x_of(&harness, 1.0)).abs() < 0.5);
    double_click(&mut harness, flag.center());
    assert_eq!(harness.state().naming_marker(), Some(marker));
    key(&mut harness, Modifiers::NONE, Key::Escape);
    assert_eq!(harness.state().naming_marker(), None);

    // сразу правее флажка маркера — регион
    double_click(&mut harness, pos2(flag.right() + 6.0, flag.center().y));
    assert_eq!(harness.state().naming_marker(), Some(region));
    key(&mut harness, Modifiers::NONE, Key::Escape);
    assert!(harness.query_by_label("Регион 2").is_some());
}

#[test]
fn the_menu_of_a_region_moves_the_cursor_selects_and_removes() {
    let (mut harness, region) = tape_with_region("regions-menu");
    let before = steps(&harness);
    let open_menu = |harness: &mut Window| {
        harness.get_by_label("Регион 1").click_secondary();
        harness.run_steps(3);
    };

    // правая кнопка открывает меню; ни курсор, ни регион при этом не двигаются
    open_menu(&mut harness);
    assert_eq!(cursor(&harness), secs(0.2));
    assert!(harness.state().editor.drag().is_none());
    click(&mut harness, "Курсор в конец региона");
    assert_eq!(cursor(&harness), secs(2.0));
    assert!(
        harness.query_by_label("Курсор в начало региона").is_none(),
        "меню закрылось"
    );

    open_menu(&mut harness);
    click(&mut harness, "Курсор в начало региона");
    assert_eq!(cursor(&harness), secs(1.0));

    open_menu(&mut harness);
    click(&mut harness, "Выделить время региона");
    assert_eq!(selection(&harness), Some((secs(1.0), secs(2.0))));
    assert_eq!(steps(&harness), before, "курсор и выделение проект не меняют");

    open_menu(&mut harness);
    click(&mut harness, "Переименовать");
    assert_eq!(harness.state().naming_marker(), Some(region));
    type_text(&mut harness, "куплет");
    key(&mut harness, Modifiers::NONE, Key::Enter);
    assert_eq!(region_of(&harness, region).name, "куплет");

    harness.get_by_label("Регион куплет").click_secondary();
    harness.run_steps(3);
    click(&mut harness, "Удалить регион");
    assert!(markers(&harness).is_empty());
    assert_eq!(notice(&harness), (NoticeKind::Info, "Регион удалён".into()));
    assert_eq!(undo_label(&harness), Some("Удалить регион"));
    key(&mut harness, CTRL, Key::Z);
    let back = region_of(&harness, region);
    assert_eq!(
        (back.pos, back.end, back.name.as_str()),
        (secs(1.0), Some(secs(2.0)), "куплет")
    );

    // у простого маркера в меню только имя и удаление
    harness.state_mut().editor.set_cursor(secs(3.0));
    harness.state_mut().editor.add_marker().expect("маркер встал");
    harness.run_steps(2);
    harness.get_by_label("Маркер 2").click_secondary();
    harness.run_steps(3);
    assert!(harness.query_by_label("Переименовать").is_some());
    assert!(harness.query_by_label("Удалить маркер").is_some());
    assert!(harness.query_by_label("Курсор в конец региона").is_none());
    assert!(harness.query_by_label("Выделить время региона").is_none());
    key(&mut harness, Modifiers::NONE, Key::Escape);
}

#[test]
fn a_region_is_cut_out_through_the_selection_of_its_time() {
    let (mut harness, _) = tape_with_region("regions-split");

    // время региона выделяют из его меню, Shift+S режет запись по краям региона
    harness.get_by_label("Регион 1").click_secondary();
    harness.run_steps(3);
    click(&mut harness, "Выделить время региона");
    stroke(&mut harness, Modifiers::SHIFT, Key::S, "S");
    let editor = &harness.state().editor;
    let items = &editor.project().tracks[0].items;
    let spans: Vec<(Time, Time)> = items.iter().map(|item| (item.pos, item.end())).collect();
    assert_eq!(
        spans,
        vec![
            (Time::ZERO, secs(1.0)),
            (secs(1.0), secs(2.0)),
            (secs(2.0), secs(4.0))
        ]
    );
    assert!(editor.is_selected(items[1].id) && editor.selection().len() == 1);
    assert_eq!(undo_label(&harness), Some("Разрезать"));
}

#[test]
fn dragging_a_region_moves_it_whole() {
    let (mut harness, region) = tape_with_region("regions-drag");
    let before = steps(&harness);
    let grab = in_band(&harness, 1.5);

    // взяли за середину полосы и повели: едет весь регион, длина та же
    down(&mut harness, grab, Modifiers::ALT);
    move_to(&mut harness, grab + vec2(30.0, 0.0));
    move_to(&mut harness, grab + vec2(60.0, 0.0));
    let editor = &harness.state().editor;
    assert_eq!(editor.drag().map(|d| d.held()), Some(Held::Marker(region)));
    let shown = editor.shown().marker(region).expect("регион на ленте").clone();
    assert_near(shown.pos, secs(1.0) + px(&harness, 60.0));
    assert_eq!(shown.end, Some(shown.pos + secs(1.0)));
    let readout = harness.state().readout().expect("подпись у указателя");
    assert!(readout.starts_with("Регион: 0:01."), "{readout}");
    assert_eq!(
        region_of(&harness, region).pos,
        secs(1.0),
        "в проекте регион пока на месте"
    );
    up(&mut harness, grab + vec2(60.0, 0.0));

    let moved = region_of(&harness, region);
    assert_near(moved.pos, secs(1.0) + px(&harness, 60.0));
    assert_eq!(moved.end, Some(moved.pos + secs(1.0)));
    assert_eq!(undo_label(&harness), Some("Передвинуть регион"));
    assert_eq!(steps(&harness), before + 1);
    assert_eq!(cursor(&harness), secs(0.2), "перенос региона курсор не двигает");
    key(&mut harness, CTRL, Key::Z);
    assert_eq!(region_of(&harness, region).pos, secs(1.0));
}

#[test]
fn shift_click_selects_time_from_the_cursor() {
    let mut harness = tape("regions-shift-click");
    harness.state_mut().editor.set_cursor(secs(0.5));
    harness.run_steps(2);

    // Shift+щелчок по линейке: от курсора до указателя. Курсор стоит, где стоял
    let at = on_ruler(&harness, 2.0);
    press(&mut harness, at, Modifiers::SHIFT);
    let (from, to) = selection(&harness).expect("время выделено");
    assert_eq!(from, secs(0.5));
    assert_near(to, secs(2.0));
    assert_eq!(cursor(&harness), secs(0.5));

    // Shift с протяжкой: край идёт за указателем, другой край — у курсора
    harness.run_steps(30);
    let (start, end) = (on_ruler(&harness, 3.0), on_ruler(&harness, 3.5));
    drag(&mut harness, start, end, Modifiers::SHIFT);
    let (from, to) = selection(&harness).expect("время выделено");
    assert_eq!(from, secs(0.5));
    assert_near(to, secs(3.5));
    assert_eq!(cursor(&harness), secs(0.5));

    // и влево от курсора: курсор остаётся на правом краю выделения
    let editor = &mut harness.state_mut().editor;
    editor.clear_time_selection();
    editor.set_cursor(secs(3.0));
    harness.run_steps(30);
    let at = on_ruler(&harness, 1.0);
    press(&mut harness, at, Modifiers::SHIFT);
    let (from, to) = selection(&harness).expect("время выделено");
    assert_near(from, secs(1.0));
    assert_eq!(to, secs(3.0));
    assert_eq!(cursor(&harness), secs(3.0));

    // Shift+щелчок по флажку маркера и по региону: от курсора точно до маркера и до начала
    // региона. Маркер при этом не берут и не двигают
    let editor = &mut harness.state_mut().editor;
    editor.set_cursor(secs(3.0));
    let marker = editor.add_marker().expect("маркер встал");
    editor.select_time(secs(1.5), secs(2.5));
    let region = editor.add_region().expect("регион встал");
    editor.clear_time_selection();
    editor.set_cursor(secs(0.5));
    harness.run_steps(30);
    let before = steps(&harness);

    // маркеры считаются по порядку на ленте: регион первый, маркер второй
    let flag = harness.get_by_label("Маркер 2").rect().center();
    press(&mut harness, flag, Modifiers::SHIFT);
    assert_eq!(selection(&harness), Some((secs(0.5), secs(3.0))));
    assert_eq!(cursor(&harness), secs(0.5));
    assert_eq!(region_of(&harness, marker).pos, secs(3.0));
    assert!(harness.state().editor.drag().is_none());

    harness.run_steps(30);
    let at = in_band(&harness, 2.0);
    press(&mut harness, at, Modifiers::SHIFT);
    assert_eq!(selection(&harness), Some((secs(0.5), secs(1.5))));
    assert_eq!(cursor(&harness), secs(0.5));
    assert_eq!(region_of(&harness, region).pos, secs(1.5));
    assert_eq!(steps(&harness), before, "выделение проект не меняет");
}

#[test]
fn a_click_on_the_ruler_sticks_to_the_end_of_a_region() {
    let (mut harness, _region) = tape_with_region("regions-snap");

    // в нескольких точках от конца региона курсор встаёт точно на конец
    let at = on_ruler(&harness, 2.0) + vec2(5.0, 0.0);
    press(&mut harness, at, Modifiers::NONE);
    assert_eq!(cursor(&harness), secs(2.0));

    // дальше курсор встаёт под указатель
    harness.run_steps(30);
    let at = on_ruler(&harness, 2.0) + vec2(20.0, 0.0);
    press(&mut harness, at, Modifiers::NONE);
    assert_near(cursor(&harness), secs(2.0) + px(&harness, 20.0));

    // с Alt не прилипает
    harness.run_steps(30);
    let at = on_ruler(&harness, 2.0) + vec2(5.0, 0.0);
    press(&mut harness, at, Modifiers::ALT);
    assert_ne!(cursor(&harness), secs(2.0));
    assert_near(cursor(&harness), secs(2.0) + px(&harness, 5.0));
}
