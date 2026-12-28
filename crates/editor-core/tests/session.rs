//! История отмены, отметка «сохранено» и журнал действий.

use mixpilot_editor_core::session::UNDO_DEPTH;
use mixpilot_editor_core::{Action, ActionError, ItemId, JournalEvent, Project, Session, Time, TrackId};
use std::path::PathBuf;

fn secs(s: f64) -> Time {
    Time::from_secs_f64(s)
}

fn import() -> Action {
    Action::ImportFile {
        path: "/записи/проповедь.wav".into(),
        sample_rate: 48_000,
        channels: 2,
        frames: 48_000 * 60,
        track: None,
        pos: Time::ZERO,
    }
}

fn session_with_recording() -> (Session, ItemId) {
    let mut session = Session::new(Project::new(48_000));
    let item = session.apply(import()).unwrap().items[0];
    (session, item)
}

#[test]
fn undo_and_redo_restore_the_project_exactly() {
    let (mut session, item) = session_with_recording();
    let imported = session.project().clone();
    session
        .apply(Action::Split {
            items: vec![item],
            at: secs(20.0),
        })
        .unwrap();
    let split = session.project().clone();
    session.apply(Action::TrimStart { item, to: secs(4.0) }).unwrap();
    let trimmed = session.project().clone();

    assert_eq!(session.undo_label(), Some("Подрезать начало"));
    assert!(session.undo());
    assert_eq!(*session.project(), split);
    assert_eq!(session.undo_label(), Some("Разрезать"));
    assert_eq!(session.redo_label(), Some("Подрезать начало"));
    assert!(session.undo());
    assert_eq!(*session.project(), imported);
    assert!(session.undo());
    assert!(session.project().is_empty());
    assert!(!session.undo(), "отменять больше нечего");
    assert!(!session.can_undo());

    assert!(session.redo());
    assert!(session.redo());
    assert!(session.redo());
    assert_eq!(*session.project(), trimmed);
    assert!(!session.redo());
}

#[test]
fn a_new_action_drops_the_redo_branch() {
    let (mut session, item) = session_with_recording();
    session
        .apply(Action::Split {
            items: vec![item],
            at: secs(20.0),
        })
        .unwrap();
    session.undo();
    assert!(session.can_redo());
    session.apply(Action::TrimEnd { item, to: secs(30.0) }).unwrap();
    assert!(!session.can_redo());
    assert_eq!(session.project().item_count(), 1);
}

#[test]
fn every_state_has_its_own_serial_and_undo_brings_the_old_one_back() {
    let (mut session, item) = session_with_recording();
    let after_import = session.serial();
    session.apply(Action::TrimEnd { item, to: secs(30.0) }).unwrap();
    let after_trim = session.serial();
    assert_ne!(after_import, after_trim);
    session.undo();
    assert_eq!(session.serial(), after_import);
    session.redo();
    assert_eq!(session.serial(), after_trim);
    session.undo();
    session.apply(Action::TrimEnd { item, to: secs(30.0) }).unwrap();
    assert_ne!(
        session.serial(),
        after_trim,
        "повторённая правка всё равно новое состояние"
    );
}

#[test]
fn a_state_is_remembered_until_it_is_undone() {
    let (mut session, item) = session_with_recording();
    session.apply(Action::TrimEnd { item, to: secs(30.0) }).unwrap();
    let trimmed = session.serial();
    session.apply(Action::TrimEnd { item, to: secs(20.0) }).unwrap();
    assert!(session.came_through(trimmed), "правки поверх его не отменяют");
    session.undo();
    session.undo();
    assert!(!session.came_through(trimmed));
    session.redo();
    assert!(session.came_through(trimmed));
    // история длиннее, чем помнит «Отменить»: сделанное давно всё равно сделано
    for i in 0..UNDO_DEPTH + 5 {
        let pos = secs(i as f64);
        session
            .apply(Action::AddMarker {
                pos,
                name: String::new(),
            })
            .unwrap();
    }
    assert!(session.came_through(trimmed));
}

#[test]
fn dirty_flag_follows_the_saved_state() {
    let mut session = Session::new(Project::new(48_000));
    assert!(!session.is_dirty(), "пустой новый проект сохранять незачем");
    let item = session.apply(import()).unwrap().items[0];
    assert!(session.is_dirty());
    session.mark_saved(PathBuf::from("/проекты/урок.mixproj"));
    assert!(!session.is_dirty());
    assert_eq!(
        session.file(),
        Some(PathBuf::from("/проекты/урок.mixproj").as_path())
    );

    session.apply(Action::TrimEnd { item, to: secs(30.0) }).unwrap();
    assert!(session.is_dirty());
    session.undo();
    assert!(!session.is_dirty(), "отмена вернула сохранённое состояние");
    session.undo();
    assert!(
        session.is_dirty(),
        "состояние до сохранённого тоже отличается от файла"
    );
    session.redo();
    assert!(!session.is_dirty());
}

#[test]
fn a_restored_project_is_unsaved_from_the_start() {
    let (project, _) = Project::new(48_000).applied(&import()).unwrap();
    let mut session = Session::restored(project.clone(), Some(PathBuf::from("/проекты/урок.mixproj")));
    assert!(session.is_dirty(), "правок из копии нет в файле проекта");
    assert_eq!(*session.project(), project);
    assert_eq!(
        session.file(),
        Some(PathBuf::from("/проекты/урок.mixproj").as_path())
    );
    assert!(!session.can_undo(), "копия — начало истории");
    assert!(
        matches!(session.journal().last().map(|entry| &entry.event), Some(JournalEvent::Note { code }) if code == "restore")
    );
    // и никакая отмена не делает его сохранённым: сохранённым его делает только файл
    let item = project.tracks[0].items[0].id;
    session.apply(Action::TrimEnd { item, to: secs(30.0) }).unwrap();
    session.undo();
    assert!(session.is_dirty());
    session.mark_saved(PathBuf::from("/проекты/урок.mixproj"));
    assert!(!session.is_dirty());

    let unsaved = Session::restored(project, None);
    assert!(unsaved.is_dirty());
    assert_eq!(unsaved.file(), None);
}

#[test]
fn a_failed_action_changes_nothing_but_is_written_down() {
    let (mut session, item) = session_with_recording();
    let before = session.project().clone();
    let serial = session.serial();
    let result = session.apply(Action::Split {
        items: vec![item],
        at: secs(300.0),
    });
    assert!(matches!(result, Err(ActionError::Nothing(_))));
    assert_eq!(*session.project(), before);
    assert_eq!(session.serial(), serial);
    assert_eq!(
        session.undo_label(),
        Some("Импорт записи"),
        "в истории отмены пустого шага нет"
    );
    let last = session.journal().last().unwrap();
    match &last.event {
        JournalEvent::Do { code, action, error } => {
            assert_eq!(code, "split");
            assert_eq!(action.code(), "split");
            assert!(error.as_deref().unwrap().contains("нет элемента"));
        }
        other => panic!("в журнале {other:?}"),
    }
}

#[test]
fn journal_lists_everything_in_order_and_survives_json() {
    let (mut session, item) = session_with_recording();
    session.now_ms = 1500;
    session
        .apply(Action::Delete {
            items: vec![item],
            ripple: true,
        })
        .unwrap();
    session.now_ms = 2000;
    session.undo();
    session.redo();
    session.note("play");

    let codes: Vec<String> = session
        .journal()
        .iter()
        .map(|entry| match &entry.event {
            JournalEvent::Do { code, .. } => format!("do {code}"),
            JournalEvent::Undo { code } => format!("undo {code}"),
            JournalEvent::Redo { code } => format!("redo {code}"),
            JournalEvent::Note { code } => format!("note {code}"),
        })
        .collect();
    assert_eq!(
        codes,
        [
            "do import",
            "do delete-ripple",
            "undo delete-ripple",
            "redo delete-ripple",
            "note play"
        ]
    );
    let seqs: Vec<u64> = session.journal().iter().map(|e| e.seq).collect();
    assert_eq!(seqs, [1, 2, 3, 4, 5]);
    assert_eq!(session.journal()[1].ms, 1500);
    assert_eq!(session.journal()[3].ms, 2000);

    let text = serde_json::to_string(session.journal()).unwrap();
    assert!(
        text.contains(
            r#""event":"do","code":"delete-ripple","action":{"do":"delete","items":[3],"ripple":true}"#
        ),
        "{text}"
    );
    let back: Vec<mixpilot_editor_core::JournalEntry> = serde_json::from_str(&text).unwrap();
    assert_eq!(back, session.journal());
}

#[test]
fn history_is_limited() {
    let mut session = Session::new(Project::new(48_000));
    for i in 0..UNDO_DEPTH + 50 {
        session
            .apply(Action::AddMarker {
                pos: secs(i as f64),
                name: String::new(),
            })
            .unwrap();
    }
    let mut undone = 0;
    while session.undo() {
        undone += 1;
    }
    assert_eq!(undone, UNDO_DEPTH);
    assert_eq!(session.project().markers.len(), 50);
}

#[test]
fn several_actions_can_be_one_step() {
    let mut session = Session::new(Project::new(48_000));
    let empty = session.project().clone();
    // первая запись задаёт частоту проекта: смена частоты и импорт отменяются вместе
    let outcomes = session
        .apply_all(vec![import(), import(), Action::SetSampleRate { rate: 44_100 }])
        .unwrap();
    assert_eq!(outcomes.len(), 3);
    assert_eq!(outcomes[1].items.len(), 1);
    assert_eq!(session.project().sample_rate, 44_100);
    assert_eq!(session.project().item_count(), 2);
    assert_eq!(session.serial(), 1);
    // шаг называется по первому действию
    assert_eq!(session.undo_label(), Some("Импорт записи"));
    // в журнале каждое действие записано отдельно
    let codes: Vec<&str> = session
        .journal()
        .iter()
        .map(|entry| match &entry.event {
            JournalEvent::Do {
                code, error: None, ..
            } => code.as_str(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(codes, ["import", "import", "sample-rate"]);

    assert!(session.undo());
    assert_eq!(*session.project(), empty);
    assert!(!session.can_undo());
    assert!(session.redo());
    assert_eq!(session.project().item_count(), 2);

    // пустой список ничего не делает
    assert!(session.apply_all(Vec::new()).unwrap().is_empty());
    assert_eq!(session.serial(), 1);
}

#[test]
fn a_step_that_removes_several_tracks_says_so() {
    let mut session = Session::new(Project::new(48_000));
    session.apply_all(vec![import(), import(), import()]).unwrap();
    let project = session.project().clone();
    let tracks: Vec<TrackId> = project.tracks.iter().map(|track| track.id).collect();
    let remove = |track: usize| Action::RemoveTrack { track: tracks[track] };

    session.apply_all(vec![remove(0), remove(2)]).unwrap();
    let left: Vec<TrackId> = session.project().tracks.iter().map(|track| track.id).collect();
    assert_eq!(left, [tracks[1]]);
    assert_eq!(session.undo_label(), Some("Удалить дорожки"));
    assert!(session.undo());
    assert_eq!(*session.project(), project);
    assert_eq!(session.redo_label(), Some("Удалить дорожки"));

    // одна дорожка — обычное удаление, а смешанный шаг, как и всякий, называется по первому
    // действию
    session.apply_all(vec![remove(1)]).unwrap();
    assert_eq!(session.undo_label(), Some("Удалить дорожку"));
    session.apply_all(vec![remove(0), import()]).unwrap();
    assert_eq!(session.undo_label(), Some("Удалить дорожку"));
}

#[test]
fn a_step_of_several_actions_is_all_or_nothing() {
    let (mut session, item) = session_with_recording();
    let before = session.project().clone();
    let journal = session.journal().len();
    let result = session.apply_all(vec![
        Action::Split {
            items: vec![item],
            at: secs(10.0),
        },
        Action::SetItemMute {
            item: ItemId(9999),
            mute: true,
        },
    ]);
    assert_eq!(result, Err(ActionError::NoItem(ItemId(9999))));
    assert_eq!(*session.project(), before);
    assert_eq!(session.serial(), 1);
    assert_eq!(session.undo_label(), Some("Импорт записи"));
    // записано только то действие, которое не выполнилось
    assert_eq!(session.journal().len(), journal + 1);
    assert!(matches!(
        &session.journal().last().unwrap().event,
        JournalEvent::Do { code, error: Some(_), .. } if code == "item-mute"
    ));
}

#[test]
fn a_step_on_a_region_is_named_after_the_region() {
    let mut session = Session::new(Project::new(48_000));
    let region = session
        .apply(Action::AddRegion {
            from: secs(1.0),
            to: secs(2.0),
            name: String::new(),
        })
        .unwrap()
        .marker
        .unwrap();
    assert_eq!(session.undo_label(), Some("Создать регион"));
    let marker = session
        .apply(Action::AddMarker {
            pos: secs(3.0),
            name: String::new(),
        })
        .unwrap()
        .marker
        .unwrap();

    let rename = |marker| Action::RenameMarker {
        marker,
        name: "куплет".into(),
    };
    let shift = |marker| Action::MoveMarker {
        marker,
        pos: secs(4.0),
    };
    for (action, label) in [
        (rename(region), "Переименовать регион"),
        (rename(marker), "Переименовать маркер"),
        (shift(region), "Передвинуть регион"),
        (shift(marker), "Передвинуть маркер"),
    ] {
        session.apply(action).unwrap();
        assert_eq!(session.undo_label(), Some(label));
    }
    // в журнал действие идёт под прежним кодом: проверки уроков узнают его по нему
    assert!(matches!(
        &session.journal().last().unwrap().event,
        JournalEvent::Do { code, error: None, .. } if code == "move-marker"
    ));

    // и регион удаляется под своим именем: название шага берётся, пока регион ещё есть
    session.apply(Action::RemoveMarker { marker: region }).unwrap();
    assert_eq!(session.undo_label(), Some("Удалить регион"));
    session.undo();
    assert_eq!(session.redo_label(), Some("Удалить регион"));
    session
        .apply_all(vec![
            Action::RemoveMarker { marker: region },
            Action::RemoveMarker { marker },
        ])
        .unwrap();
    assert_eq!(session.undo_label(), Some("Удалить регион"));
    session.undo();
    session.apply(Action::RemoveMarker { marker }).unwrap();
    assert_eq!(session.undo_label(), Some("Удалить маркер"));
}
