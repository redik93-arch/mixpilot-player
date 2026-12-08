//! Дорожки: новая пустая дорожка, выбор щелчком по панели и запись на выбранную дорожку, имя
//! дорожки, панорама и двойной щелчок, который возвращает громкость и панораму на место.

mod common;

use common::window::{
    add_recording, click, double_click, drag, key, live_window, press, right_click, settle, type_text,
    window, Window, CTRL,
};
use common::{editor, scratch, secs, tone, RATE};
use egui::accesskit::Toggled;
use egui::{vec2, Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_editor::commands::Command;
use mixpilot_editor::editor::{Editor, NoticeKind};
use mixpilot_editor_core::{Action, Time, TrackId};
use std::path::PathBuf;

fn notice(editor: &Editor) -> (NoticeKind, String) {
    let notice = editor.notice().expect("редактор что-то сообщил");
    (notice.kind, notice.text.clone())
}

fn names(editor: &Editor) -> Vec<String> {
    editor
        .project()
        .tracks
        .iter()
        .map(|track| track.name.clone())
        .collect()
}

/// Две записи по секунде в папке теста.
fn recordings(name: &str) -> (PathBuf, PathBuf) {
    let dir = scratch(name);
    let (first, second) = (dir.join("первая.wav"), dir.join("вторая.wav"));
    tone(&first, RATE, 2, 1.0);
    tone(&second, RATE, 2, 1.0);
    (first, second)
}

/// Пустое место панели дорожки с этим номером, ниже её кнопок и полей.
fn panel_spot(harness: &Window, number: usize) -> egui::Pos2 {
    harness
        .get_by_label(&format!("Панель дорожки {number}"))
        .rect()
        .right_bottom()
        - vec2(8.0, 8.0)
}

/// Что написано в поле панорамы первой дорожки.
fn shown_pan(harness: &Window) -> Option<String> {
    harness
        .get_by_label("Панорама дорожки 1")
        .accesskit_node()
        .value()
}

/// Подсвечена ли панель дорожки с этим номером.
fn chosen(harness: &Window, number: usize) -> bool {
    harness
        .get_by_label(&format!("Панель дорожки {number}"))
        .accesskit_node()
        .toggled()
        == Some(Toggled::True)
}

#[test]
fn a_new_track_is_empty_chosen_and_takes_the_next_recording_at_the_cursor() {
    let (first, second) = recordings("tracks-import");
    let (mut editor, _card) = editor();
    let track = editor.add_track(false).expect("дорожка добавилась");
    assert_eq!(names(&editor), ["Дорожка 1"]);
    assert!(editor.project().tracks[0].items.is_empty());
    assert_eq!(editor.selected_track(), Some(track));
    assert_eq!(
        notice(&editor),
        (NoticeKind::Info, "Добавлена дорожка «Дорожка 1»".into())
    );
    assert_eq!(editor.session().undo_label(), Some("Новая дорожка"));

    // первая запись ложится на выбранную дорожку к курсору, вторая — на свою новую дорожку
    editor.set_cursor(secs(0.5));
    assert_eq!(editor.import_files(&[first.clone(), second]), 2);
    let project = editor.project();
    assert_eq!(project.tracks.len(), 2);
    assert_eq!(project.tracks[0].id, track);
    assert_eq!(
        project.tracks[0].name, "Дорожка 1",
        "имя выбранной дорожки остаётся"
    );
    assert_eq!(project.tracks[0].items.len(), 1);
    assert_eq!(project.tracks[0].items[0].pos, secs(0.5));
    assert_eq!(project.tracks[1].items[0].pos, secs(0.5));
    assert_eq!(editor.selected_track(), Some(track), "выбор остаётся");

    // одна запись на выбранной дорожке: сообщение называет дорожку
    editor.set_cursor(secs(2.0));
    assert_eq!(editor.import_files(std::slice::from_ref(&first)), 1);
    assert_eq!(editor.project().tracks[0].items.len(), 2);
    let (_, text) = notice(&editor);
    assert!(
        text.starts_with("Импортировано на дорожку «Дорожка 1»: первая.wav"),
        "{text}"
    );

    // выбор сняли: запись снова ложится на новую дорожку
    editor.unselect_track();
    assert_eq!(editor.selected_track(), None);
    editor.import_files(std::slice::from_ref(&first));
    assert_eq!(editor.project().tracks.len(), 3);
    let (_, text) = notice(&editor);
    assert!(text.starts_with("Импортировано: первая.wav"), "{text}");
}

#[test]
fn a_new_track_goes_under_the_chosen_one() {
    let (first, second) = recordings("tracks-order");
    let (mut editor, _card) = editor();
    editor.import_files(&[first, second]);
    assert_eq!(editor.selected_track(), None, "импорт дорожку не выбирает");
    let top = editor.project().tracks[0].id;
    editor.select_track(top);
    let new = editor.add_track(false).unwrap();
    assert_eq!(names(&editor), ["первая", "Дорожка 3", "вторая"]);
    assert_eq!(editor.selected_track(), Some(new));
    // кнопка под дорожками ставит новую дорожку последней, что бы ни было выбрано
    editor.add_track(true);
    assert_eq!(names(&editor), ["первая", "Дорожка 3", "вторая", "Дорожка 4"]);
    // дорожки, которой нет, не выбрать
    editor.select_track(TrackId(999));
    assert_eq!(editor.selected_track(), Some(editor.project().tracks[3].id));
}

#[test]
fn an_undone_track_does_not_stay_chosen() {
    let (first, _) = recordings("tracks-undo");
    let (mut editor, _card) = editor();
    editor.import_files(std::slice::from_ref(&first));
    editor.add_track(false);
    editor.undo();
    assert_eq!(editor.project().tracks.len(), 1);
    assert_eq!(editor.selected_track(), None);
    // запись проекту уже знакома: дорожка нового импорта получает номер отменённой дорожки, но
    // выбранной не становится, и следующая запись ложится на свою дорожку
    editor.import_files(std::slice::from_ref(&first));
    editor.import_files(std::slice::from_ref(&first));
    assert_eq!(editor.project().tracks.len(), 3, "каждая запись на своей дорожке");
    assert_eq!(editor.selected_track(), None);
}

#[test]
fn another_project_forgets_the_chosen_track() {
    let dir = scratch("tracks-other-project");
    let wav = dir.join("запись.wav");
    tone(&wav, RATE, 2, 1.0);
    let file = dir.join("проект.mixproj");
    let (mut editor, _card) = editor();
    editor.import_files(std::slice::from_ref(&wav));
    assert!(editor.save_as(&file));
    editor.select_track(editor.project().tracks[0].id);
    // тот же файл, открытый заново, — другой проект: дорожки в нём с теми же номерами, но ни
    // одна не выбрана
    assert!(editor.open_project(&file));
    assert_eq!(editor.selected_track(), None);
    editor.import_files(std::slice::from_ref(&wav));
    assert_eq!(editor.project().tracks.len(), 2);
    editor.select_track(editor.project().tracks[0].id);
    editor.new_project();
    assert_eq!(editor.selected_track(), None);
}

#[test]
fn a_track_is_renamed_and_an_empty_name_keeps_the_old_one() {
    let (mut editor, _card) = editor();
    let track = editor.add_track(false).unwrap();
    assert!(editor.rename_track(track, "  Голос  "));
    assert_eq!(names(&editor), ["Голос"]);
    assert_eq!(
        notice(&editor),
        (NoticeKind::Info, "Дорожка названа «Голос»".into())
    );
    assert_eq!(editor.session().undo_label(), Some("Переименовать дорожку"));
    let steps = editor.session().serial();
    // то же имя и пустое имя ничего не меняют и шага отмены не оставляют
    assert!(!editor.rename_track(track, "Голос"));
    assert_eq!(
        notice(&editor).1,
        "Дорожка названа «Голос»",
        "то же имя ничего не говорит"
    );
    assert!(!editor.rename_track(track, "   "));
    assert_eq!(names(&editor), ["Голос"]);
    assert_eq!(
        notice(&editor),
        (
            NoticeKind::Info,
            "Без имени дорожка не остаётся: её имя по-прежнему «Голос»".into()
        )
    );
    assert_eq!(editor.session().serial(), steps);
    assert!(!editor.rename_track(TrackId(999), "Музыка"));
    editor.undo();
    assert_eq!(names(&editor), ["Дорожка 1"]);
}

#[test]
fn a_removed_track_takes_its_items_and_comes_back_with_undo() {
    let (first, second) = recordings("tracks-remove");
    let (mut editor, _card) = editor();
    editor.import_files(&[first, second]);
    let track = editor.project().tracks[0].id;
    editor.select_all();
    editor.select_track(track);
    assert!(editor.remove_track(track));
    assert_eq!(names(&editor), ["вторая"]);
    assert_eq!(
        editor.selection().len(),
        1,
        "элемент удалённой дорожки больше не выделен"
    );
    assert_eq!(editor.selected_track(), None);
    assert_eq!(
        notice(&editor),
        (NoticeKind::Info, "Дорожка «первая» удалена".into())
    );
    assert_eq!(editor.session().undo_label(), Some("Удалить дорожку"));
    editor.undo();
    assert_eq!(names(&editor), ["первая", "вторая"]);
    assert!(!editor.remove_track(TrackId(999)));
}

// ---- в окне ----

#[test]
fn ctrl_t_the_track_menu_and_the_plus_button_add_tracks() {
    let (mut harness, _) = window(vec![]);
    assert!(
        !harness.state().enabled(Command::RenameTrack) && !harness.state().enabled(Command::RemoveTrack),
        "дорожки нет: переименовывать и удалять нечего"
    );
    key(&mut harness, CTRL, Key::T);
    assert_eq!(names(&harness.state().editor), ["Дорожка 1"]);
    assert!(chosen(&harness, 1), "новая дорожка выбрана и подсвечена");
    click(&mut harness, "Дорожка");
    click(&mut harness, "Новая дорожка Ctrl+T");
    assert_eq!(names(&harness.state().editor), ["Дорожка 1", "Дорожка 2"]);
    assert!(chosen(&harness, 2) && !chosen(&harness, 1));
    // кнопка под дорожками ставит новую дорожку последней, даже когда выбрана не последняя
    let spot = panel_spot(&harness, 1);
    press(&mut harness, spot, Modifiers::NONE);
    click(&mut harness, "+ Новая дорожка");
    assert_eq!(
        names(&harness.state().editor),
        ["Дорожка 1", "Дорожка 2", "Дорожка 3"]
    );
    assert!(chosen(&harness, 3));
    assert!(harness.state().enabled(Command::RenameTrack) && harness.state().enabled(Command::RemoveTrack));

    // «Дорожка → Переименовать дорожку…» открывает поле имени выбранной дорожки
    click(&mut harness, "Дорожка");
    click(&mut harness, "Переименовать дорожку…");
    let third = harness.state().editor.project().tracks[2].id;
    assert_eq!(harness.state().naming_track(), Some(third));
    key(&mut harness, Modifiers::NONE, Key::Escape);
    assert_eq!(harness.state().naming_track(), None);

    // «Дорожка → Удалить дорожку» удаляет выбранную
    click(&mut harness, "Дорожка");
    click(&mut harness, "Удалить дорожку");
    assert_eq!(names(&harness.state().editor), ["Дорожка 1", "Дорожка 2"]);
    assert!(
        !harness.state().enabled(Command::RemoveTrack),
        "выбранной дорожки больше нет"
    );

    // дорожки заняли всё окно, а кнопка новой дорожки по-прежнему под ними
    for _ in 0..5 {
        key(&mut harness, CTRL, Key::T);
    }
    assert_eq!(harness.state().editor.project().tracks.len(), 7);
    let plus = harness.get_by_label("+ Новая дорожка").rect();
    let last = harness.get_by_label("Панель дорожки 7").rect();
    assert!(plus.top() >= last.bottom(), "{plus:?} {last:?}");
}

#[test]
fn a_double_click_below_the_tracks_adds_one() {
    let (mut harness, _) = live_window(vec![]);
    let plus = harness.get_by_label("+ Новая дорожка").rect();
    double_click(&mut harness, plus.center_bottom() + vec2(0.0, 40.0));
    assert_eq!(names(&harness.state().editor), ["Дорожка 1"]);
    assert!(chosen(&harness, 1));
}

#[test]
fn a_click_on_a_track_panel_chooses_it_and_the_import_lands_there() {
    let dir = scratch("tracks-window-import");
    let wav = dir.join("голос.wav");
    tone(&wav, RATE, 2, 1.0);
    let (mut harness, asked) = window(vec![wav]);
    key(&mut harness, CTRL, Key::T);
    key(&mut harness, CTRL, Key::T);
    assert!(chosen(&harness, 2) && !chosen(&harness, 1));
    let spot = panel_spot(&harness, 1);
    press(&mut harness, spot, Modifiers::NONE);
    assert!(chosen(&harness, 1) && !chosen(&harness, 2));
    // курсор в начало, потом «Импорт записи…»: запись ложится на выбранную дорожку к курсору
    harness.state_mut().editor.set_cursor(secs(3.0));
    key(&mut harness, Modifiers::NONE, Key::Home);
    key(&mut harness, CTRL, Key::I);
    assert_eq!(*asked.borrow(), ["import"]);
    settle(&mut harness);
    let editor = &harness.state().editor;
    assert_eq!(editor.project().tracks.len(), 2);
    assert_eq!(editor.project().tracks[0].items.len(), 1);
    assert_eq!(editor.project().tracks[0].items[0].pos, Time::ZERO);
    assert!(editor.project().tracks[1].items.is_empty());

    // щелчок по имени тоже выбирает дорожку, а щелчок по пустому месту под дорожками снимает выбор
    click(&mut harness, "Имя дорожки 2");
    assert!(chosen(&harness, 2));
    let plus = harness.get_by_label("+ Новая дорожка").rect();
    press(
        &mut harness,
        plus.center_bottom() + vec2(0.0, 40.0),
        Modifiers::NONE,
    );
    assert!(!chosen(&harness, 1) && !chosen(&harness, 2));
    assert_eq!(harness.state().editor.selected_track(), None);
}

#[test]
fn the_panel_menu_renames_adds_and_removes_a_track() {
    let (mut harness, _) = window(vec![]);
    for _ in 0..3 {
        key(&mut harness, CTRL, Key::T);
    }
    assert!(chosen(&harness, 3));
    // правая кнопка по пустому месту панели первой дорожки, ниже её полей
    let spot = panel_spot(&harness, 1);
    right_click(&mut harness, spot);
    click(&mut harness, "Новая дорожка");
    assert_eq!(
        names(&harness.state().editor),
        ["Дорожка 1", "Дорожка 4", "Дорожка 2", "Дорожка 3"]
    );
    assert!(
        chosen(&harness, 2),
        "новая дорожка встала под той, по которой щёлкнули"
    );
    right_click(&mut harness, spot);
    click(&mut harness, "Удалить дорожку");
    assert_eq!(
        names(&harness.state().editor),
        ["Дорожка 4", "Дорожка 2", "Дорожка 3"]
    );
    right_click(&mut harness, spot);
    click(&mut harness, "Переименовать дорожку…");
    assert_eq!(
        harness.state().naming_track(),
        Some(harness.state().editor.project().tracks[0].id)
    );
    type_text(&mut harness, "Музыка");
    key(&mut harness, Modifiers::NONE, Key::Enter);
    assert_eq!(
        names(&harness.state().editor),
        ["Музыка", "Дорожка 2", "Дорожка 3"]
    );
}

#[test]
fn a_double_click_on_the_name_opens_the_field_enter_accepts_and_escape_keeps() {
    let (mut harness, _) = live_window(vec![]);
    key(&mut harness, CTRL, Key::T);
    let name = harness.get_by_label("Имя дорожки 1").rect().center();
    double_click(&mut harness, name);
    let track = harness.state().editor.project().tracks[0].id;
    assert_eq!(harness.state().naming_track(), Some(track));
    // прежнее имя выделено целиком: новое набирается поверх него
    type_text(&mut harness, "Голос");
    key(&mut harness, Modifiers::NONE, Key::Enter);
    assert_eq!(harness.state().naming_track(), None);
    assert_eq!(names(&harness.state().editor), ["Голос"]);
    assert_eq!(
        harness.state().editor.session().undo_label(),
        Some("Переименовать дорожку")
    );

    let name = harness.get_by_label("Имя дорожки 1").rect().center();
    double_click(&mut harness, name);
    type_text(&mut harness, "Музыка");
    key(&mut harness, Modifiers::NONE, Key::Escape);
    assert_eq!(harness.state().naming_track(), None);
    assert_eq!(
        names(&harness.state().editor),
        ["Голос"],
        "Escape оставляет прежнее имя"
    );

    // поле открыто, а дорожки не стало (её появление отменили): набирать имя больше нечему
    let name = harness.get_by_label("Имя дорожки 1").rect().center();
    double_click(&mut harness, name);
    assert_eq!(harness.state().naming_track(), Some(track));
    harness.state_mut().editor.undo();
    harness.state_mut().editor.undo();
    harness.run_steps(2);
    assert!(harness.state().editor.project().tracks.is_empty());
    assert_eq!(harness.state().naming_track(), None);
}

#[test]
fn the_pan_is_dragged_or_typed_and_heard_at_once() {
    let (mut harness, _) = window(vec![]);
    add_recording(&mut harness, "tracks-pan", 1.0);
    let field = harness.get_by_label("Панорама дорожки 1").rect().center();
    // тянут вправо: слышно сразу, записывается, когда отпустили
    drag(&mut harness, field, field + vec2(40.0, 0.0), Modifiers::NONE);
    let editor = &harness.state().editor;
    let pan = editor.project().tracks[0].pan;
    assert!((pan - 0.2).abs() < 1e-6, "{pan}");
    assert_eq!(editor.session().undo_label(), Some("Панорама дорожки"));
    assert_eq!(shown_pan(&harness).as_deref(), Some("20% П"));

    // набирают: «30 л» — треть влево
    press(&mut harness, field, Modifiers::NONE);
    type_text(&mut harness, "30 л");
    assert!(
        (harness.state().editor.shown().tracks[0].pan + 0.3).abs() < 1e-6,
        "набранное уже слышно"
    );
    assert!(
        (harness.state().editor.project().tracks[0].pan - 0.2).abs() < 1e-6,
        "но ещё не записано"
    );
    key(&mut harness, Modifiers::NONE, Key::Enter);
    assert!((harness.state().editor.project().tracks[0].pan + 0.3).abs() < 1e-6);
    assert_eq!(shown_pan(&harness).as_deref(), Some("30% Л"));

    // Escape бросает набранное
    press(&mut harness, field, Modifiers::NONE);
    type_text(&mut harness, "центр");
    key(&mut harness, Modifiers::NONE, Key::Escape);
    harness.run_steps(2);
    let editor = &harness.state().editor;
    assert!((editor.project().tracks[0].pan + 0.3).abs() < 1e-6);
    assert!((editor.shown().tracks[0].pan + 0.3).abs() < 1e-6);
}

#[test]
fn a_double_click_puts_the_volume_to_0_db_and_the_pan_to_the_centre() {
    let (mut harness, _) = live_window(vec![]);
    add_recording(&mut harness, "tracks-reset", 1.0);
    let editor = &mut harness.state_mut().editor;
    let track = editor.project().tracks[0].id;
    editor.apply(Action::SetTrackGain { track, gain_db: -6.0 });
    editor.apply(Action::SetTrackPan { track, pan: -0.4 });
    editor.set_master_gain(-3.0);
    harness.run_steps(2);

    let gain = harness.get_by_label("Громкость дорожки 1").rect().center();
    double_click(&mut harness, gain);
    let editor = &harness.state().editor;
    assert_eq!(editor.project().tracks[0].gain_db, 0.0);
    assert_eq!(editor.session().undo_label(), Some("Громкость дорожки"));

    let pan = harness.get_by_label("Панорама дорожки 1").rect().center();
    double_click(&mut harness, pan);
    let editor = &harness.state().editor;
    assert_eq!(editor.project().tracks[0].pan, 0.0);
    assert_eq!(editor.session().undo_label(), Some("Панорама дорожки"));

    let master = harness.get_by_label("Громкость мастера").rect().center();
    double_click(&mut harness, master);
    let editor = &harness.state().editor;
    assert_eq!(editor.project().master.gain_db, 0.0);
    assert_eq!(editor.session().undo_label(), Some("Громкость мастера"));
    // и поле после этого не ждёт набора: клавиши снова команды
    assert_eq!(editor.project().tracks[0].gain_db, 0.0);
    let steps = editor.session().serial();
    let before = notice(editor);
    double_click(&mut harness, gain);
    assert_eq!(
        harness.state().editor.session().serial(),
        steps,
        "на 0 дБ двойной щелчок шага не добавляет"
    );
    assert_eq!(notice(&harness.state().editor), before, "и ничего не говорит");
}

#[test]
fn a_number_typed_on_a_removed_track_is_not_written_when_the_track_comes_back() {
    let (mut harness, _) = window(vec![]);
    let (first, second) = recordings("tracks-removed-number");
    assert_eq!(harness.state_mut().editor.import_files(&[first, second]), 2);
    settle(&mut harness);
    let id = harness.state().editor.project().tracks[1].id;
    for (label, text) in [("Громкость дорожки 2", "-7"), ("Панорама дорожки 2", "30 п")]
    {
        let at = harness.get_by_label(label).rect().center();
        press(&mut harness, at, Modifiers::NONE);
        type_text(&mut harness, text);
        assert!(harness.state().editor.previewing(), "{label}");
        // дорожку удалили, пока в её поле набирали число, и вернули отменой
        assert!(harness.state_mut().editor.remove_track(id));
        harness.run_steps(2);
        harness.state_mut().editor.undo();
        harness.run_steps(3);
        // щелчок мимо поля: если бы поле ещё ждало набора, он бы его закончил
        let spot = panel_spot(&harness, 1);
        press(&mut harness, spot, Modifiers::NONE);
        harness.run_steps(2);
        let editor = &harness.state().editor;
        let track = &editor.project().tracks[1];
        assert_eq!((track.gain_db, track.pan), (0.0, 0.0), "{label}");
        assert_eq!(editor.session().redo_label(), Some("Удалить дорожку"), "{label}");
        assert!(!editor.previewing(), "{label}");
    }
}
