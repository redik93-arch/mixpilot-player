//! Что редактор рассказывает журналу работы: что не вышло и почему, сколько заняло долгое.

mod common;

use common::{editor, fixture, happened, scratch, secs, tone, wait, RATE};
use mixpilot_editor::autosave::{copy_of, Autosave};
use mixpilot_editor::editor::{Editor, ExportEnd, Happened};
use mixpilot_editor_core::{Action, TrackId};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Проект с одной записью на две секунды, сохранённый в `folder`.
fn saved(folder: &Path, recording: &Path) -> Editor {
    tone(recording, RATE, 2, 2.0);
    let (mut editor, _card) = editor();
    assert_eq!(editor.import_files(&[recording.to_path_buf()]), 1);
    assert!(editor.save_as(&folder.join("проект.mixproj")));
    assert_eq!(editor.take_happened(), []);
    wait(&mut editor, "волна нарисована", |editor| {
        !editor.busy()
    });
    editor.take_happened();
    editor
}

#[test]
fn an_opened_project_is_told_with_its_size() {
    let dir = scratch("happened-opened");
    let recording = dir.join("запись.wav");
    let mut editor = saved(&dir, &recording);
    let track = editor.add_track(false).unwrap();
    editor.apply(Action::ImportFile {
        path: recording.to_string_lossy().into_owned(),
        sample_rate: RATE,
        channels: 2,
        frames: 2 * u64::from(RATE),
        track: Some(track),
        pos: secs(3.0),
    });
    assert!(editor.save_as(&dir.join("проект.mixproj")));
    fs::remove_file(&recording).unwrap();

    let since = Instant::now();
    assert!(editor.open_project(&dir.join("проект.mixproj")));
    let whole = since.elapsed();
    let told = editor.take_happened();
    let [Happened::Opened {
        took,
        seconds,
        tracks,
        items,
        missing,
    }] = told[..]
    else {
        panic!("{told:?}");
    };
    assert!(took > Duration::ZERO && took <= whole, "{took:?} из {whole:?}");
    assert_eq!((seconds, tracks, items), (5.0, 2, 2));
    assert!(missing > 0, "записи нет на диске");

    // копию после сбоя открывают так же, как проект
    fs::write(dir.join("сломан.mixproj"), "это не проект").unwrap();
    assert!(!editor.open_project(&dir.join("сломан.mixproj")));
    let told = editor.take_happened();
    assert!(
        matches!(&told[..], [Happened::OpenFailed(why)] if !why.contains("сломан")),
        "{told:?}"
    );
}

#[test]
fn recordings_that_do_not_open_are_told_without_their_names() {
    let dir = scratch("happened-import");
    let (bad, worse) = (dir.join("письмо.wav"), dir.join("ещё письмо.wav"));
    for path in [&bad, &worse] {
        fs::write(path, "это не звук").unwrap();
    }
    let good = dir.join("звук.wav");
    tone(&good, RATE, 2, 0.5);
    let (mut editor, _card) = editor();
    editor.import_files(&[bad, good, worse]);
    wait(&mut editor, "импорт", |editor| !editor.importing());
    assert_eq!(editor.project().item_count(), 1);
    let told = happened(&mut editor);
    assert_eq!(told.len(), 2, "{told:?}");
    for what in &told {
        let Happened::ImportFailed { extension, why } = what else {
            panic!("{what:?}");
        };
        assert_eq!(extension, "wav");
        assert!(!why.is_empty() && !why.contains("письмо"), "{why}");
    }
    // папка без записей — не поломка
    fs::create_dir(dir.join("пусто")).unwrap();
    assert_eq!(editor.import_files(&[dir.join("пусто")]), 0);
    assert_eq!(happened(&mut editor), []);
}

#[test]
fn recordings_got_ready_are_told_with_the_time_it_took() {
    let dir = scratch("happened-prepared");
    let wav = dir.join("запись.wav");
    tone(&wav, RATE, 2, 2.0);
    let (mut editor, _card) = editor();
    let since = Instant::now();
    assert_eq!(editor.import_files(&[wav]), 1);
    let ready = |editor: &mut Editor| {
        wait(editor, "записи готовы", |editor| !editor.busy());
        editor.take_happened()
    };
    let told = ready(&mut editor);
    let [Happened::Drawn(done)] = told[..] else {
        panic!("{told:?}");
    };
    assert_eq!((done.files, done.seconds), (1, 2.0));
    assert!(done.took > Duration::ZERO && done.took <= since.elapsed());

    // сжатые распакованы, потом нарисованы: о каждой работе сказано один раз
    let packed: Vec<PathBuf> = ["tone.mp3", "exact.flac"]
        .iter()
        .map(|name| {
            fs::copy(fixture(name), dir.join(name)).unwrap();
            dir.join(name)
        })
        .collect();
    assert_eq!(editor.import_files(&packed), 0);
    let told = ready(&mut editor);
    let [Happened::Unpacked(unpacked), Happened::Drawn(drawn)] = told[..] else {
        panic!("{told:?}");
    };
    assert_eq!((unpacked.files, drawn.files), (2, 2));
    assert!((unpacked.seconds - 2.0).abs() < 0.1 && unpacked.seconds == drawn.seconds);
    assert_eq!(editor.project().item_count(), 3);

    // те же записи ещё раз: копии уже есть, и волны нарисованы
    assert_eq!(editor.import_files(&packed), 2);
    editor.tick();
    assert_eq!(editor.take_happened(), []);
}

#[test]
fn what_was_not_done_is_told_with_its_reason() {
    let dir = scratch("happened-failed");
    let folder = dir.join("проект");
    fs::create_dir(&folder).unwrap();
    let mut editor = saved(&folder, &dir.join("запись.wav"));
    // действие над тем, чего нет, и действие, которое ничего не меняет
    assert!(editor.apply(Action::RemoveTrack { track: TrackId(77) }).is_none());
    assert_eq!(
        editor.take_happened(),
        [Happened::ActionFailed {
            code: "remove-track",
            why: "дорожки с номером 77 нет".into()
        }]
    );
    let (track, name) = (&editor.project().tracks[0].id, &editor.project().tracks[0].name);
    let same = Action::RenameTrack {
        track: *track,
        name: name.clone(),
    };
    assert!(editor.apply(same).is_none());
    assert_eq!(editor.take_happened(), []);

    // копию на случай сбоя положить некуда: на её месте папка
    fs::create_dir(copy_of(&folder.join("проект.mixproj"))).unwrap();
    editor.set_autosave(Autosave::new(None, Duration::ZERO));
    editor.add_marker();
    let now = Instant::now();
    editor.autosave_tick(now);
    editor.autosave_tick(now + Duration::from_secs(1));
    let told = editor.take_happened();
    assert!(matches!(&told[..], [Happened::AutosaveFailed(_)]), "{told:?}");

    // папку проекта убрали: записи собирать некуда
    fs::remove_dir_all(&folder).unwrap();
    assert!(editor.collect_media());
    wait(&mut editor, "сбор кончился", |editor| {
        editor.collect_progress().is_none()
    });
    let told = editor.take_happened();
    let failed = told.iter().find_map(|what| match what {
        Happened::CollectFailed(why) => Some(why),
        _ => None,
    });
    assert!(!failed.expect("о сборе сказано").contains("запись"), "{told:?}");
}

#[test]
fn a_finished_file_is_told_with_the_time_it_took() {
    let dir = scratch("happened-export");
    let mut editor = saved(&dir, &dir.join("запись.wav"));
    let since = Instant::now();
    assert!(editor.export_wav(&dir.join("готово.wav")));
    wait(&mut editor, "экспорт кончился", |editor| {
        editor.export_progress().is_none()
    });
    let whole = since.elapsed();
    assert!(matches!(
        editor.export_ended().map(|ended| &ended.end),
        Some(ExportEnd::Written(Ok(_)))
    ));
    let told = editor.take_happened();
    let [Happened::Exported {
        seconds: 2.0,
        rate: RATE,
        took,
    }] = told[..]
    else {
        panic!("{told:?}");
    };
    assert!(took > Duration::ZERO && took <= whole, "{took:?} из {whole:?}");
}
