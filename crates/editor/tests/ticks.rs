//! Галочки дорожек: ими и клавишами Ctrl+A выделяют несколько дорожек, чтобы удалить их сразу.

mod common;

use common::window::{
    button, click, double_click, down, key, live_window, move_to, press, right_click, send, settle, stroke,
    up, window, Window, CTRL,
};
use common::{editor, scratch, secs, tone, RATE};
use egui::accesskit::Toggled;
use egui::{pos2, vec2, Event, Key, Modifiers, Pos2, Rect};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_editor::commands::Command;
use mixpilot_editor::editor::Editor;
use mixpilot_editor_core::{Project, TrackId};

const NONE: Modifiers = Modifiers::NONE;
const SHIFT: Modifiers = Modifiers::SHIFT;

fn ids(editor: &Editor) -> Vec<TrackId> {
    editor.project().tracks.iter().map(|track| track.id).collect()
}

fn names(editor: &Editor) -> Vec<&str> {
    let tracks = editor.project().tracks.iter();
    tracks.map(|track| track.name.as_str()).collect()
}

fn said(editor: &Editor) -> &str {
    &editor.notice().expect("редактор что-то сообщил").text
}

/// Четыре дорожки: две с записями по секунде и две пустые. Ничего не выделено и не выбрано.
fn four_tracks(editor: &mut Editor, name: &str) -> Vec<TrackId> {
    let dir = scratch(name);
    let files = ["первая.wav", "вторая.wav"].map(|file| dir.join(file));
    for file in &files {
        tone(file, RATE, 2, 1.0);
    }
    assert_eq!(editor.import_files(&files), 2);
    editor.add_track(true);
    editor.add_track(true);
    editor.unselect_track();
    editor.clear_selection();
    assert_eq!(names(editor), ["первая", "вторая", "Дорожка 3", "Дорожка 4"]);
    ids(editor)
}

#[test]
fn ticked_tracks_are_removed_in_one_step_and_come_back_together() {
    let (mut editor, _card) = editor();
    let tracks = four_tracks(&mut editor, "ticks-remove");
    let before: Project = editor.project().clone();
    let steps = editor.session().serial();

    // отмечают в любом порядке, а счёт и удаление идут по порядку на ленте
    editor.toggle_tick(tracks[2]);
    assert_eq!(said(&editor), "Выделено дорожек: 1. Delete — удалить");
    editor.toggle_tick(tracks[0]);
    assert_eq!(
        said(&editor),
        "Выделено дорожек: 2. Delete — удалить вместе с элементами"
    );
    assert_eq!(editor.ticked_tracks(), [tracks[0], tracks[2]]);
    assert_eq!(editor.removal_label(), "Удалить 2 дорожки");
    assert_eq!(editor.session().serial(), steps, "галочка — не правка проекта");

    editor.delete(false);
    assert_eq!(names(&editor), ["вторая", "Дорожка 4"]);
    assert_eq!(said(&editor), "Удалено дорожек: 2. Вернуть — Ctrl+Z");
    assert_eq!(editor.session().serial(), steps + 1);
    assert_eq!(editor.session().undo_label(), Some("Удалить дорожки"));
    assert!(!editor.any_ticked());

    editor.undo();
    assert_eq!(*editor.project(), before);
    assert!(!editor.any_ticked(), "вернувшиеся дорожки не отмечены");
    assert!(!editor.remove_ticked_tracks(), "без галочек удалять нечего");
    assert_eq!(*editor.project(), before);
}

#[test]
fn one_ticked_track_is_removed_like_any_other() {
    let (mut editor, _card) = editor();
    let tracks = four_tracks(&mut editor, "ticks-one");
    editor.toggle_tick(tracks[1]);
    assert_eq!(editor.removal_label(), "Удалить дорожку");
    editor.delete(false);
    assert_eq!(names(&editor), ["первая", "Дорожка 3", "Дорожка 4"]);
    assert_eq!(said(&editor), "Дорожка «вторая» удалена");
    assert_eq!(editor.session().undo_label(), Some("Удалить дорожку"));
}

#[test]
fn everything_chosen_goes_with_delete_and_only_items_with_shift_delete() {
    let (mut editor, _card) = editor();
    let tracks = four_tracks(&mut editor, "ticks-all");
    editor.select_all();
    assert_eq!(editor.ticked_tracks(), tracks);
    assert_eq!(editor.selection().len(), 2);
    assert_eq!(
        said(&editor),
        "Выделено всё: дорожек 4, элементов 2. Delete — удалить всё, Shift+Delete — только элементы"
    );

    // Shift+Delete очищает дорожки, а сами они остаются отмеченными: следующий Delete их уберёт
    editor.delete(true);
    assert_eq!(editor.project().item_count(), 0);
    assert_eq!(editor.ticked_tracks(), tracks);
    editor.undo();

    editor.select_all();
    editor.delete(false);
    assert!(editor.project().tracks.is_empty());
    assert!(editor.selection().is_empty());
    assert_eq!(said(&editor), "Удалено дорожек: 4. Вернуть — Ctrl+Z");
    editor.undo();
    assert_eq!(ids(&editor), tracks);
    assert_eq!(editor.project().item_count(), 2);
}

#[test]
fn either_tracks_or_items_are_chosen() {
    let (mut editor, _card) = editor();
    let tracks = four_tracks(&mut editor, "ticks-or-items");
    let item = editor.project().tracks[0].items[0].id;

    editor.click_item(item, false);
    editor.toggle_tick(tracks[2]);
    assert!(
        editor.selection().is_empty(),
        "галочка снимает выделение элементов"
    );
    editor.click_item(item, false);
    assert!(!editor.any_ticked(), "щелчок по элементу снимает галочки");
    assert_eq!(said(&editor), "Выделение дорожек снято");
    editor.tick_through(tracks[2]);
    assert!(editor.selection().is_empty() && editor.any_ticked());

    // новые элементы выделены, а галочек больше нет: иначе Delete убрал бы дорожки
    let recording = scratch("ticks-import").join("ещё.wav");
    tone(&recording, RATE, 2, 1.0);
    editor.select_all();
    editor.import_files(&[recording]);
    assert!(!editor.any_ticked());
    assert_eq!(editor.selection().len(), 1);
    editor.select_all();
    editor.select_time(secs(0.2), secs(0.6));
    editor.split_at_time_selection();
    assert!(!editor.any_ticked());
    assert_eq!(editor.selection().len(), 3);
    editor.delete(false);
    assert_eq!(editor.project().tracks.len(), 5);
}

#[test]
fn shift_ticks_the_tracks_in_a_row() {
    let (mut editor, _card) = editor();
    for _ in 0..6 {
        editor.add_track(true);
    }
    let tracks = ids(&editor);

    // от выбранной дорожки: последняя добавленная выбрана
    editor.select_track(tracks[1]);
    editor.tick_through(tracks[3]);
    assert_eq!(editor.ticked_tracks(), tracks[1..=3]);
    assert_eq!(editor.selected_track(), Some(tracks[1]), "выбор прежний");
    // от последней галочки, в другую сторону; поставленное раньше остаётся
    editor.toggle_tick(tracks[5]);
    editor.toggle_tick(tracks[1]);
    editor.tick_through(tracks[0]);
    assert_eq!(
        editor.ticked_tracks(),
        [tracks[0], tracks[1], tracks[2], tracks[3], tracks[5]]
    );
    // выбрали другую дорожку — подряд уже от неё
    editor.clear_selection();
    editor.toggle_tick(tracks[0]);
    editor.select_track(tracks[4]);
    editor.tick_through(tracks[5]);
    assert_eq!(editor.ticked_tracks(), [tracks[0], tracks[4], tracks[5]]);
    // не от чего — отмечена она одна
    editor.clear_selection();
    editor.unselect_track();
    editor.tick_through(tracks[2]);
    assert_eq!(editor.ticked_tracks(), [tracks[2]]);
}

#[test]
fn ticks_go_away_with_their_tracks() {
    let (mut editor, _card) = editor();
    let tracks = four_tracks(&mut editor, "ticks-gone");
    let extra = editor.add_track(true).unwrap();
    editor.toggle_tick(extra);
    editor.toggle_tick(tracks[0]);
    editor.undo();
    assert_eq!(
        editor.ticked_tracks(),
        [tracks[0]],
        "дорожку отменили, галочки нет"
    );
    editor.redo();
    assert_eq!(
        editor.ticked_tracks(),
        [tracks[0]],
        "и с возвратом она не появляется"
    );
    editor.toggle_tick(TrackId(999));
    editor.tick_through(TrackId(999));
    assert_eq!(editor.ticked_tracks(), [tracks[0]]);

    editor.new_project();
    assert!(!editor.any_ticked());
    editor.select_all();
    assert!(!editor.any_ticked(), "в пустом проекте выделять нечего");
}

// ---- в окне ----

/// Окно с четырьмя дорожками.
fn tracks_window(name: &str) -> (Window, Vec<TrackId>) {
    let (mut harness, _) = window(vec![]);
    let tracks = four_tracks(&mut harness.state_mut().editor, name);
    settle(&mut harness);
    (harness, tracks)
}

fn rect(harness: &Window, label: &str) -> Rect {
    harness.get_by_label(label).rect()
}

/// Пустое место панели дорожки, ниже её кнопок и полей.
fn panel(harness: &Window, number: usize) -> Pos2 {
    rect(harness, &format!("Панель дорожки {number}")).right_bottom() - vec2(8.0, 8.0)
}

/// Щёлкнуть по галочке дорожки.
fn tick(harness: &mut Window, number: usize, modifiers: Modifiers) {
    let place = rect(harness, &format!("Выделить дорожку {number}")).center();
    press(harness, place, modifiers);
}

fn toggled(harness: &Window, label: &str) -> bool {
    let node = harness.get_by_label(label);
    node.accesskit_node().toggled() == Some(Toggled::True)
}

/// Номера дорожек, у которых на экране стоят галочки.
fn ticked(harness: &Window) -> Vec<usize> {
    let tracks = harness.state().editor.project().tracks.len();
    let on = |number: &usize| toggled(harness, &format!("Выделить дорожку {number}"));
    (1..=tracks).filter(on).collect()
}

#[test]
fn ctrl_a_and_delete_remove_all_empty_tracks_at_once() {
    let (mut harness, _) = window(vec![]);
    assert!(!harness.state().enabled(Command::SelectAll), "выделять нечего");
    for _ in 0..14 {
        key(&mut harness, CTRL, Key::T);
    }
    // элементов нет, а Ctrl+A и Delete работают: выделены сами дорожки
    key(&mut harness, CTRL, Key::A);
    assert_eq!(harness.state().editor.ticked_tracks().len(), 14);
    assert_eq!(
        said(&harness.state().editor),
        "Выделено дорожек: 14. Delete — удалить"
    );
    assert!(toggled(&harness, "Выделить дорожку 14"));
    click(&mut harness, "Дорожка");
    harness.get_by_label("Удалить 14 дорожек");
    key(&mut harness, NONE, Key::Escape);
    assert_eq!(
        harness.state().editor.ticked_tracks().len(),
        14,
        "Escape закрыл меню, галочки стоят"
    );

    key(&mut harness, NONE, Key::Delete);
    assert!(harness.state().editor.project().tracks.is_empty());
    assert!(!harness.state().enabled(Command::Delete));
    key(&mut harness, CTRL, Key::Z);
    assert_eq!(harness.state().editor.project().tracks.len(), 14);

    // Backspace и корзина на панели инструментов делают то же
    key(&mut harness, CTRL, Key::A);
    key(&mut harness, NONE, Key::Backspace);
    assert!(harness.state().editor.project().tracks.is_empty());
    key(&mut harness, CTRL, Key::Z);
    key(&mut harness, CTRL, Key::A);
    click(&mut harness, "Удалить");
    assert!(harness.state().editor.project().tracks.is_empty());
}

#[test]
fn checkboxes_tick_tracks_and_the_chosen_track_stays() {
    let (mut harness, tracks) = tracks_window("ticks-boxes");
    assert!(ticked(&harness).is_empty());
    assert!(!harness.state().enabled(Command::Delete) && !harness.state().enabled(Command::RemoveTrack));
    tick(&mut harness, 1, NONE);
    tick(&mut harness, 3, NONE);
    assert_eq!(ticked(&harness), [1, 3]);
    assert!(harness.state().enabled(Command::Delete) && harness.state().enabled(Command::RemoveTrack));
    assert_eq!(
        harness.state().editor.selected_track(),
        None,
        "галочка не выбирает"
    );

    // щелчок по панели выбирает дорожку, как всегда, и галочек не трогает
    let spot = panel(&harness, 2);
    press(&mut harness, spot, NONE);
    let editor = &harness.state().editor;
    assert_eq!(editor.selected_track(), Some(tracks[1]));
    assert_eq!(ticked(&harness), [1, 3]);
    // подсвечено то, что удалит Delete
    let highlighted = tracks.iter().map(|track| editor.highlighted(*track));
    assert_eq!(highlighted.collect::<Vec<_>>(), [true, false, true, false]);

    tick(&mut harness, 1, NONE);
    assert_eq!(ticked(&harness), [3], "второй щелчок снимает галочку");
    tick(&mut harness, 1, SHIFT);
    assert_eq!(
        ticked(&harness),
        [1, 3],
        "Shift — подряд от последней, это она сама"
    );
    tick(&mut harness, 4, SHIFT);
    assert_eq!(ticked(&harness), [1, 2, 3, 4]);
    key(&mut harness, NONE, Key::Delete);
    assert!(harness.state().editor.project().tracks.is_empty());
}

#[test]
fn clicks_with_ctrl_and_shift_tick_tracks_everywhere() {
    let (mut harness, _) = tracks_window("ticks-clicks");
    let spot = panel(&harness, 1);
    press(&mut harness, spot, CTRL);
    assert_eq!(ticked(&harness), [1]);
    let name = rect(&harness, "Имя дорожки 3").center();
    press(&mut harness, name, CTRL);
    assert_eq!(ticked(&harness), [1, 3]);
    assert_eq!(harness.state().editor.selected_track(), None);
    let spot = panel(&harness, 4);
    press(&mut harness, spot, SHIFT);
    assert_eq!(ticked(&harness), [1, 3, 4]);
    press(&mut harness, name, CTRL);
    assert_eq!(ticked(&harness), [1, 4]);

    // столбик микшера — та же дорожка. Щёлкают по его пустому краю справа от индикатора; края
    // соседних столбиков для указателя заходят друг на друга на несколько точек
    key(&mut harness, NONE, Key::Escape);
    key(&mut harness, CTRL, Key::M);
    let free = |harness: &Window, number: usize| {
        let strip = rect(harness, &format!("Столбик дорожки {number} в микшере"));
        pos2(strip.right() - 6.0, strip.top() + 100.0)
    };
    let (second, last) = (free(&harness, 2), free(&harness, 4));
    press(&mut harness, second, CTRL);
    press(&mut harness, last, SHIFT);
    let editor = &harness.state().editor;
    assert_eq!(editor.ticked_tracks(), ids(editor)[1..]);
}

#[test]
fn a_press_on_the_tape_takes_the_ticks_off_and_the_ruler_does_not() {
    let (mut harness, tracks) = tracks_window("ticks-tape");
    let ruler = rect(&harness, "Линейка времени");
    let empty = rect(&harness, "Лента дорожки 4").center();
    tick(&mut harness, 1, NONE);
    tick(&mut harness, 2, NONE);

    // линейка ставит курсор и выделяет время: галочки ей не мешают
    press(
        &mut harness,
        pos2(ruler.left() + 90.0, ruler.bottom() - 6.0),
        NONE,
    );
    assert_eq!(ticked(&harness), [1, 2]);

    press(&mut harness, empty, NONE);
    assert!(ticked(&harness).is_empty());
    assert_eq!(said(&harness.state().editor), "Выделение дорожек снято");
    key(&mut harness, NONE, Key::Delete);
    assert_eq!(ids(&harness.state().editor), tracks, "удалять больше нечего");

    // нажали на элемент — выделен он один
    tick(&mut harness, 2, NONE);
    let lane = rect(&harness, "Лента дорожки 1");
    let x = harness.state().editor.view.x_of(secs(0.5)) as f32;
    let body = pos2(lane.left() + x, lane.center().y);
    down(&mut harness, body, NONE);
    up(&mut harness, body);
    assert!(ticked(&harness).is_empty());
    assert_eq!(harness.state().editor.selection().len(), 1);
    // и галочка снимает выделение с него
    tick(&mut harness, 3, NONE);
    assert!(harness.state().editor.selection().is_empty());

    // выделили всё и потянули за элемент: едут все элементы, а дорожки больше не отмечены
    key(&mut harness, CTRL, Key::A);
    down(&mut harness, body, NONE);
    assert!(ticked(&harness).is_empty());
    assert_eq!(harness.state().editor.selection().len(), 2);
    move_to(&mut harness, body + vec2(40.0, 0.0));
    move_to(&mut harness, body + vec2(80.0, 0.0));
    up(&mut harness, body + vec2(80.0, 0.0));
    let project = harness.state().editor.project();
    let mut starts = project.tracks[..2].iter().map(|track| track.items[0].pos);
    assert!(starts.all(|start| start > secs(0.0)));
    assert_eq!(harness.state().editor.selection().len(), 2);

    // щелчок по пустому месту под дорожками снимает и галочки, и выбор
    tick(&mut harness, 3, NONE);
    let below = rect(&harness, "+ Новая дорожка").center_bottom() + vec2(0.0, 40.0);
    press(&mut harness, below, NONE);
    assert!(ticked(&harness).is_empty());
}

#[test]
fn escape_takes_the_ticks_off_and_then_the_time() {
    let (mut harness, _) = tracks_window("ticks-escape");
    harness.state_mut().editor.select_time(secs(0.2), secs(0.6));
    key(&mut harness, CTRL, Key::A);
    assert_eq!(ticked(&harness), [1, 2, 3, 4]);
    key(&mut harness, NONE, Key::Escape);
    let editor = &harness.state().editor;
    assert!(ticked(&harness).is_empty() && editor.selection().is_empty());
    assert!(editor.time_selection().is_some());
    key(&mut harness, NONE, Key::Escape);
    assert!(harness.state().editor.time_selection().is_none());
}

#[test]
fn the_panel_menu_removes_the_ticked_tracks_or_the_one_under_it() {
    let (mut harness, _) = tracks_window("ticks-menu");
    tick(&mut harness, 1, NONE);
    tick(&mut harness, 3, NONE);
    // меню дорожки без галочки говорит о ней одной
    let spot = panel(&harness, 4);
    right_click(&mut harness, spot);
    click(&mut harness, "Удалить дорожку");
    assert_eq!(names(&harness.state().editor), ["первая", "вторая", "Дорожка 3"]);
    assert_eq!(ticked(&harness), [1, 3]);
    // то же меню открывает и сама галочка
    let place = rect(&harness, "Выделить дорожку 3").center();
    right_click(&mut harness, place);
    click(&mut harness, "Удалить 2 дорожки");
    assert_eq!(names(&harness.state().editor), ["вторая"]);

    // в меню «Дорожка» и «Правка» — то, что удалится сейчас
    key(&mut harness, CTRL, Key::Z);
    tick(&mut harness, 1, NONE);
    tick(&mut harness, 2, NONE);
    let spot = panel(&harness, 3);
    press(&mut harness, spot, NONE);
    click(&mut harness, "Дорожка");
    click(&mut harness, "Удалить 2 дорожки");
    assert_eq!(names(&harness.state().editor), ["Дорожка 3"]);
}

#[test]
fn a_name_being_typed_keeps_the_keys_and_ctrl_does_not_open_it() {
    let (mut harness, _) = live_window(vec![]);
    let tracks = four_tracks(&mut harness.state_mut().editor, "ticks-name");
    settle(&mut harness);

    // в поле имени Ctrl+A выделяет буквы, а Delete их стирает
    let name = rect(&harness, "Имя дорожки 2").center();
    double_click(&mut harness, name);
    assert_eq!(harness.state().naming_track(), Some(tracks[1]));
    stroke(&mut harness, CTRL, Key::A, "");
    stroke(&mut harness, NONE, Key::Delete, "");
    assert!(ticked(&harness).is_empty());
    assert_eq!(ids(&harness.state().editor), tracks);
    key(&mut harness, NONE, Key::Escape);
    assert_eq!(harness.state().naming_track(), None);

    // два щелчка подряд с Ctrl — галочка поставлена и снята, а не поле имени
    let twice = |harness: &mut Window, modifiers: Modifiers| {
        harness.run_steps(30);
        send(harness, Event::PointerMoved(name));
        send(harness, Event::ModifiersChanged(modifiers));
        for _ in 0..2 {
            send(harness, button(name, true, modifiers));
            send(harness, button(name, false, modifiers));
        }
        send(harness, Event::ModifiersChanged(NONE));
        harness.run_steps(2);
    };
    twice(&mut harness, CTRL);
    assert_eq!(harness.state().naming_track(), None);
    assert!(ticked(&harness).is_empty());
    twice(&mut harness, SHIFT);
    assert_eq!(harness.state().naming_track(), None);
    assert_eq!(ticked(&harness), [2]);
}

#[test]
fn escape_in_a_number_being_typed_keeps_the_ticks_and_the_time() {
    let (mut harness, _) = tracks_window("ticks-escape-field");
    key(&mut harness, CTRL, Key::M);
    harness.state_mut().editor.select_time(secs(0.2), secs(0.6));
    tick(&mut harness, 1, NONE);
    for field in [
        "Громкость дорожки 1",
        "Панорама дорожки 1",
        "Громкость дорожки 2 в микшере",
        "Громкость мастера",
    ] {
        let place = rect(&harness, field).center();
        press(&mut harness, place, NONE);
        stroke(&mut harness, NONE, Key::Num5, "5");
        key(&mut harness, NONE, Key::Escape);
        assert_eq!(ticked(&harness), [1], "{field}");
    }
    // поле закрыто: дальше Escape снимает галочки, а за ними выделение времени
    key(&mut harness, NONE, Key::Escape);
    assert!(ticked(&harness).is_empty());
    assert!(harness.state().editor.time_selection().is_some());
    let place = rect(&harness, "Громкость дорожки 1").center();
    press(&mut harness, place, NONE);
    key(&mut harness, NONE, Key::Escape);
    assert!(harness.state().editor.time_selection().is_some());
    key(&mut harness, NONE, Key::Escape);
    assert!(harness.state().editor.time_selection().is_none());
}
