//! Имена элементов: F2, двойной щелчок по элементу, пункт меню элемента и меню «Элемент».
//!
//! Окно здесь с настоящим временем между кадрами: иначе два щелчка подряд не стали бы двойным.

mod common;

use common::secs;
use common::window::{
    add_recording, click, double_click, key, live_window, press, right_click, stroke, type_text, Window, CTRL,
};
use egui::{accesskit::Role, pos2, Key, Modifiers, Pos2, Rect};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_editor::editor::NoticeKind;
use mixpilot_editor_core::ItemId;

/// Окно с записью в 4 с, разрезанной на 2 с: два элемента с именем файла. Ничего не выделено,
/// курсор стоит на 0,5 с.
fn tape(name: &str) -> (Window, ItemId, ItemId) {
    let (mut harness, _) = live_window(vec![]);
    add_recording(&mut harness, name, 4.0);
    let editor = &mut harness.state_mut().editor;
    editor.set_cursor(secs(2.0));
    editor.select_all();
    editor.split();
    editor.clear_selection();
    editor.set_cursor(secs(0.5));
    let ids: Vec<ItemId> = editor.project().tracks[0]
        .items
        .iter()
        .map(|item| item.id)
        .collect();
    assert_eq!(ids.len(), 2);
    harness.run_steps(2);
    (harness, ids[0], ids[1])
}

fn lane(harness: &Window) -> Rect {
    harness.get_by_label("Лента дорожки 1").rect()
}

/// Где на экране стоит момент `seconds`.
fn x_of(harness: &Window, seconds: f64) -> f32 {
    lane(harness).left() + harness.state().editor.view.x_of(secs(seconds)) as f32
}

/// Точка на элементе под моментом `seconds`, посередине высоты дорожки.
fn on_item(harness: &Window, seconds: f64) -> Pos2 {
    pos2(x_of(harness, seconds), lane(harness).center().y)
}

fn name_of(harness: &Window, item: ItemId) -> String {
    harness
        .state()
        .editor
        .project()
        .item(item)
        .expect("элемент в проекте")
        .name
        .clone()
}

fn steps(harness: &Window) -> u64 {
    harness.state().editor.session().serial()
}

fn notice(harness: &Window) -> (NoticeKind, String) {
    let notice = harness.state().editor.notice().expect("редактор что-то сообщил");
    (notice.kind, notice.text.clone())
}

fn selection(harness: &Window) -> Vec<ItemId> {
    harness.state().editor.selection().iter().copied().collect()
}

/// Что сейчас набрано в поле имени.
fn typed(harness: &Window) -> String {
    harness.get_by_role(Role::TextInput).value().unwrap_or_default()
}

fn field_is_open(harness: &Window) -> bool {
    harness.query_by_role(Role::TextInput).is_some()
}

const ONE_ITEM: &str = "Имя даётся одному элементу: щёлкните по нему, потом F2";

#[test]
fn f2_names_the_selected_item() {
    let (mut harness, first, second) = tape("names-f2");
    let before = steps(&harness);
    assert_eq!(
        name_of(&harness, second),
        "запись",
        "куски носят имя файла записи"
    );

    // ничего не выделено: F2 подсказывает, как назвать элемент
    key(&mut harness, Modifiers::NONE, Key::F2);
    assert!(!field_is_open(&harness));
    assert_eq!(notice(&harness), (NoticeKind::Info, ONE_ITEM.into()));

    // щелчок по второму элементу и F2: поле на полосе его имени, прежнее имя в нём выделено
    let at = on_item(&harness, 3.0);
    press(&mut harness, at, Modifiers::NONE);
    key(&mut harness, Modifiers::NONE, Key::F2);
    assert_eq!(harness.state().naming_item(), Some(second));
    let field = harness.get_by_role(Role::TextInput);
    assert!(field.is_focused(), "поле сразу принимает клавиши");
    let lane = lane(&harness);
    assert!(
        (field.rect().left() - x_of(&harness, 2.0)).abs() < 0.5,
        "поле у начала элемента"
    );
    assert!(field.rect().top() >= lane.top() && field.rect().bottom() < lane.center().y);
    assert_eq!(typed(&harness), "запись");
    type_text(&mut harness, "проповедь");
    assert_eq!(
        name_of(&harness, second),
        "запись",
        "пока набирают, в проекте прежнее имя"
    );
    key(&mut harness, Modifiers::NONE, Key::Enter);
    assert!(!field_is_open(&harness));
    assert_eq!(harness.state().naming_item(), None);
    assert_eq!(name_of(&harness, second), "проповедь");
    assert_eq!(name_of(&harness, first), "запись");
    assert_eq!(notice(&harness).1, "Элемент назван «проповедь»");
    assert_eq!(
        harness.state().editor.session().undo_label(),
        Some("Переименовать элемент")
    );
    assert_eq!(steps(&harness), before + 1);
    assert_eq!(selection(&harness), vec![second], "выделение осталось");

    // выделены оба: имя даётся одному, F2 подсказывает, пункт меню серый
    harness.state_mut().editor.select_all();
    harness.run_steps(2);
    key(&mut harness, Modifiers::NONE, Key::F2);
    assert!(!field_is_open(&harness));
    assert_eq!(notice(&harness).1, ONE_ITEM);
    click(&mut harness, "Элемент");
    assert!(harness
        .get_by_label("Переименовать элемент… F2")
        .accesskit_node()
        .is_disabled());
    key(&mut harness, Modifiers::NONE, Key::Escape);

    // та же команда из меню «Элемент», когда выделен один
    harness.state_mut().editor.click_item(first, false);
    harness.run_steps(2);
    click(&mut harness, "Элемент");
    click(&mut harness, "Переименовать элемент… F2");
    assert_eq!(harness.state().naming_item(), Some(first));
    assert!(harness.get_by_role(Role::TextInput).is_focused());
    type_text(&mut harness, "вступление");
    key(&mut harness, Modifiers::NONE, Key::Enter);
    assert_eq!(name_of(&harness, first), "вступление");
    assert_eq!(steps(&harness), before + 2);
}

#[test]
fn a_double_click_on_an_item_names_it() {
    let (mut harness, first, second) = tape("names-double");
    let before = steps(&harness);
    let at = on_item(&harness, 1.0);

    double_click(&mut harness, at);
    assert_eq!(harness.state().naming_item(), Some(first));
    assert!(harness.get_by_role(Role::TextInput).is_focused());
    assert_eq!(selection(&harness), vec![first], "двойной щелчок выделил элемент");
    assert_eq!(steps(&harness), before, "сам двойной щелчок проект не меняет");

    // Escape оставляет прежнее имя, а выделение не снимает
    type_text(&mut harness, "лишнее");
    key(&mut harness, Modifiers::NONE, Key::Escape);
    assert!(!field_is_open(&harness));
    assert_eq!(name_of(&harness, first), "запись");
    assert_eq!(selection(&harness), vec![first]);
    assert_eq!(steps(&harness), before);

    // щелчок мимо поля принимает набранное
    double_click(&mut harness, at);
    type_text(&mut harness, "вступление");
    let away = on_item(&harness, 3.5);
    press(&mut harness, away, Modifiers::NONE);
    assert!(!field_is_open(&harness));
    assert_eq!(name_of(&harness, first), "вступление");
    assert_eq!(name_of(&harness, second), "запись");
    assert_eq!(steps(&harness), before + 1);

    // пустое имя убирает прежнее. Пустое поле подсказывает, что в нём набирают
    double_click(&mut harness, at);
    key(&mut harness, Modifiers::NONE, Key::Backspace);
    let field = harness.get_by_role(Role::TextInput);
    assert_eq!(typed(&harness), "");
    assert_eq!(field.accesskit_node().placeholder(), Some("имя элемента"));
    key(&mut harness, Modifiers::NONE, Key::Enter);
    assert_eq!(name_of(&harness, first), "");
    assert_eq!(notice(&harness).1, "Имя элемента убрано");

    // начало элемента ушло за левый край: поле стоит у края ленты, лента не прыгает
    harness.state_mut().editor.view.left = 1.0;
    harness.run_steps(2);
    let at = on_item(&harness, 1.5);
    double_click(&mut harness, at);
    assert_eq!(harness.state().naming_item(), Some(first));
    let field = harness.get_by_role(Role::TextInput).rect();
    assert!((field.left() - lane(&harness).left()).abs() < 0.5);
    assert_eq!(harness.state().editor.view.left, 1.0);
    key(&mut harness, Modifiers::NONE, Key::Escape);
}

#[test]
fn the_item_menu_names_the_item() {
    let (mut harness, first, second) = tape("names-menu");
    let at = on_item(&harness, 3.0);
    right_click(&mut harness, at);
    click(&mut harness, "Переименовать элемент… F2");
    assert_eq!(harness.state().naming_item(), Some(second));
    assert!(
        harness.query_by_label("Заглушить элемент").is_none(),
        "меню закрылось"
    );
    assert!(harness.get_by_role(Role::TextInput).is_focused());
    type_text(&mut harness, "объявления");
    key(&mut harness, Modifiers::NONE, Key::Enter);
    assert_eq!(name_of(&harness, second), "объявления");
    assert_eq!(name_of(&harness, first), "запись");
    assert_eq!(selection(&harness), vec![second]);
}

#[test]
fn keys_belong_to_the_item_name_while_it_is_typed() {
    let (mut harness, first, _second) = tape("names-keys");
    harness.state_mut().editor.click_item(first, false);
    harness.run_steps(2);
    let before = steps(&harness);

    key(&mut harness, Modifiers::NONE, Key::F2);
    stroke(&mut harness, Modifiers::NONE, Key::S, "s");
    stroke(&mut harness, Modifiers::NONE, Key::M, "m");
    stroke(&mut harness, Modifiers::NONE, Key::Space, " ");
    stroke(&mut harness, Modifiers::NONE, Key::Delete, "");
    stroke(&mut harness, Modifiers::NONE, Key::Home, "");
    stroke(&mut harness, Modifiers::NONE, Key::F2, "");
    stroke(&mut harness, Modifiers::SHIFT, Key::R, "R");
    // Home в поле увела каретку в начало строки, туда и встала буква
    assert_eq!(typed(&harness), "Rsm ");
    let editor = &harness.state().editor;
    assert_eq!(
        editor.project().item_count(),
        2,
        "S не разрезала и Delete не удалила"
    );
    assert!(editor.project().markers.is_empty(), "M не поставила маркер");
    assert!(!editor.playing(), "пробел не пустил звук");
    assert_eq!(editor.cursor(), secs(0.5), "Home не увела курсор");
    assert_eq!(steps(&harness), before);

    // Ctrl+Z в поле отменяет набранное, а не правку в проекте
    key(&mut harness, CTRL, Key::Z);
    assert_eq!(steps(&harness), before);
    assert_eq!(harness.state().editor.project().item_count(), 2);

    // имя принято: клавиши снова командуют редактором
    key(&mut harness, Modifiers::NONE, Key::Escape);
    assert_eq!(name_of(&harness, first), "запись");
    stroke(&mut harness, Modifiers::NONE, Key::M, "m");
    assert_eq!(harness.state().editor.project().markers.len(), 1);
    assert!(!field_is_open(&harness));
}

#[test]
fn the_name_field_goes_away_with_its_item() {
    let (mut harness, _first, second) = tape("names-gone");
    harness.state_mut().editor.click_item(second, false);
    harness.run_steps(2);
    key(&mut harness, Modifiers::NONE, Key::F2);
    type_text(&mut harness, "лишнее");
    assert!(field_is_open(&harness));

    // элемента не стало, пока его имя набирали: отменили разрез, и второго куска больше нет
    harness.state_mut().editor.undo();
    harness.run_steps(3);
    assert!(!field_is_open(&harness));
    assert_eq!(harness.state().naming_item(), None);
    assert_eq!(harness.state().editor.project().item_count(), 1);

    // клавиши вернулись к редактору
    stroke(&mut harness, Modifiers::NONE, Key::M, "m");
    assert_eq!(harness.state().editor.project().markers.len(), 1);
}

#[test]
fn the_name_field_does_not_push_the_tracks_below() {
    let (mut harness, first, _second) = tape("names-layout");
    add_recording(&mut harness, "names-layout-more", 2.0);
    assert_eq!(harness.state().editor.project().tracks.len(), 2);
    let lanes = |harness: &Window| {
        (
            harness.get_by_label("Лента дорожки 1").rect(),
            harness.get_by_label("Лента дорожки 2").rect(),
        )
    };
    let before = lanes(&harness);

    harness.state_mut().editor.click_item(first, false);
    harness.run_steps(2);
    key(&mut harness, Modifiers::NONE, Key::F2);
    assert!(field_is_open(&harness));
    // поле лежит поверх ленты: дорожки на своих местах
    assert_eq!(lanes(&harness), before);
    let field = harness.get_by_role(Role::TextInput).rect();
    assert!(before.0.contains_rect(field), "поле на ленте своей дорожки");
    key(&mut harness, Modifiers::NONE, Key::Escape);
    assert_eq!(lanes(&harness), before);
}

#[test]
fn f2_brings_an_item_out_of_view_back_into_view() {
    let (mut harness, _first, second) = tape("names-hidden");
    harness.state_mut().editor.click_item(second, false);
    // ленту увели правее конца записи: второго куска не видно
    harness.state_mut().editor.view.left = 6.0;
    harness.run_steps(2);
    assert!(x_of(&harness, 4.0) < lane(&harness).left());

    key(&mut harness, Modifiers::NONE, Key::F2);
    assert_eq!(harness.state().naming_item(), Some(second));
    // лента вернулась к началу элемента, поле стоит у него
    let field = harness.get_by_role(Role::TextInput).rect();
    assert!(lane(&harness).contains_rect(field));
    assert!(
        (field.left() - x_of(&harness, 2.0)).abs() < 0.5,
        "поле у начала элемента"
    );
    key(&mut harness, Modifiers::NONE, Key::Escape);
}
