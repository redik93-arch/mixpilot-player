//! Запись удалили и положили заново, подвинули или сделали громче: чат находит её сам, и план не
//! теряется.

mod common;

use common::site::{cut, plan, planned, tracks_of, Step, Talks};
use common::{deaf_player, editor, secs, wait};
use mixpilot_assistant::cut::REMOVED;
use mixpilot_editor::chat::{Act, Chat};
use mixpilot_editor::editor::Editor;
use mixpilot_editor_core::{Action, Item, TrackId};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const CUT: [&str; 5] = ["01 Ведущий", "02 Общее пение", "03 Хор", "04 Слово", REMOVED];

fn by_hand(editor: &mut Editor, action: Action) {
    assert!(editor.apply(action).is_some(), "{:?}", editor.notice());
}

/// Удалить дорожки по одной, как это делает человек.
fn remove_tracks(editor: &mut Editor) {
    while let Some(track) = editor.project().tracks.first().map(|track| track.id) {
        by_hand(editor, Action::RemoveTrack { track });
    }
}

/// Новая дорожка, выбранная: запись ляжет на неё.
fn add_track(editor: &mut Editor, name: &str) -> TrackId {
    let name = name.to_string();
    by_hand(editor, Action::AddTrack { name, index: None });
    let track = editor.project().tracks.last().unwrap().id;
    editor.select_track(track);
    track
}

fn lay(editor: &mut Editor, wav: &Path) {
    assert_eq!(editor.import_files(&[wav.to_path_buf()]), 1);
}

/// Сколько раз спрашивали ИИ и сколько раз слушали запись.
fn spent(talks: &Talks) -> (usize, usize) {
    let asked = talks.site.asked.lock().unwrap().len();
    (asked, talks.site.listened.lock().unwrap().len())
}

/// Элементы номеров: где лежат, с какого места записи взяты и какой они длины, с.
fn places(editor: &Editor) -> Vec<[f64; 3]> {
    let items = editor.project().tracks.iter().flat_map(|track| &track.items);
    let place = |item: &Item| [item.pos, item.offset, item.len].map(|time| time.as_secs_f64());
    items.map(place).collect()
}

/// Другая запись той же длины.
fn another(talks: &Talks) -> PathBuf {
    let mut bytes = std::fs::read(&talks.wav).unwrap();
    bytes[1000..].iter_mut().step_by(2).for_each(|byte| *byte ^= 1);
    let wav = talks.dir.join("Другая.wav");
    std::fs::write(&wav, bytes).unwrap();
    wav
}

#[test]
fn a_recording_laid_again_is_planned_and_cut() {
    let (mut editor, _card) = editor();
    let mut talks = cut("moved-again", &mut editor);
    remove_tracks(&mut editor);
    add_track(&mut editor, "Дорожка 1");
    let wav = talks.wav.clone();
    lay(&mut editor, &wav);
    assert_eq!(tracks_of(&editor), ["Дорожка 1"]);

    let again = plan(&talks.site);
    talks.site.will([
        Step::Ask("", vec![("listen_recording", json!({}))]),
        Step::Ask("", vec![("propose_plan", again)]),
        Step::Ask("", vec![("apply_plan", json!({}))]),
        Step::Say("Нарезал."),
    ]);
    talks.say(&mut editor, "Составь план заново и нарежь");
    assert!(
        talks.results()[0].starts_with("Нарезано: 4 номера"),
        "{:?}",
        talks.results()
    );
    assert_eq!(tracks_of(&editor), CUT);
    assert!(talks.chat.card().unwrap().cut);
    assert_eq!(spent(&talks).1, 1, "второй раз запись не слушали");
}

#[test]
fn the_plan_waits_for_the_recording_to_come_back() {
    let (mut editor, _card) = editor();
    let mut talks = cut("moved-button", &mut editor);
    let change = json!({ "changes": [{ "do": "remove", "number": 1 }] });
    talks
        .site
        .will([Step::Ask("", vec![("edit_plan", change)]), Step::Say("Убрал.")]);
    talks.say(&mut editor, "Ведущего убери");
    let before = places(&editor);

    // записи на ленте нет: резать нечего, но план на месте вместе с правкой словами
    remove_tracks(&mut editor);
    let spent_before = spent(&talks);
    talks.act(&mut editor, Act::Cut);
    let shown = talks.shown();
    assert_eq!(
        shown.last().unwrap(),
        "! На ленте нет ни одной записи: её надо положить на дорожку"
    );
    let card = talks.chat.card().unwrap();
    assert_eq!((card.rows.len(), card.cut), (3, false));

    let wav = talks.wav.clone();
    lay(&mut editor, &wav);
    talks.act(&mut editor, Act::Cut);
    assert_eq!(
        tracks_of(&editor),
        ["01 Общее пение", "02 Хор", "03 Слово", REMOVED]
    );
    assert_eq!(places(&editor), before);
    assert_eq!(spent(&talks), spent_before, "ни ИИ, ни слух не понадобились");
}

#[test]
fn undo_brings_back_the_cut_and_the_talk_about_it() {
    let (mut editor, _card) = editor();
    let mut talks = cut("moved-undo", &mut editor);
    let serial = editor.session().serial();
    remove_tracks(&mut editor);
    let wav = talks.wav.clone();
    lay(&mut editor, &wav);
    talks.settle(&mut editor);
    assert!(!talks.chat.card().unwrap().cut);
    while editor.session().serial() != serial {
        editor.undo();
        talks.settle(&mut editor);
    }
    let card = talks.chat.card().unwrap();
    assert_eq!((card.rows.len(), card.cut), (4, true));
    let change = json!({ "changes": [{ "do": "merge", "numbers": [2, 3] }] });
    talks
        .site
        .will([Step::Ask("", vec![("edit_plan", change)]), Step::Say("Склеил.")]);
    talks.say(&mut editor, "Склей песню и хор");
    assert_eq!(tracks_of(&editor).len(), 4, "{:?}", talks.results());
}

#[test]
fn a_recording_laid_later_is_cut_later() {
    let (mut editor, _card) = editor();
    let mut talks = cut("moved-later", &mut editor);
    let before = places(&editor);
    remove_tracks(&mut editor);
    let wav = talks.wav.clone();
    editor.set_cursor(secs(12.5));
    lay(&mut editor, &wav);
    talks.act(&mut editor, Act::Cut);
    assert_eq!(tracks_of(&editor), CUT);
    let later: Vec<[f64; 3]> = before
        .iter()
        .map(|[pos, offset, len]| [pos + 12.5, *offset, *len])
        .collect();
    assert_eq!(places(&editor), later);
}

#[test]
fn a_recording_changed_in_place_keeps_its_plan() {
    let (mut editor, _card) = editor();
    let mut talks = planned("moved-changed", &mut editor);
    let item = editor.project().tracks[0].items[0].id;
    // сделали тише, подвинули и случайно разрезали
    by_hand(&mut editor, Action::SetItemGain { item, gain_db: -3.0 });
    talks.settle(&mut editor);
    by_hand(
        &mut editor,
        Action::Move {
            items: vec![item],
            delta: secs(2.0),
            track_delta: 0,
        },
    );
    talks.settle(&mut editor);
    by_hand(
        &mut editor,
        Action::Split {
            items: vec![item],
            at: secs(50.0),
        },
    );
    talks.act(&mut editor, Act::Cut);
    assert_eq!(tracks_of(&editor), CUT);
    let project = editor.project();
    assert!(project
        .tracks
        .iter()
        .flat_map(|track| &track.items)
        .all(|item| item.gain_db == -3.0));
    // песня, внутри которой теперь разрез, не щёлкает на нём
    let song = &project.tracks[1].items;
    assert_eq!(song.len(), 2);
    assert_eq!(song[0].end(), song[1].pos);
    assert_eq!((song[0].fade_out.len.0, song[1].fade_in.len.0), (0, 0));
}

#[test]
fn a_recording_from_another_folder_is_the_same_recording() {
    let (mut editor, _card) = editor();
    let mut talks = cut("moved-folder", &mut editor);
    remove_tracks(&mut editor);
    let folder = talks.dir.join("Оригиналы");
    std::fs::create_dir_all(&folder).unwrap();
    let wav = folder.join("Служение.wav");
    std::fs::copy(&talks.wav, &wav).unwrap();
    lay(&mut editor, &wav);
    let before = spent(&talks);
    talks.act(&mut editor, Act::Cut);
    assert_eq!(tracks_of(&editor), CUT);
    assert_eq!(spent(&talks), before);
}

#[test]
fn another_recording_is_not_cut_by_the_old_plan() {
    let (mut editor, _card) = editor();
    let mut talks = cut("moved-another", &mut editor);
    remove_tracks(&mut editor);
    let wav = another(&talks);
    lay(&mut editor, &wav);
    talks.act(&mut editor, Act::Cut);
    let shown = talks.shown();
    assert!(
        shown
            .last()
            .unwrap()
            .starts_with("! Дорожка с записью изменилась"),
        "{shown:#?}"
    );
    assert_eq!(tracks_of(&editor), ["Другая"]);
    // её слушают, и плана у неё ещё нет
    talks.site.will([
        Step::Ask("", vec![("listen_recording", json!({}))]),
        Step::Say("Послушал."),
    ]);
    talks.say(&mut editor, "Нарежь");
    assert_eq!(spent(&talks).1, 2);
    assert!(talks.chat.card().is_none());
}

#[test]
fn a_second_recording_does_not_make_the_chat_forget_the_first() {
    let (mut editor, _card) = editor();
    let mut talks = cut("moved-second", &mut editor);
    let wav = another(&talks);
    let track = add_track(&mut editor, "Второе");
    lay(&mut editor, &wav);
    let second = plan(&talks.site);
    talks.site.will([
        Step::Ask("", vec![("listen_recording", json!({ "track": 6 }))]),
        Step::Ask("", vec![("propose_plan", second)]),
        Step::Say("Вот план второго."),
    ]);
    talks.say(&mut editor, "Теперь нарежь второе");
    let card = talks.chat.card().unwrap();
    assert_eq!((card.rows.len(), card.cut), (4, false));
    // второе убрали — на ленте лежит первое, и разговор снова о нём
    by_hand(&mut editor, Action::RemoveTrack { track });
    talks.settle(&mut editor);
    assert!(talks.chat.card().unwrap().cut);
}

#[test]
fn a_project_closed_without_saving_finds_its_recording() {
    let (mut editor, _card) = editor();
    let mut talks = cut("moved-closed", &mut editor);
    let file = talks.dir.join("Служение.mixproj");
    remove_tracks(&mut editor);
    let wav = talks.wav.clone();
    lay(&mut editor, &wav);
    talks.settle(&mut editor);
    assert!(editor.save_as(&file));
    let saved = editor.project().tracks[0].id;
    // запись положили ещё раз, а проект закрыли, не сохранив: разговор помнит дорожку, которой в нём нет
    remove_tracks(&mut editor);
    lay(&mut editor, &wav);
    talks.settle(&mut editor);
    let beside = talks.dir.join("Расшифровка").join("Служение.chat.json");
    let track = |id: TrackId| format!("\"tape\":{{\"track\":{}", id.0);
    let last = editor.project().tracks[0].id;
    talks.until(&mut editor, "разговор записан", |_| {
        std::fs::read_to_string(&beside).is_ok_and(|kept| kept.contains(&track(last)))
    });
    assert_ne!(saved, last);

    let (site, dir) = (talks.site.clone(), talks.dir.clone());
    drop(talks);
    let mut editor = Editor::new(deaf_player());
    assert!(editor.open_project(&file));
    wait(&mut editor, "проект открылся", |editor| {
        editor.session().file().is_some()
    });
    let chat = Chat::new(site.clone(), Arc::new(|| ()));
    let mut talks = Talks { site, chat, dir, wav };
    talks.settle(&mut editor);
    let before = spent(&talks);
    talks.act(&mut editor, Act::Cut);
    assert_eq!(tracks_of(&editor), CUT, "{:#?}", talks.shown());
    assert_eq!(spent(&talks), before);
}
