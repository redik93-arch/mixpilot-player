//! Маркеры на линейке: щелчок по флажку, перенос мышью, имя, меню флажка.
//!
//! Окно здесь с настоящим временем между кадрами: иначе два щелчка подряд не стали бы двойным.

mod common;

use common::secs;
use common::window::{
    add_recording, click, double_click, down, drag, hold, key, live_window, move_to, press, release, stroke,
    type_text, up, Window, CTRL,
};
use egui::{accesskit::Role, CursorIcon, Key, Modifiers, Pos2, Rect};
use egui_kittest::kittest::Queryable;
use mixpilot_editor::drag::Held;
use mixpilot_editor_core::{Marker, MarkerId, Time};

/// Окно с записью в 2 с и маркером без имени на 0,8 с. Курсор стоит на 0,2 с.
fn tape(name: &str) -> (Window, MarkerId) {
    let (mut harness, _) = live_window(vec![]);
    add_recording(&mut harness, name, 2.0);
    let editor = &mut harness.state_mut().editor;
    editor.clear_selection();
    editor.set_cursor(secs(0.8));
    let marker = editor.add_marker().expect("маркер встал");
    editor.set_cursor(secs(0.2));
    harness.run_steps(2);
    (harness, marker)
}

/// Флажок маркера на линейке: по имени, а у маркера без имени — по номеру.
fn flag(harness: &Window, name: &str) -> Rect {
    harness.get_by_label(&format!("Маркер {name}")).rect()
}

/// Двойной щелчок по флажку: так открывают поле с именем маркера.
fn double_click_flag(harness: &mut Window, name: &str) {
    let at = flag(harness, name).center();
    double_click(harness, at);
}

fn ruler(harness: &Window) -> Rect {
    harness.get_by_label("Линейка времени").rect()
}

/// Где на экране стоит момент времени.
fn x_of(harness: &Window, time: Time) -> f32 {
    ruler(harness).left() + harness.state().editor.view.x_of(time) as f32
}

/// Сколько секунд занимает точка экрана.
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

fn recorded(harness: &Window, id: MarkerId) -> Marker {
    harness
        .state()
        .editor
        .project()
        .marker(id)
        .expect("маркер в проекте")
        .clone()
}

fn shown(harness: &Window, id: MarkerId) -> Marker {
    harness
        .state()
        .editor
        .shown()
        .marker(id)
        .expect("маркер на ленте")
        .clone()
}

fn steps(harness: &Window) -> u64 {
    harness.state().editor.session().serial()
}

fn cursor(harness: &Window) -> Time {
    harness.state().editor.cursor()
}

fn notice(harness: &Window) -> String {
    harness
        .state()
        .editor
        .notice()
        .expect("редактор что-то сообщил")
        .text
        .clone()
}

/// Что сейчас набрано в поле имени.
fn typed(harness: &Window) -> String {
    harness.get_by_role(Role::TextInput).value().unwrap_or_default()
}

fn field_is_open(harness: &Window) -> bool {
    harness.query_by_role(Role::TextInput).is_some()
}

#[test]
fn a_click_on_a_flag_puts_the_cursor_on_the_marker() {
    let (mut harness, marker) = tape("markers-click");
    let before = steps(&harness);
    let ruler = ruler(&harness);
    let flag_rect = flag(&harness, "1");
    // флажок стоит в полосе маркеров, сразу справа от линии своего маркера
    assert!((flag_rect.left() - x_of(&harness, secs(0.8))).abs() < 0.5);
    assert!(flag_rect.top() >= ruler.top() && flag_rect.bottom() < ruler.center().y);

    // указатель над флажком показывает, что его можно взять
    harness.event(egui::Event::PointerMoved(flag_rect.center()));
    harness.run_steps(2);
    assert_eq!(harness.output().platform_output.cursor_icon, CursorIcon::Grab);

    // щелчок по флажку: курсор встаёт точно на маркер, а не под указатель
    press(&mut harness, flag_rect.center(), Modifiers::NONE);
    assert_eq!(cursor(&harness), secs(0.8));

    assert_eq!(
        harness.state().naming_marker(),
        None,
        "один щелчок имени не спрашивает"
    );

    // рука дрогнула на пару точек: это всё ещё щелчок, маркер на месте. Между щелчками прошло
    // полсекунды, иначе они сложились бы в двойной
    harness.state_mut().editor.set_cursor(secs(0.2));
    harness.run_steps(30);
    down(&mut harness, flag_rect.center(), Modifiers::NONE);
    move_to(&mut harness, flag_rect.center() + egui::vec2(3.0, 2.0));
    assert!(harness.state().editor.drag().is_none());
    up(&mut harness, flag_rect.center() + egui::vec2(3.0, 2.0));
    assert_eq!(cursor(&harness), secs(0.8));
    assert_eq!(recorded(&harness, marker).pos, secs(0.8));
    assert_eq!(harness.state().naming_marker(), None);

    // щелчок по линейке ниже флажков, там, где подписи времени: курсор встаёт под указатель, а
    // рядом с маркером прилипает к нему. С Alt не прилипает
    let x = x_of(&harness, secs(0.8));
    let below = |dx: f32| Pos2::new(x + dx, ruler.bottom() - 6.0);
    press(&mut harness, below(20.0), Modifiers::NONE);
    assert_near(cursor(&harness), secs(0.8) + px(&harness, 20.0));
    press(&mut harness, below(5.0), Modifiers::NONE);
    assert_eq!(cursor(&harness), secs(0.8));
    press(&mut harness, below(5.0), Modifiers::ALT);
    assert_ne!(cursor(&harness), secs(0.8));
    assert_near(cursor(&harness), secs(0.8) + px(&harness, 5.0));

    assert_eq!(steps(&harness), before, "щелчки проект не меняют");
    assert!(harness.state().editor.drag().is_none());
    assert_eq!(harness.state().naming_marker(), None);
}

#[test]
fn dragging_a_flag_moves_the_marker() {
    let (mut harness, marker) = tape("markers-drag");
    harness.state_mut().editor.set_cursor(secs(1.5));
    harness.run_steps(2);
    let before = steps(&harness);
    let grab = flag(&harness, "1").center();
    let hint = "Двойной щелчок — имя";

    // указатель постоял над флажком: появилась подсказка
    move_to(&mut harness, grab);
    harness.run_steps(60);
    assert!(harness.query_by_label_contains(hint).is_some());

    down(&mut harness, grab, Modifiers::NONE);
    assert!(
        harness.state().editor.drag().is_none(),
        "нажали, но не повели: жеста ещё нет"
    );
    move_to(&mut harness, grab + egui::vec2(60.0, 0.0));
    assert!(
        harness.query_by_label_contains(hint).is_none(),
        "пока флажок несут, подсказка не закрывает подпись жеста"
    );
    let editor = &harness.state().editor;
    assert_eq!(editor.drag().map(|d| d.held()), Some(Held::Marker(marker)));
    assert_near(shown(&harness, marker).pos, secs(0.8) + px(&harness, 60.0));
    assert_eq!(
        recorded(&harness, marker).pos,
        secs(0.8),
        "в проекте маркер пока на прежнем месте"
    );
    assert_eq!(steps(&harness), before);
    assert_eq!(harness.output().platform_output.cursor_icon, CursorIcon::Grabbing);

    // маркер подошёл к курсору на пять точек: прилип, рядом с указателем подпись
    let to_cursor = x_of(&harness, secs(1.5)) - x_of(&harness, secs(0.8));
    let near_cursor = grab + egui::vec2(to_cursor + 5.0, 0.0);
    move_to(&mut harness, near_cursor);
    let editor = &harness.state().editor;
    assert_eq!(shown(&harness, marker).pos, secs(1.5));
    assert_eq!(editor.drag().unwrap().snapped(), Some(secs(1.5)));
    let moved = "Маркер: 0:01.500 (+0,70 с)";
    assert_eq!(editor.drag_readout().unwrap(), moved);

    up(&mut harness, near_cursor);
    let editor = &harness.state().editor;
    assert!(editor.drag().is_none());
    assert_eq!(recorded(&harness, marker).pos, secs(1.5));
    assert_eq!(steps(&harness), before + 1);
    assert_eq!(editor.session().undo_label(), Some("Передвинуть маркер"));
    assert_eq!(notice(&harness), moved);

    key(&mut harness, CTRL, Key::Z);
    assert_eq!(recorded(&harness, marker).pos, secs(0.8));

    // с клавишей Alt маркер не прилипает: встаёт туда, куда его привёл указатель
    drag(&mut harness, grab, near_cursor, Modifiers::ALT);
    let pos = recorded(&harness, marker).pos;
    assert_ne!(pos, secs(1.5));
    assert_near(pos, secs(1.5) + px(&harness, 5.0));
    assert_eq!(cursor(&harness), secs(1.5), "протяжка флажка курсор не двигает");
    key(&mut harness, CTRL, Key::Z);
    assert_eq!(steps(&harness), before);

    // Escape бросает жест: маркер возвращается, и до отпускания кнопки ничего не происходит
    down(&mut harness, grab, Modifiers::NONE);
    move_to(&mut harness, grab + egui::vec2(90.0, 0.0));
    assert!(harness.state().editor.drag().is_some());
    key(&mut harness, Modifiers::NONE, Key::Escape);
    assert!(harness.state().editor.drag().is_none());
    assert_eq!(shown(&harness, marker).pos, secs(0.8));
    assert_eq!(notice(&harness), "Правка мышью отменена");
    move_to(&mut harness, grab + egui::vec2(140.0, 0.0));
    up(&mut harness, grab + egui::vec2(140.0, 0.0));
    assert_eq!(recorded(&harness, marker).pos, secs(0.8));
    assert_eq!(steps(&harness), before);
    assert_eq!(cursor(&harness), secs(1.5), "брошенный жест курсор не двигает");
}

#[test]
fn a_double_click_on_a_flag_names_the_marker() {
    let (mut harness, marker) = tape("markers-name");
    let before = steps(&harness);
    let name = |harness: &Window| recorded(harness, marker).name;

    double_click_flag(&mut harness, "1");
    assert_eq!(harness.state().naming_marker(), Some(marker));
    let field = harness.get_by_role(Role::TextInput);
    assert!(field.is_focused(), "поле сразу принимает клавиши");
    // поле стоит на линейке у своего маркера
    let ruler = ruler(&harness);
    assert!((field.rect().left() - x_of(&harness, secs(0.8))).abs() < 0.5);
    assert!(field.rect().top() >= ruler.top() && field.rect().bottom() <= ruler.bottom());
    assert_eq!(typed(&harness), "");
    assert_eq!(steps(&harness), before, "сам двойной щелчок проект не меняет");

    type_text(&mut harness, "начало");
    assert_eq!(typed(&harness), "начало");
    assert_eq!(name(&harness), "", "пока имя набирают, в проекте оно прежнее");
    key(&mut harness, Modifiers::NONE, Key::Enter);
    assert_eq!(harness.state().naming_marker(), None);
    assert!(!field_is_open(&harness));
    assert_eq!(name(&harness), "начало");
    assert_eq!(notice(&harness), "Маркер назван «начало»");
    assert_eq!(
        harness.state().editor.session().undo_label(),
        Some("Переименовать маркер")
    );
    assert_eq!(steps(&harness), before + 1);

    // на флажке теперь имя. В поле оно выделено целиком: новое набирается поверх него
    double_click_flag(&mut harness, "начало");
    assert_eq!(typed(&harness), "начало");
    type_text(&mut harness, "конец");
    assert_eq!(typed(&harness), "конец");
    // Escape оставляет прежнее имя
    key(&mut harness, Modifiers::NONE, Key::Escape);
    assert!(!field_is_open(&harness));
    assert_eq!(name(&harness), "начало");
    assert_eq!(steps(&harness), before + 1);

    // Enter с тем же именем ничего не записывает
    double_click_flag(&mut harness, "начало");
    key(&mut harness, Modifiers::NONE, Key::Enter);
    assert!(!field_is_open(&harness));
    assert_eq!(steps(&harness), before + 1);

    // щелчок мимо поля принимает набранное
    double_click_flag(&mut harness, "начало");
    type_text(&mut harness, "  конец ");
    let lane = harness.get_by_label("Лента дорожки 1").rect();
    press(
        &mut harness,
        Pos2::new(lane.right() - 40.0, lane.center().y),
        Modifiers::NONE,
    );
    assert!(!field_is_open(&harness));
    assert_eq!(name(&harness), "конец", "пробелы по краям в имя не вошли");
    assert_eq!(steps(&harness), before + 2);

    // пустое имя убирает прежнее: на флажке снова номер
    double_click_flag(&mut harness, "конец");
    key(&mut harness, Modifiers::NONE, Key::Backspace);
    assert_eq!(typed(&harness), "");
    key(&mut harness, Modifiers::NONE, Key::Enter);
    assert_eq!(name(&harness), "");
    assert_eq!(notice(&harness), "Имя маркера убрано");
    assert!(harness.query_by_label("Маркер 1").is_some());

    // длинное имя: в поле входит сорок знаков, на флажке оно обрезано, а называется целиком
    let wordy = "вступление перед первым куплетом и ещё немного слов";
    double_click_flag(&mut harness, "1");
    type_text(&mut harness, wordy);
    key(&mut harness, Modifiers::NONE, Key::Enter);
    let long = name(&harness);
    assert_eq!(long, wordy.chars().take(40).collect::<String>());
    assert!(flag(&harness, &long).width() < 200.0);
}

#[test]
fn keys_belong_to_the_name_while_it_is_typed() {
    let (mut harness, marker) = tape("markers-typing");
    // элемент выделен, и флажок стоит над ним: клавишам S, M, Delete, Home и пробелу было бы
    // что сделать
    harness.state_mut().editor.select_all();
    harness.run_steps(2);
    let before = steps(&harness);

    double_click_flag(&mut harness, "1");
    assert_eq!(cursor(&harness), secs(0.8));
    stroke(&mut harness, Modifiers::NONE, Key::S, "s");
    stroke(&mut harness, Modifiers::NONE, Key::M, "m");
    stroke(&mut harness, Modifiers::NONE, Key::Space, " ");
    stroke(&mut harness, Modifiers::SHIFT, Key::M, "M");
    stroke(&mut harness, Modifiers::NONE, Key::Delete, "");
    stroke(&mut harness, Modifiers::NONE, Key::Home, "");
    stroke(&mut harness, CTRL, Key::S, "");
    assert_eq!(typed(&harness), "sm M");
    let editor = &harness.state().editor;
    assert_eq!(
        editor.project().item_count(),
        1,
        "S не разрезала и Delete не удалила"
    );
    assert_eq!(editor.project().markers.len(), 1, "M не поставила маркер");
    assert!(!editor.playing(), "пробел не пустил звук");
    assert_eq!(cursor(&harness), secs(0.8), "Home не увела курсор");
    assert_eq!(steps(&harness), before);
    assert_eq!(harness.state().naming_marker(), Some(marker));

    // Ctrl+Z в поле отменяет набранное, а не правку в проекте
    key(&mut harness, CTRL, Key::Z);
    assert_eq!(steps(&harness), before);
    assert_eq!(harness.state().editor.project().markers.len(), 1);

    // имя принято: клавиши снова командуют редактором
    key(&mut harness, Modifiers::NONE, Key::Escape);
    assert_eq!(recorded(&harness, marker).name, "");
    stroke(&mut harness, Modifiers::NONE, Key::M, "m");
    assert_eq!(harness.state().editor.project().markers.len(), 2);
    assert!(!field_is_open(&harness));
}

#[test]
fn the_menu_of_a_flag_renames_and_removes() {
    let (mut harness, marker) = tape("markers-menu");
    let before = steps(&harness);

    // правая кнопка открывает меню; ни курсор, ни маркер при этом не двигаются
    harness.get_by_label("Маркер 1").click_secondary();
    harness.run_steps(3);
    assert_eq!(cursor(&harness), secs(0.2));
    assert!(harness.state().editor.drag().is_none());
    click(&mut harness, "Переименовать");
    assert_eq!(harness.state().naming_marker(), Some(marker));
    assert!(harness.get_by_role(Role::TextInput).is_focused());
    assert!(
        harness.query_by_label("Переименовать").is_none(),
        "меню закрылось"
    );
    type_text(&mut harness, "конец");
    key(&mut harness, Modifiers::NONE, Key::Enter);
    assert_eq!(recorded(&harness, marker).name, "конец");
    assert_eq!(steps(&harness), before + 1);

    harness.get_by_label("Маркер конец").click_secondary();
    harness.run_steps(3);
    click(&mut harness, "Удалить маркер");
    let editor = &harness.state().editor;
    assert!(editor.project().markers.is_empty());
    assert_eq!(notice(&harness), "Маркер удалён");
    assert_eq!(editor.session().undo_label(), Some("Удалить маркер"));
    assert!(harness.query_by_label("Маркер конец").is_none());
    assert!(harness.query_by_label("Удалить маркер").is_none());

    // отмена возвращает маркер вместе с именем
    key(&mut harness, CTRL, Key::Z);
    assert_eq!(recorded(&harness, marker).name, "конец");
    assert!(harness.query_by_label("Маркер конец").is_some());
    assert_eq!(recorded(&harness, marker).pos, secs(0.8));
}

#[test]
fn shift_m_places_a_marker_and_asks_its_name() {
    let (mut harness, first) = tape("markers-shift-m");
    harness.state_mut().editor.set_cursor(secs(1.4));
    harness.run_steps(2);
    let before = steps(&harness);
    let newest = |harness: &Window| {
        let markers = &harness.state().editor.project().markers;
        markers
            .iter()
            .map(|m| m.id)
            .max_by_key(|id| id.0)
            .expect("маркеры есть")
    };

    // настоящая клавиатура присылает и клавишу, и букву: буква в имя попасть не должна
    stroke(&mut harness, Modifiers::SHIFT, Key::M, "M");
    assert_eq!(harness.state().editor.project().markers.len(), 2);
    let second = newest(&harness);
    assert_ne!(second, first);
    assert_eq!(recorded(&harness, second).pos, secs(1.4));
    assert_eq!(harness.state().naming_marker(), Some(second));
    let field = harness.get_by_role(Role::TextInput);
    assert!(field.is_focused());
    assert!((field.rect().left() - x_of(&harness, secs(1.4))).abs() < 0.5);
    assert_eq!(typed(&harness), "");
    type_text(&mut harness, "конец");
    key(&mut harness, Modifiers::NONE, Key::Enter);
    assert_eq!(recorded(&harness, second).name, "конец");
    assert_eq!(recorded(&harness, first).name, "");
    assert_eq!(steps(&harness), before + 2, "маркер и его имя — два шага отмены");

    // Escape вместо имени: маркер остаётся, имени у него нет
    harness.state_mut().editor.set_cursor(secs(0.4));
    harness.run_steps(2);
    stroke(&mut harness, Modifiers::SHIFT, Key::M, "M");
    let third = newest(&harness);
    type_text(&mut harness, "лишнее");
    key(&mut harness, Modifiers::NONE, Key::Escape);
    assert!(!field_is_open(&harness));
    assert_eq!(recorded(&harness, third).name, "");
    assert_eq!(recorded(&harness, third).pos, secs(0.4));
    assert_eq!(steps(&harness), before + 3);

    // та же команда из меню: поле открывается и сразу принимает клавиши
    harness.state_mut().editor.set_cursor(secs(1.8));
    harness.run_steps(2);
    click(&mut harness, "Вставка");
    click(&mut harness, "Маркер с именем… Shift+M");
    let fourth = newest(&harness);
    assert_eq!(harness.state().naming_marker(), Some(fourth));
    assert!(harness.get_by_role(Role::TextInput).is_focused());
    type_text(&mut harness, "хвост");
    key(&mut harness, Modifiers::NONE, Key::Enter);
    assert_eq!(recorded(&harness, fourth).name, "хвост");
    let names: Vec<String> = harness
        .state()
        .editor
        .project()
        .markers
        .iter()
        .map(|m| m.name.clone())
        .collect();
    assert_eq!(
        names,
        ["", "", "конец", "хвост"],
        "маркеры идут по порядку на ленте"
    );

    // курсор за правым краем окна: лента подвигается, и поле стоит у своего маркера
    let editor = &mut harness.state_mut().editor;
    editor.view.px_per_sec = 2000.0;
    editor.view.left = 0.0;
    editor.set_cursor(secs(1.9));
    harness.run_steps(2);
    let ruler = ruler(&harness);
    assert!(x_of(&harness, secs(1.9)) > ruler.right());
    stroke(&mut harness, Modifiers::SHIFT, Key::M, "M");
    let field = harness.get_by_role(Role::TextInput).rect();
    assert!(ruler.x_range().contains(x_of(&harness, secs(1.9))));
    assert!(field.left() >= ruler.left() && field.right() <= ruler.right() + 0.5);
    assert!(field.left() <= x_of(&harness, secs(1.9)) + 0.5);
    key(&mut harness, Modifiers::NONE, Key::Escape);
}

#[test]
fn the_name_field_goes_away_with_its_marker() {
    let (mut harness, first) = tape("markers-gone");
    stroke(&mut harness, Modifiers::SHIFT, Key::M, "M");
    assert!(field_is_open(&harness));
    type_text(&mut harness, "лишний");

    // маркера не стало, пока его имя набирали (здесь отменой; так же было бы с новым проектом)
    harness.state_mut().editor.undo();
    harness.run_steps(3);
    assert!(!field_is_open(&harness));
    assert_eq!(harness.state().naming_marker(), None);
    let markers = &harness.state().editor.project().markers;
    assert_eq!(markers.len(), 1);
    assert_eq!((markers[0].id, markers[0].name.as_str()), (first, ""));

    // клавиши вернулись к редактору
    stroke(&mut harness, Modifiers::NONE, Key::M, "m");
    assert_eq!(harness.state().editor.project().markers.len(), 2);
    assert!(!field_is_open(&harness));
}

#[test]
fn a_key_held_too_long_does_not_write_into_the_name() {
    let (mut harness, _first) = tape("markers-held");
    // Shift+M нажали и держат: клавиатура шлёт повторы, каждый со своей буквой
    hold(&mut harness, Modifiers::SHIFT, Key::M, "M", 4);
    assert_eq!(
        harness.state().editor.project().markers.len(),
        2,
        "маркер встал один раз"
    );
    assert!(harness.get_by_role(Role::TextInput).is_focused());
    assert_eq!(typed(&harness), "", "повторы зажатой клавиши в имя не попали");

    // следующую букву нажали, ещё не отпустив прежнюю клавишу, как печатают быстро: она в имени
    hold(&mut harness, Modifiers::NONE, Key::Y, "н", 0);
    assert_eq!(typed(&harness), "н");
    release(&mut harness, Key::Y);
    // прежняя клавиша всё ещё зажата и всё ещё молчит
    hold(&mut harness, Modifiers::NONE, Key::M, "м", 0);
    assert_eq!(typed(&harness), "н");

    // отпустили и нажали снова: теперь это буква, и зажатая она повторяется, как в любом поле
    release(&mut harness, Key::M);
    hold(&mut harness, Modifiers::NONE, Key::M, "м", 2);
    release(&mut harness, Key::M);
    assert_eq!(typed(&harness), "нммм");
    key(&mut harness, Modifiers::NONE, Key::Escape);
}
