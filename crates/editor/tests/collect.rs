//! «Собрать записи в папку проекта»: копии записей ложатся рядом с файлом проекта, проект берёт
//! их и сохраняется. Без окна и в окне.

mod common;

use common::window::{click, settle, window, window_with_recording};
use common::{editor, scratch, tone, wait, RATE};
use egui_kittest::kittest::Queryable;
use mixpilot_editor::commands::Command;
use mixpilot_editor::editor::{Editor, NoticeKind};
use mixpilot_editor_core::Action;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn notice(editor: &Editor) -> (NoticeKind, String) {
    let notice = editor.notice().expect("редактор что-то сообщил");
    (notice.kind, notice.text.clone())
}

/// Собрать записи и дождаться конца.
fn collect(editor: &mut Editor) {
    assert!(editor.collect_media(), "{:?}", editor.notice());
    assert!(editor.busy());
    wait(editor, "конец сбора", |editor| {
        editor.collect_progress().is_none()
    });
}

fn paths(editor: &Editor) -> Vec<PathBuf> {
    editor
        .project()
        .sources
        .iter()
        .map(|source| PathBuf::from(&source.path))
        .collect()
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn recordings_are_copied_into_the_project_folder() {
    let dir = scratch("collect");
    let (materials, folder) = (dir.join("материалы"), dir.join("урок"));
    for path in [&materials, &folder, &dir.join("другая")] {
        fs::create_dir_all(path).unwrap();
    }
    let original = materials.join("запись.wav");
    tone(&original, RATE, 2, 1.0);
    let (mut editor, _card) = editor();
    editor.import_files(std::slice::from_ref(&original));

    // у проекта без файла нет папки
    assert!(!editor.collect_media());
    assert_eq!(
        notice(&editor),
        (
            NoticeKind::Warning,
            "Сначала сохраните проект: записи собираются в его папку".into()
        )
    );

    let project_file = folder.join("проект.mixproj");
    assert!(editor.save_as(&project_file));
    collect(&mut editor);
    let copy = folder.join("запись.wav");
    assert_eq!(paths(&editor), std::slice::from_ref(&copy));
    assert_eq!(
        fs::read(&copy).unwrap(),
        fs::read(&original).unwrap(),
        "копия бит в бит"
    );
    assert!(original.is_file(), "запись на прежнем месте не трогается");
    assert_eq!(
        notice(&editor),
        (
            NoticeKind::Info,
            "Записи собраны в папку проекта (скопировано: 1), проект сохранён".into()
        )
    );
    // проект сохранён с копией: путь к ней записан относительно папки проекта
    assert!(!editor.session().is_dirty());
    let text = fs::read_to_string(&project_file).unwrap();
    assert!(text.contains("\"path\": \"запись.wav\""), "{text}");
    assert_eq!(
        editor.session().undo_label(),
        Some("Собрать записи в папку проекта")
    );
    let source = editor.project().sources[0].id;
    assert_eq!(editor.missing(source), None, "звук идёт из копии");
    assert!(editor.wave_of(source).is_some(), "волна копии строится");

    // всё уже в папке проекта
    assert!(!editor.collect_media());
    assert_eq!(
        notice(&editor),
        (
            NoticeKind::Info,
            "Все записи проекта уже лежат в его папке".into()
        )
    );

    // отмена возвращает прежний путь; та же копия уже лежит в папке, второй раз её не копируют
    editor.undo();
    assert_eq!(paths(&editor), std::slice::from_ref(&original));
    collect(&mut editor);
    assert_eq!(paths(&editor), std::slice::from_ref(&copy));
    assert_eq!(
        notice(&editor).1,
        "Записи собраны в папку проекта (скопировано: 0), проект сохранён"
    );

    // другая запись с тем же именем получает номер; запись, которой не стало на прежнем месте
    // (её переложили), в проекте остаётся как была, и сообщение её называет
    let other = dir.join("другая").join("запись.wav");
    tone(&other, RATE, 1, 0.5);
    let gone = materials.join("пропала.wav");
    tone(&gone, RATE, 1, 0.5);
    editor.import_files(&[other, gone.clone()]);
    fs::rename(&gone, dir.join("переложена.wav")).unwrap();
    collect(&mut editor);
    assert_eq!(paths(&editor), [copy, folder.join("запись (2).wav"), gone]);
    assert_eq!(
        notice(&editor),
        (
            NoticeKind::Warning,
            "Записи собраны в папку проекта (скопировано: 1), проект сохранён. Не найдены: пропала.wav"
                .into()
        )
    );
    assert_eq!(
        files_in(&folder),
        [
            "запись (2).wav",
            "запись.wav",
            "проект.mixproj",
            "проект.mixproj.bak"
        ]
    );
}

#[test]
fn a_stopped_collection_keeps_the_old_places() {
    let dir = scratch("collect-stop");
    let folder = dir.join("урок");
    fs::create_dir_all(&folder).unwrap();
    let original = dir.join("запись.wav");
    tone(&original, RATE, 2, 1.0);
    let (mut editor, _card) = editor();
    editor.import_files(std::slice::from_ref(&original));
    assert!(editor.save_as(&folder.join("проект.mixproj")));
    assert!(editor.collect_media());
    // второй сбор, пока идёт первый, не начинается
    assert!(!editor.collect_media());
    assert_eq!(
        notice(&editor),
        (
            NoticeKind::Warning,
            "Записи уже копируются в папку проекта".into()
        )
    );
    // запись маленькая и успевает скопироваться, но проект её не берёт: сбор остановили
    std::thread::sleep(Duration::from_millis(300));
    editor.cancel_collect();
    assert_eq!(editor.collect_progress(), None);
    assert_eq!(paths(&editor), std::slice::from_ref(&original));
    assert_eq!(
        notice(&editor),
        (
            NoticeKind::Info,
            "Копирование остановлено: проект берёт записи с прежних мест".into()
        )
    );
    assert!(files_in(&folder).iter().all(|name| !name.ends_with(".part")));
    assert_eq!(editor.session().undo_label(), Some("Импорт записи"));

    // новый проект останавливает сбор прежнего
    assert!(editor.collect_media());
    editor.new_project();
    assert_eq!(editor.collect_progress(), None);
    assert_eq!(notice(&editor), (NoticeKind::Info, "Новый проект".into()));
}

#[test]
fn the_copies_wait_for_a_gesture_and_an_undone_recording_is_left_out() {
    let dir = scratch("collect-gesture");
    let folder = dir.join("урок");
    fs::create_dir_all(&folder).unwrap();
    let (first, second) = (dir.join("первая.wav"), dir.join("вторая.wav"));
    tone(&first, RATE, 2, 0.5);
    tone(&second, RATE, 2, 0.5);
    let (mut editor, _card) = editor();
    editor.import_files(std::slice::from_ref(&first));
    editor.import_files(std::slice::from_ref(&second));
    assert!(editor.save_as(&folder.join("проект.mixproj")));
    assert!(editor.collect_media());
    // пока тянут громкость, проект копий не берёт: жест не обрывается
    let track = editor.project().tracks[0].id;
    assert!(editor.preview(&Action::SetTrackGain { track, gain_db: -6.0 }));
    std::thread::sleep(Duration::from_millis(300));
    for _ in 0..5 {
        editor.tick();
    }
    assert!(editor.collect_progress().is_some());
    assert_eq!(paths(&editor), [first.clone(), second.clone()]);
    editor.end_preview();
    // импорт второй записи отменили, пока она копировалась: проект берёт только первую
    editor.undo();
    wait(&mut editor, "конец сбора", |editor| {
        editor.collect_progress().is_none()
    });
    assert_eq!(paths(&editor), [folder.join("первая.wav")]);
    assert_eq!(
        notice(&editor),
        (
            NoticeKind::Info,
            "Записи собраны в папку проекта (скопировано: 1), проект сохранён".into()
        )
    );
}

#[test]
fn a_project_saved_elsewhere_while_copying_keeps_its_recordings() {
    let dir = scratch("collect-elsewhere");
    let (first, second) = (dir.join("урок"), dir.join("другой"));
    fs::create_dir_all(&first).unwrap();
    fs::create_dir_all(&second).unwrap();
    let original = dir.join("запись.wav");
    tone(&original, RATE, 2, 0.5);
    let (mut editor, _card) = editor();
    editor.import_files(std::slice::from_ref(&original));
    assert!(editor.save_as(&first.join("проект.mixproj")));
    assert!(editor.collect_media());
    // проект ушёл в другую папку раньше, чем копии легли в первую: брать их ему не с руки
    assert!(editor.save_as(&second.join("проект.mixproj")));
    wait(&mut editor, "конец сбора", |editor| {
        editor.collect_progress().is_none()
    });
    assert_eq!(paths(&editor), std::slice::from_ref(&original));
    assert_eq!(
        notice(&editor),
        (
            NoticeKind::Warning,
            "Проект сохранили в другую папку, пока шло копирование. Соберите записи ещё раз".into()
        )
    );
}

#[test]
fn a_recording_missing_on_disk_cannot_be_collected() {
    let dir = scratch("collect-missing");
    let (materials, folder) = (dir.join("материалы"), dir.join("урок"));
    fs::create_dir_all(&materials).unwrap();
    fs::create_dir_all(&folder).unwrap();
    let original = materials.join("лишняя.wav");
    tone(&original, RATE, 2, 0.5);
    let project_file = folder.join("проект.mixproj");
    {
        let (mut editor, _card) = editor();
        editor.import_files(std::slice::from_ref(&original));
        assert!(editor.save_as(&project_file));
    }
    fs::remove_file(&original).unwrap();
    let nothing = (
        NoticeKind::Warning,
        "Не найдены записи: лишняя.wav. Копировать нечего".to_string(),
    );
    {
        let (mut opened, _card) = editor();
        assert!(opened.open_project(&project_file));
        assert!(!opened.collect_media());
        assert_eq!(notice(&opened), nothing);
    }

    // запись открыта, но к началу копирования её уже переложили
    tone(&original, RATE, 2, 0.5);
    let (mut opened, _card) = editor();
    assert!(opened.open_project(&project_file));
    fs::rename(&original, dir.join("лишняя.wav")).unwrap();
    collect(&mut opened);
    assert_eq!(notice(&opened), nothing);
    assert_eq!(paths(&opened), [original]);
    assert!(!opened.session().can_undo(), "проект не менялся");
}

#[test]
fn a_recording_missing_since_opening_is_named_when_the_rest_is_copied() {
    let dir = scratch("collect-missing-one");
    let folder = dir.join("урок");
    fs::create_dir_all(&folder).unwrap();
    let (kept, lost) = (dir.join("есть.wav"), dir.join("нет.wav"));
    tone(&kept, RATE, 2, 0.5);
    tone(&lost, RATE, 2, 0.5);
    let project_file = folder.join("проект.mixproj");
    {
        let (mut editor, _card) = editor();
        editor.import_files(&[kept, lost.clone()]);
        assert!(editor.save_as(&project_file));
    }
    fs::rename(&lost, dir.join("переложена.wav")).unwrap();
    let (mut opened, _card) = editor();
    assert!(opened.open_project(&project_file));
    collect(&mut opened);
    assert_eq!(
        notice(&opened),
        (
            NoticeKind::Warning,
            "Записи собраны в папку проекта (скопировано: 1), проект сохранён. Не найдены: нет.wav".into()
        )
    );
    assert_eq!(paths(&opened), [folder.join("есть.wav"), lost]);
}

#[test]
fn a_failed_copy_names_the_recording() {
    let dir = scratch("collect-failed");
    let folder = dir.join("урок");
    fs::create_dir_all(&folder).unwrap();
    let original = dir.join("запись.wav");
    tone(&original, RATE, 2, 0.5);
    let (mut editor, _card) = editor();
    editor.import_files(std::slice::from_ref(&original));
    assert!(editor.save_as(&folder.join("проект.mixproj")));
    // папку проекта убрали: копию положить некуда
    fs::remove_dir_all(&folder).unwrap();
    collect(&mut editor);
    let (kind, text) = notice(&editor);
    assert_eq!(kind, NoticeKind::Error);
    assert!(
        text.starts_with("Записи не скопировались. запись.wav: "),
        "{text}"
    );
    assert_eq!(paths(&editor), std::slice::from_ref(&original));
}

#[test]
fn the_status_bar_shows_the_copying_and_stops_it() {
    let dir = scratch("collect-bar");
    let project_file = dir.join("урок").join("проект.mixproj");
    fs::create_dir_all(project_file.parent().unwrap()).unwrap();
    let (mut harness, _) = window_with_recording("collect-bar-material", 1.0, vec![]);
    let editor = &mut harness.state_mut().editor;
    assert!(editor.save_as(&project_file));
    let recorded = paths(editor);
    // пока тянут громкость, сбор не кончается: полоса копирования видна, сколько бы кадров ни прошло
    let track = editor.project().tracks[0].id;
    assert!(editor.preview(&Action::SetTrackGain { track, gain_db: -6.0 }));
    assert!(!editor.busy());
    assert!(editor.collect_media());
    assert!(editor.busy(), "окно перерисовывается само, пока идёт копирование");
    std::thread::sleep(Duration::from_millis(300));
    harness.run_steps(3);
    harness.get_by_label_contains("Копирование: ");
    assert!(
        !harness.state().enabled(Command::CollectMedia),
        "второй сбор не начать, пока идёт первый"
    );
    click(&mut harness, "Отмена");
    let editor = &harness.state().editor;
    assert_eq!(editor.collect_progress(), None);
    assert_eq!(
        notice(editor).1,
        "Копирование остановлено: проект берёт записи с прежних мест"
    );
    assert_eq!(paths(editor), recorded);
    assert!(harness.query_by_label_contains("Копирование: ").is_none());
}

#[test]
fn the_file_menu_saves_the_project_first_and_collects_its_recordings() {
    let dir = scratch("collect-window");
    let project_file = dir.join("урок").join("проект.mixproj");
    fs::create_dir_all(project_file.parent().unwrap()).unwrap();
    let (empty, _) = window(vec![]);
    assert!(!empty.state().enabled(Command::CollectMedia), "собирать нечего");
    let (mut harness, asked) =
        window_with_recording("collect-window-material", 1.0, vec![project_file.clone()]);
    assert!(harness.state().enabled(Command::CollectMedia));
    click(&mut harness, "Файл");
    click(&mut harness, "Собрать записи в папку проекта");
    // у проекта ещё нет файла: сначала окно сохранения
    assert_eq!(*asked.borrow(), ["save Новый проект.mixproj"]);
    settle(&mut harness);
    let editor = &harness.state().editor;
    assert_eq!(editor.session().file(), Some(project_file.as_path()));
    assert_eq!(paths(editor), [dir.join("урок").join("запись.wav")]);
    assert!(!editor.session().is_dirty());
}
