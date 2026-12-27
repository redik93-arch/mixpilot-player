//! Редактор без окна: всё, что умеет программа, проверяется командами, как их вызывает экран.

mod common;

use common::{editor, scratch, secs, steady_tone, tone, wait, RATE};
use mixpilot_editor::editor::{Editor, ExportStage, Exported, NoticeKind, Saved, DEFAULT_RATE};
use mixpilot_editor::media::Wave;
use mixpilot_editor_audio::WavFile;
use mixpilot_editor_core::{file, Action, FadeShape, ItemId, JournalEvent, MarkerId, Time};
use std::fs;
use std::sync::Arc;

fn notice_of(editor: &mixpilot_editor::editor::Editor) -> (NoticeKind, String) {
    let notice = editor.notice().expect("редактор что-то сообщил");
    (notice.kind, notice.text.clone())
}

#[test]
fn a_new_editor_holds_an_empty_unsaved_project() {
    let (editor, _card) = editor();
    assert!(editor.project().is_empty());
    assert_eq!(editor.project().sample_rate, DEFAULT_RATE);
    assert_eq!(editor.title(), "Новый проект — MixPilot Studio");
    assert_eq!(editor.summary(), "48 кГц · 0:00.000");
    assert!(!editor.session().is_dirty());
    assert!(!editor.playing() && !editor.busy());
    assert_eq!(editor.cursor(), Time::ZERO);
}

#[test]
fn the_first_recording_lands_on_a_new_track_and_brings_its_rate() {
    let dir = scratch("import-first");
    let path = dir.join("голос.wav");
    tone(&path, 44_100, 1, 1.5);
    let (mut editor, _card) = editor();

    assert_eq!(editor.import_files(std::slice::from_ref(&path)), 1);

    let project = editor.project();
    assert_eq!(project.sample_rate, 44_100, "проект взял частоту первой записи");
    assert_eq!(project.tracks.len(), 1);
    let item = &project.tracks[0].items[0];
    assert_eq!((item.pos, item.len), (Time::ZERO, secs(1.5)));
    assert_eq!(item.name, "голос");
    assert!(editor.is_selected(item.id), "новый элемент выделен");
    assert!(editor.fit_pending, "проект покажется целиком");
    assert_eq!(
        notice_of(&editor),
        (
            NoticeKind::Info,
            "Импортировано: голос.wav (44,1 кГц, моно, 0:01.500)".into()
        )
    );
    assert_eq!(editor.title(), "Новый проект* — MixPilot Studio");

    // запись и частота пришли одним шагом истории
    assert_eq!(editor.session().undo_label(), Some("Импорт записи"));
    editor.undo();
    assert!(editor.project().tracks.is_empty());
    assert_eq!(editor.project().sample_rate, DEFAULT_RATE);
    assert!(editor.selection().is_empty());
    assert!(!editor.session().can_undo());
    editor.redo();
    assert_eq!(editor.project().item_count(), 1);
    assert_eq!(editor.project().sample_rate, 44_100);
}

#[test]
fn later_recordings_go_to_the_cursor_and_keep_the_project_rate() {
    let dir = scratch("import-later");
    let (first, second, third) = (dir.join("a.wav"), dir.join("b.wav"), dir.join("c.wav"));
    tone(&first, 44_100, 2, 1.0);
    tone(&second, 48_000, 2, 0.5);
    tone(&third, 48_000, 1, 0.25);
    let (mut editor, _card) = editor();
    editor.import_files(&[first]);
    editor.set_cursor(secs(2.0));

    assert_eq!(editor.import_files(&[second, third]), 2);

    let project = editor.project();
    assert_eq!(project.sample_rate, 44_100);
    assert_eq!(project.tracks.len(), 3, "каждая запись на своей дорожке");
    assert_eq!(project.tracks[1].items[0].pos, secs(2.0));
    assert_eq!(project.tracks[2].items[0].pos, secs(2.0));
    assert_eq!(
        editor.selection().len(),
        2,
        "выделены только что пришедшие элементы"
    );
    assert_eq!(
        notice_of(&editor),
        (NoticeKind::Info, "Импортировано записей: 2".into())
    );
    // две записи разом — один шаг истории
    editor.undo();
    assert_eq!(editor.project().tracks.len(), 1);
}

#[test]
fn a_folder_of_recorder_files_is_one_long_recording() {
    let dir = scratch("import-folder");
    let card = dir.join("Карта рекордера");
    fs::create_dir_all(card.join("Другое")).unwrap();
    // рекордер режет запись на равные файлы, последний короче; на флешке рядом лежит чужое
    tone(&card.join("ZOOM0002.WAV"), 8000, 1, 605.0);
    tone(&card.join("ZOOM0010.WAV"), 8000, 1, 30.0);
    tone(&card.join("ZOOM0001.WAV"), 8000, 1, 605.0);
    fs::write(card.join("._ZOOM0001.WAV"), "macOS").unwrap();
    fs::write(card.join("заметки.txt"), "17 мая").unwrap();
    let (mut editor, _card) = editor();
    editor.set_cursor(secs(2.0));

    assert_eq!(editor.import_files(std::slice::from_ref(&card)), 3);

    let project = editor.project();
    assert_eq!(project.tracks.len(), 1, "все файлы на одной дорожке");
    let laid: Vec<(&str, f64)> = project.tracks[0]
        .items
        .iter()
        .map(|item| (item.name.as_str(), item.pos.as_secs_f64()))
        .collect();
    assert_eq!(
        laid,
        [("ZOOM0001", 2.0), ("ZOOM0002", 607.0), ("ZOOM0010", 1212.0)]
    );
    assert_eq!(
        notice_of(&editor),
        (
            NoticeKind::Info,
            "Запись из 3 файлов легла подряд на одну дорожку: 20:40.000".into()
        )
    );
    editor.undo();
    assert!(editor.project().is_empty(), "один шаг истории");

    // выбранная дорожка принимает их все
    let track = editor.add_track(true).unwrap();
    editor.select_track(track);
    assert_eq!(
        editor.import_files(&[card.join("ZOOM0010.WAV"), card.join("ZOOM0001.WAV")]),
        2
    );
    let project = editor.project();
    assert_eq!(project.tracks.len(), 1);
    assert_eq!(
        project.tracks[0].items[1].name, "ZOOM0010",
        "порядок — по номеру в имени"
    );

    // в папке без записей брать нечего
    assert_eq!(editor.import_files(&[card.join("Другое")]), 0);
    assert_eq!(
        notice_of(&editor),
        (
            NoticeKind::Error,
            "Не открылось: в папке «Другое» нет записей".into()
        )
    );
}

#[test]
fn the_rest_of_a_recording_lands_right_after_its_beginning() {
    let dir = scratch("import-rest");
    let file = |name: &str| dir.join(format!("{name}.wav"));
    // рекордер начал второй файл, когда запись остановили и включили снова
    let names = ["at-10-50-01", "at-10-50-02", "at-10-50-03"];
    for (name, seconds) in names.iter().zip([605.0, 615.0, 30.0]) {
        tone(&file(name), 8000, 1, seconds);
    }
    let (mut editor, _card) = editor();
    editor.import_files(&[file(names[0])]);
    let begun = editor.project().tracks[0].id;
    // курсор стоит посреди записи, а ложится она всё равно за концом
    editor.set_cursor(secs(100.0));
    assert_eq!(editor.import_files(&[file(names[1])]), 1);
    let laid = |editor: &Editor, track: usize| -> Vec<(String, f64)> {
        let items = &editor.project().tracks[track].items;
        items
            .iter()
            .map(|item| (item.name.clone(), item.pos.as_secs_f64()))
            .collect()
    };
    assert_eq!(editor.project().tracks.len(), 1);
    assert_eq!(
        laid(&editor, 0),
        [(names[0].into(), 0.0), (names[1].into(), 605.0)]
    );
    assert_eq!(
        notice_of(&editor),
        (
            NoticeKind::Info,
            "Продолжение записи легло сразу за её началом. На ленте теперь 20:20.000".into()
        )
    );
    editor.undo();
    assert_eq!(laid(&editor, 0).len(), 1, "один шаг истории");

    // два последних файла разом — тоже продолжение
    assert_eq!(editor.import_files(&[file(names[2]), file(names[1])]), 2);
    assert_eq!(
        laid(&editor, 0)[1..],
        [(names[1].into(), 605.0), (names[2].into(), 1220.0)]
    );
    editor.undo();

    // выбрана другая дорожка: туда и ложится, к курсору
    let other = editor.add_track(true).unwrap();
    editor.select_track(other);
    editor.import_files(&[file(names[1])]);
    assert_eq!(laid(&editor, 1), [(names[1].into(), 100.0)]);
    editor.undo();
    editor.select_track(begun);
    editor.import_files(&[file(names[1])]);
    assert_eq!(laid(&editor, 0).len(), 2, "выбрана дорожка с началом");
}

#[test]
fn a_file_that_is_not_a_recording_is_reported_and_changes_nothing() {
    let dir = scratch("import-bad");
    let bad = dir.join("письмо.wav");
    fs::write(&bad, "это не звук").unwrap();
    let good = dir.join("звук.wav");
    tone(&good, RATE, 2, 0.5);
    let (mut editor, _card) = editor();

    // внутри не WAV: вдруг это другой звук под чужим именем — разбирается распаковка
    assert_eq!(editor.import_files(std::slice::from_ref(&bad)), 0);
    wait(&mut editor, "ответ распаковки", |editor| {
        !editor.importing()
    });
    assert_eq!(
        notice_of(&editor),
        (
            NoticeKind::Error,
            "Не открылось: письмо.wav: это не звук и не видео, или файл испорчен".into()
        )
    );
    assert!(editor.project().is_empty());
    assert!(!editor.session().is_dirty() && !editor.session().can_undo());

    // плохой файл не мешает хорошему рядом, и о плохом всё равно сказано
    editor.import_files(&[bad.clone(), good]);
    wait(&mut editor, "импорт обоих", |editor| {
        !editor.importing()
    });
    let (kind, text) = notice_of(&editor);
    assert_eq!(kind, NoticeKind::Error);
    assert!(text.starts_with("Импортировано: звук.wav"), "{text}");
    assert!(text.contains("Не открылось: письмо.wav"), "{text}");
    assert_eq!(editor.project().item_count(), 1);

    // файл поправили: он открывается без перезапуска редактора
    tone(&bad, RATE, 1, 0.5);
    assert_eq!(editor.import_files(&[bad]), 1);
}

#[test]
fn the_waveform_is_built_in_the_background() {
    let dir = scratch("wave");
    let path = dir.join("a.wav");
    tone(&path, RATE, 2, 3.0);
    let (mut editor, _card) = editor();
    editor.import_files(&[path]);
    let source = editor.project().sources[0].id;

    assert!(editor.wave_of(source).is_some(), "волна заказана сразу");
    wait(&mut editor, "волна записи", |e| {
        matches!(e.wave_of(source), Some(Wave::Ready(_)))
    });
    let Some(Wave::Ready(peaks)) = editor.wave_of(source) else {
        unreachable!()
    };
    assert_eq!((peaks.channels(), peaks.frames()), (2, 3 * RATE as u64));
    assert!(!editor.busy());
    assert!(editor.file_of(source).is_some());
    assert!(editor.missing(source).is_none());
}

#[test]
fn split_cuts_at_the_cursor() {
    let dir = scratch("split");
    let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
    tone(&a, RATE, 2, 2.0);
    tone(&b, RATE, 2, 2.0);
    let (mut editor, _card) = editor();
    editor.import_files(&[a, b]);
    let top = editor.project().tracks[0].items[0].id;
    let bottom = editor.project().tracks[1].items[0].id;

    // выделен только верхний элемент: режется он один
    editor.click_item(top, false);
    editor.set_cursor(secs(0.5));
    editor.split();
    let project = editor.project();
    assert_eq!(project.tracks[0].items.len(), 2);
    assert_eq!(project.tracks[1].items.len(), 1);
    let right = project.tracks[0].items[1].id;
    assert_eq!(project.tracks[0].items[0].end(), secs(0.5));
    assert_eq!(project.tracks[0].items[1].pos, secs(0.5));
    assert!(
        editor.is_selected(top) && editor.is_selected(right),
        "выделены обе половины"
    );
    assert_eq!(
        notice_of(&editor),
        (NoticeKind::Info, "Разрезано на 0:00.500".into())
    );

    // ничего не выделено: режется всё, что под курсором
    editor.clear_selection();
    editor.set_cursor(secs(1.25));
    editor.split();
    let project = editor.project();
    assert_eq!(
        (project.tracks[0].items.len(), project.tracks[1].items.len()),
        (3, 2)
    );
    assert!(
        editor.selection().is_empty(),
        "невыделенное после разреза не выделяется"
    );
    assert!(project.item(bottom).is_some());

    // выделенный элемент не под курсором: режется то, что под курсором
    editor.click_item(top, false);
    editor.set_cursor(secs(1.75));
    editor.split();
    assert_eq!(editor.project().item_count(), 7);

    // на стыке и в пустоте резать нечего: проект и история не меняются
    let steps = editor.session().serial();
    for at in [1.25, 2.0, 5.0] {
        editor.set_cursor(secs(at));
        editor.split();
        assert_eq!(
            notice_of(&editor),
            (
                NoticeKind::Info,
                "Под курсором нет элемента, который можно разрезать".into()
            )
        );
    }
    assert_eq!(editor.project().item_count(), 7);
    assert_eq!(editor.session().serial(), steps);
}

#[test]
fn the_selected_time_splits_items_at_both_edges() {
    use std::collections::BTreeSet;
    let dir = scratch("split-at-selection");
    let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
    tone(&a, RATE, 2, 2.0);
    tone(&b, RATE, 2, 4.0);
    let (mut editor, _card) = editor();
    editor.import_files(&[a, b]);
    let top = editor.project().tracks[0].items[0].id;
    let bottom = editor.project().tracks[1].items[0].id;
    let spans = |editor: &Editor, track: usize| -> Vec<(Time, Time)> {
        editor.project().tracks[track]
            .items
            .iter()
            .map(|item| (item.pos, item.end()))
            .collect()
    };
    let piece = |editor: &Editor, track: usize, index: usize| editor.project().tracks[track].items[index].id;
    let selected = |editor: &Editor| editor.selection().clone();
    let (whole_top, whole_bottom) = (vec![(Time::ZERO, secs(2.0))], vec![(Time::ZERO, secs(4.0))]);

    // без выделения времени резать негде: редактор подсказывает, как выделить
    editor.clear_selection();
    let before = editor.session().serial();
    editor.split_at_time_selection();
    assert_eq!(
        notice_of(&editor),
        (
            NoticeKind::Info,
            "Выделения времени нет: протяните мышью по линейке над дорожками".into()
        )
    );
    assert_eq!(editor.session().serial(), before);

    // ничего не выделено: режется всё, что пересекает края, одним шагом истории
    editor.select_time(secs(0.5), secs(1.5));
    editor.split_at_time_selection();
    assert_eq!(
        spans(&editor, 0),
        vec![
            (Time::ZERO, secs(0.5)),
            (secs(0.5), secs(1.5)),
            (secs(1.5), secs(2.0))
        ]
    );
    assert_eq!(
        spans(&editor, 1),
        vec![
            (Time::ZERO, secs(0.5)),
            (secs(0.5), secs(1.5)),
            (secs(1.5), secs(4.0))
        ]
    );
    let middle = &editor.project().tracks[0].items[1];
    assert_eq!(middle.offset, secs(0.5), "кусок играет своё место записи");
    assert_eq!(piece(&editor, 0, 0), top, "левый кусок остался тем же элементом");
    assert_eq!(
        selected(&editor),
        BTreeSet::from([piece(&editor, 0, 1), piece(&editor, 1, 1)]),
        "выделены куски внутри"
    );
    assert_eq!(
        notice_of(&editor),
        (
            NoticeKind::Info,
            "Разрезано по краям выделения 0:00.500–0:01.500, куски внутри выделены".into()
        )
    );
    assert_eq!(
        editor.time_selection(),
        Some((secs(0.5), secs(1.5))),
        "выделение времени остаётся"
    );
    assert_eq!(editor.session().undo_label(), Some("Разрезать"));
    // урок видит в журнале два разреза: сначала по правому краю, потом по левому
    let cuts: Vec<Time> = editor
        .session()
        .journal()
        .iter()
        .filter_map(|entry| match &entry.event {
            JournalEvent::Do {
                code,
                action: Action::Split { at, .. },
                error: None,
            } if code == "split" => Some(*at),
            _ => None,
        })
        .collect();
    assert_eq!(cuts, vec![secs(1.5), secs(0.5)]);
    editor.undo();
    assert_eq!(
        (spans(&editor, 0), spans(&editor, 1)),
        (whole_top.clone(), whole_bottom.clone())
    );

    // выделен верхний элемент: режется только он
    editor.click_item(top, false);
    editor.select_time(secs(0.5), secs(1.5));
    editor.split_at_time_selection();
    assert_eq!(spans(&editor, 0).len(), 3);
    assert_eq!(spans(&editor, 1), whole_bottom);
    assert_eq!(selected(&editor), BTreeSet::from([piece(&editor, 0, 1)]));
    assert_eq!(
        notice_of(&editor).1,
        "Разрезано по краям выделения 0:00.500–0:01.500, кусок внутри выделен"
    );
    editor.undo();

    // выделенный элемент кончается там, где выделение времени начинается: режется всё, что
    // в выделение заходит
    editor.click_item(top, false);
    editor.select_time(secs(2.0), secs(3.0));
    editor.split_at_time_selection();
    assert_eq!(spans(&editor, 0), whole_top);
    assert_eq!(
        spans(&editor, 1),
        vec![
            (Time::ZERO, secs(2.0)),
            (secs(2.0), secs(3.0)),
            (secs(3.0), secs(4.0))
        ]
    );
    assert_eq!(selected(&editor), BTreeSet::from([piece(&editor, 1, 1)]));
    editor.undo();

    // второй край за концом элемента: он режется только по первому
    editor.clear_selection();
    editor.select_time(secs(1.0), secs(3.0));
    editor.split_at_time_selection();
    assert_eq!(
        spans(&editor, 0),
        vec![(Time::ZERO, secs(1.0)), (secs(1.0), secs(2.0))]
    );
    assert_eq!(
        spans(&editor, 1),
        vec![
            (Time::ZERO, secs(1.0)),
            (secs(1.0), secs(3.0)),
            (secs(3.0), secs(4.0))
        ]
    );
    assert_eq!(
        selected(&editor),
        BTreeSet::from([piece(&editor, 0, 1), piece(&editor, 1, 1)])
    );
    // выделенный кусок начинается там, где выделение времени кончается: тоже режется всё
    let tail = piece(&editor, 1, 2);
    editor.click_item(tail, false);
    editor.select_time(secs(2.5), secs(3.0));
    editor.split_at_time_selection();
    assert_eq!(
        spans(&editor, 1),
        vec![
            (Time::ZERO, secs(1.0)),
            (secs(1.0), secs(2.5)),
            (secs(2.5), secs(3.0)),
            (secs(3.0), secs(4.0))
        ]
    );
    assert_eq!(selected(&editor), BTreeSet::from([piece(&editor, 1, 2)]));
    editor.undo();
    editor.undo();

    // выделение с самого начала: слева резать нечего, внутри остаются левые куски
    editor.select_time(Time::ZERO, secs(0.5));
    editor.split_at_time_selection();
    assert_eq!(
        spans(&editor, 0),
        vec![(Time::ZERO, secs(0.5)), (secs(0.5), secs(2.0))]
    );
    assert_eq!(selected(&editor), BTreeSet::from([top, bottom]));
    editor.undo();

    // целый элемент внутри выделения не режется, но выделяется вместе с кусками
    editor.select_time(Time::ZERO, secs(3.0));
    editor.split_at_time_selection();
    assert_eq!(spans(&editor, 0), whole_top);
    assert_eq!(
        spans(&editor, 1),
        vec![(Time::ZERO, secs(3.0)), (secs(3.0), secs(4.0))]
    );
    assert_eq!(selected(&editor), BTreeSet::from([top, bottom]));
    assert_eq!(
        notice_of(&editor).1,
        "Разрезано по краям выделения 0:00.000–0:03.000, куски внутри выделены"
    );
    editor.undo();

    // края не задевают середину ни одного элемента: проект, история и выделение стоят
    editor.click_item(bottom, false);
    let steps = editor.session().serial();
    for (from, to) in [(0.0, 4.0), (5.0, 6.0), (0.0005, 4.0)] {
        editor.select_time(secs(from), secs(to));
        editor.split_at_time_selection();
        assert_eq!(
            notice_of(&editor),
            (
                NoticeKind::Info,
                "На краях выделения нет элемента, который можно разрезать".into()
            ),
            "{from}–{to}"
        );
    }
    assert_eq!(editor.session().serial(), steps);
    assert_eq!(selected(&editor), BTreeSet::from([bottom]));

    // выделение короче 1 мс: куску между краями не поместиться
    editor.select_time(secs(1.0), secs(1.0005));
    editor.split_at_time_selection();
    assert_eq!(
        notice_of(&editor),
        (
            NoticeKind::Info,
            "Выделение короче 1 мс: между его краями не поместится ни один кусок".into()
        )
    );
    assert_eq!(editor.session().serial(), steps);

    // элемент заходит в выделение меньше чем на 1 мс: его не режут и не выделяют
    editor.clear_selection();
    editor.select_time(secs(1.9995), secs(3.0));
    editor.split_at_time_selection();
    assert_eq!(spans(&editor, 0), whole_top);
    assert_eq!(spans(&editor, 1).len(), 3);
    assert_eq!(selected(&editor), BTreeSet::from([piece(&editor, 1, 1)]));
    assert!(notice_of(&editor).1.ends_with(", кусок внутри выделен"));
    // так же справа: кусок с 3 с начинается за полмиллисекунды до конца выделения
    editor.clear_selection();
    let tail = piece(&editor, 1, 2);
    editor.select_time(secs(2.5), secs(3.0005));
    editor.split_at_time_selection();
    assert_eq!(
        spans(&editor, 1)[1..],
        [
            (secs(1.9995), secs(2.5)),
            (secs(2.5), secs(3.0)),
            (secs(3.0), secs(4.0))
        ]
    );
    assert_eq!(piece(&editor, 1, 3), tail);
    assert_eq!(selected(&editor), BTreeSet::from([piece(&editor, 1, 2)]));
}

#[test]
fn the_selected_time_is_cut_out_and_the_rest_moves_up() {
    let dir = scratch("delete-time");
    let path = dir.join("проповедь.wav");
    tone(&path, RATE, 2, 6.0);
    let (mut editor, _card) = editor();
    editor.import_files(std::slice::from_ref(&path));
    editor.apply(Action::AddMarker {
        pos: secs(4.0),
        name: "конец".into(),
    });
    let layout = |editor: &Editor| -> Vec<(Time, Time, Time)> {
        editor.project().tracks[0]
            .items
            .iter()
            .map(|item| (item.pos, item.len, item.offset))
            .collect()
    };

    // без выделения удалять нечего
    let before = editor.session().serial();
    editor.delete_time_selection();
    assert_eq!(editor.session().serial(), before);
    assert_eq!(
        notice_of(&editor),
        (
            NoticeKind::Info,
            "Выделения времени нет: протяните мышью по линейке над дорожками".into()
        )
    );

    // края выделения называют в любом порядке; они встают на сэмплы и не уходят левее нуля
    editor.select_time(secs(2.0), secs(1.0));
    assert_eq!(editor.time_selection(), Some((secs(1.0), secs(2.0))));
    editor.select_time(secs(-1.0), secs(0.5));
    assert_eq!(editor.time_selection(), Some((Time::ZERO, secs(0.5))));
    editor.select_time(secs(0.25) + Time(7), Time(1));
    assert_eq!(editor.time_selection(), Some((Time::ZERO, secs(0.25))));
    editor.select_time(secs(1.0), secs(1.0));
    assert_eq!(editor.time_selection(), None, "выделение нулевой длины снимается");

    // автокроссфейд включён с самого начала: куски на стыке заходят друг на друга на 10 мс
    assert!(editor.auto_crossfade());
    editor.set_cursor(secs(5.0));
    editor.select_time(secs(1.0), secs(2.0));
    editor.delete_time_selection();
    let half = Time::from_millis(5);
    assert_eq!(
        layout(&editor),
        vec![
            (Time::ZERO, secs(1.0) + half, Time::ZERO),
            (secs(1.0) - half, secs(4.0) + half, secs(2.0) - half)
        ]
    );
    let items = &editor.project().tracks[0].items;
    assert_eq!(
        (items[0].fade_out.len, items[1].fade_in.len),
        (Time::from_millis(10), Time::from_millis(10))
    );
    assert_eq!(
        (items[0].fade_out.shape, items[1].fade_in.shape),
        (FadeShape::EqualPower, FadeShape::EqualPower)
    );
    assert_eq!(editor.time_selection(), None, "вырезанного выделения больше нет");
    assert_eq!(editor.cursor(), secs(1.0), "курсор встал на стык");
    assert_eq!(
        editor.project().markers[0].pos,
        secs(3.0),
        "маркер правее подтянулся вместе со звуком"
    );
    assert_eq!(
        notice_of(&editor),
        (
            NoticeKind::Info,
            "Удалено 0:01.000–0:02.000 (1,00 с), всё правее подтянулось, на стыке кроссфейд 10 мс".into()
        )
    );
    assert_eq!(editor.session().undo_label(), Some("Удалить выделенную область"));
    // урок видит в журнале одно действие, вместе с кроссфейдом
    let last = editor
        .session()
        .journal()
        .iter()
        .rev()
        .find(|entry| matches!(entry.event, JournalEvent::Do { .. }))
        .map(|entry| &entry.event);
    assert!(
        matches!(last, Some(JournalEvent::Do { code, error: None, .. }) if code == "delete-range-ripple"),
        "{last:?}"
    );

    // отмена возвращает и запись, и маркер
    editor.undo();
    assert_eq!(layout(&editor), vec![(Time::ZERO, secs(6.0), Time::ZERO)]);
    assert_eq!(editor.project().markers[0].pos, secs(4.0));

    // без автокроссфейда куски встают встык
    editor.set_auto_crossfade(false);
    assert!(!editor.auto_crossfade());
    assert_eq!(
        notice_of(&editor).1,
        "Автокроссфейд выключен: после «Удалить выделенную область» куски встанут встык"
    );
    editor.select_time(secs(1.0), secs(2.0));
    editor.delete_time_selection();
    assert_eq!(
        layout(&editor),
        vec![
            (Time::ZERO, secs(1.0), Time::ZERO),
            (secs(1.0), secs(4.0), secs(2.0))
        ]
    );
    assert_eq!(
        notice_of(&editor),
        (
            NoticeKind::Info,
            "Удалено 0:01.000–0:02.000 (1,00 с), всё правее подтянулось".into()
        )
    );
    editor.set_auto_crossfade(true);
    assert_eq!(
        notice_of(&editor).1,
        "Автокроссфейд включён: стык после «Удалить выделенную область» сойдётся кроссфейдом 10 мс"
    );

    // вырезано начало: слева от стыка ничего, кроссфейду не с чем сойтись, и о нём не сказано
    editor.select_time(Time::ZERO, secs(0.5));
    editor.delete_time_selection();
    assert_eq!(
        notice_of(&editor).1,
        "Удалено 0:00.000–0:00.500 (0,50 с), всё правее подтянулось"
    );
    assert!(editor.project().tracks[0].items[0].fade_in.len.is_zero());

    // за концом проекта вырезать нечего: проект и выделение остаются как были
    editor.select_time(secs(10.0), secs(11.0));
    let before = editor.session().serial();
    editor.delete_time_selection();
    assert_eq!(editor.session().serial(), before);
    assert_eq!(editor.time_selection(), Some((secs(10.0), secs(11.0))));

    // у нового проекта выделения нет
    editor.new_project();
    assert_eq!(editor.time_selection(), None);
}

#[test]
fn selected_items_move_to_the_cursor_together() {
    let dir = scratch("move-to-cursor");
    let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
    tone(&a, RATE, 2, 2.0);
    tone(&b, RATE, 2, 2.0);
    let (mut editor, _card) = editor();
    editor.import_files(&[a, b]);
    let top = editor.project().tracks[0].items[0].id;
    let bottom = editor.project().tracks[1].items[0].id;
    editor.apply(Action::Move {
        items: vec![bottom],
        delta: secs(1.0),
        track_delta: 0,
    });
    let starts = |editor: &Editor| {
        let project = editor.project();
        (project.tracks[0].items[0].pos, project.tracks[1].items[0].pos)
    };

    // ничего не выделено: двигать нечего
    editor.clear_selection();
    editor.set_cursor(secs(2.5));
    let before = editor.session().serial();
    editor.move_to_cursor();
    assert_eq!(starts(&editor), (Time::ZERO, secs(1.0)));
    assert_eq!(editor.session().serial(), before);
    assert_eq!(
        notice_of(&editor),
        (
            NoticeKind::Info,
            "Ничего не выделено: щёлкните по элементу, который нужно переместить".into()
        )
    );

    // выделены оба: первый встаёт к курсору, второй едет за ним по своей дорожке
    editor.click_item(top, false);
    editor.click_item(bottom, true);
    editor.move_to_cursor();
    assert_eq!(starts(&editor), (secs(2.5), secs(3.5)));
    assert_eq!(
        notice_of(&editor),
        (
            NoticeKind::Info,
            "Элементы перемещены к курсору, на 0:02.500".into()
        )
    );
    assert_eq!(editor.session().undo_label(), Some("Передвинуть"));
    // урок видит в журнале обычный перенос элементов
    let last = &editor.session().journal().last().expect("запись в журнале").event;
    assert!(
        matches!(last, JournalEvent::Do { code, error: None, .. } if code == "move"),
        "{last:?}"
    );

    // уже у курсора: ни шага отмены, ни перемен
    let moved = editor.session().serial();
    editor.move_to_cursor();
    assert_eq!(editor.session().serial(), moved);
    assert_eq!(
        notice_of(&editor),
        (NoticeKind::Info, "Элементы уже начинаются на 0:02.500".into())
    );

    // как в уроке: курсор в начало проекта, и элемент встаёт туда
    editor.click_item(top, false);
    editor.go_start();
    editor.move_to_cursor();
    assert_eq!(starts(&editor), (Time::ZERO, secs(3.5)));
    assert_eq!(
        notice_of(&editor),
        (
            NoticeKind::Info,
            "Элемент перемещён к курсору, на 0:00.000".into()
        )
    );

    // каждый перенос отменяется отдельно
    editor.undo();
    assert_eq!(starts(&editor), (secs(2.5), secs(3.5)));
    editor.undo();
    assert_eq!(starts(&editor), (Time::ZERO, secs(1.0)));
}

#[test]
fn delete_removes_the_selection_with_or_without_closing_the_gap() {
    let dir = scratch("delete");
    let path = dir.join("a.wav");
    tone(&path, RATE, 2, 3.0);
    let (mut editor, _card) = editor();
    editor.import_files(&[path]);
    editor.clear_selection();
    for at in [1.0, 2.0] {
        editor.set_cursor(secs(at));
        editor.split();
    }
    let ids: Vec<_> = editor.project().tracks[0].items.iter().map(|i| i.id).collect();

    editor.delete(false);
    assert_eq!(editor.project().item_count(), 3, "без выделения удалять нечего");
    assert_eq!(notice_of(&editor).0, NoticeKind::Info);

    editor.click_item(ids[1], false);
    editor.delete(false);
    let items = &editor.project().tracks[0].items;
    assert_eq!(items.len(), 2);
    assert_eq!(items[1].pos, secs(2.0), "правая часть осталась на месте");
    assert!(editor.selection().is_empty());
    assert_eq!(notice_of(&editor).1, "Элемент удалён");

    editor.undo();
    assert_eq!(notice_of(&editor).1, "Отменено: Удалить");
    editor.click_item(ids[1], false);
    editor.delete(true);
    let items = &editor.project().tracks[0].items;
    assert_eq!(items.len(), 2);
    assert_eq!(items[1].pos, secs(1.0), "правая часть подтянута к левой");
    assert_eq!(editor.project().end(), secs(2.0));
    assert_eq!(notice_of(&editor).1, "Элемент удалён, правая часть подтянута");

    let left: Vec<_> = editor.project().tracks[0].items.iter().map(|it| it.id).collect();
    editor.click_item(left[0], false);
    editor.click_item(left[1], true);
    assert_eq!(editor.selection().len(), 2);
    editor.delete(false);
    assert_eq!(editor.project().item_count(), 0);
    assert_eq!(notice_of(&editor).1, "Удалено элементов: 2");
}

#[test]
fn the_cursor_and_markers_stand_on_the_sample_grid() {
    let dir = scratch("markers");
    let path = dir.join("a.wav");
    tone(&path, 44_100, 2, 2.0);
    let (mut editor, _card) = editor();
    editor.import_files(&[path]);

    // момент между кадрами: курсор встаёт на ближайший кадр частоты проекта
    editor.set_cursor(Time::from_secs_f64(1.000_007));
    assert_eq!(editor.cursor(), Time::from_frames(44_100, 44_100));
    editor.set_cursor(secs(-3.0));
    assert_eq!(editor.cursor(), Time::ZERO, "левее начала курсор не уходит");

    editor.set_cursor(secs(0.75));
    editor.add_marker();
    editor.set_cursor(secs(0.25));
    editor.add_marker();
    let markers = &editor.project().markers;
    assert_eq!(markers.len(), 2);
    assert_eq!(
        (markers[0].pos, markers[1].pos),
        (secs(0.25), secs(0.75)),
        "маркеры идут по порядку на ленте"
    );
    assert_eq!(notice_of(&editor).1, "Маркер на 0:00.250");
    editor.undo();
    assert_eq!(editor.project().markers.len(), 1);
}

#[test]
fn a_marker_is_named_renamed_and_removed() {
    let dir = scratch("marker-names");
    let wav = dir.join("a.wav");
    tone(&wav, RATE, 2, 2.0);
    let (mut editor, _card) = editor();
    editor.import_files(&[wav]);
    editor.set_cursor(secs(0.5));
    let start = editor.add_marker().expect("маркер встал");
    let placed = editor.project().marker(start).expect("маркер в проекте");
    assert_eq!((placed.pos, placed.name.as_str()), (secs(0.5), ""));
    editor.set_cursor(secs(1.5));
    let end = editor.add_marker().expect("маркер встал");
    assert_ne!(start, end);
    let steps = editor.session().serial();
    let name = |editor: &Editor, id: MarkerId| {
        editor
            .project()
            .marker(id)
            .expect("маркер в проекте")
            .name
            .clone()
    };

    // пробелы по краям в имя не входят
    assert!(editor.rename_marker(start, "  начало "));
    assert_eq!(name(&editor, start), "начало");
    assert_eq!(
        notice_of(&editor),
        (NoticeKind::Info, "Маркер назван «начало»".into())
    );
    assert_eq!(editor.session().undo_label(), Some("Переименовать маркер"));
    assert_eq!(editor.session().serial(), steps + 1);

    // то же имя ещё раз: ни шага отмены, ни сообщения
    editor.notify(NoticeKind::Info, "прежнее сообщение");
    assert!(!editor.rename_marker(start, "начало "));
    // и пустое имя у маркера, у которого имени нет, тоже
    assert!(!editor.rename_marker(end, "   "));
    assert_eq!(editor.session().serial(), steps + 1);
    assert_eq!(notice_of(&editor).1, "прежнее сообщение");

    // пустое имя убирает прежнее, отмена его возвращает
    assert!(editor.rename_marker(end, "конец"));
    assert!(editor.rename_marker(end, ""));
    assert_eq!(name(&editor, end), "");
    assert_eq!(notice_of(&editor).1, "Имя маркера убрано");
    editor.undo();
    assert_eq!(name(&editor, end), "конец");

    // курсор встаёт точно на маркер
    editor.set_cursor(secs(0.1));
    editor.go_to_marker(end);
    assert_eq!(editor.cursor(), secs(1.5));

    // имена записываются в файл проекта
    assert!(editor.save_as(&dir.join("имена")));
    let (mut other, _other_card) = common::editor();
    assert!(other.open_project(&dir.join(format!("имена.{}", file::EXTENSION))));
    let names: Vec<&str> = other.project().markers.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["начало", "конец"]);

    // удалённый маркер возвращается отменой вместе с именем
    editor.remove_marker(start);
    assert!(editor.project().marker(start).is_none());
    assert_eq!(notice_of(&editor), (NoticeKind::Info, "Маркер удалён".into()));
    assert_eq!(editor.session().undo_label(), Some("Удалить маркер"));
    editor.undo();
    assert_eq!(name(&editor, start), "начало");

    // маркера с таким номером нет: команды говорят об этом и ничего не меняют
    let steps = editor.session().serial();
    let missing = MarkerId(9_999);
    assert!(!editor.rename_marker(missing, "имя"));
    assert_eq!(
        notice_of(&editor),
        (NoticeKind::Error, "Маркера с номером 9999 нет".into())
    );
    editor.notify(NoticeKind::Info, "прежнее сообщение");
    editor.remove_marker(missing);
    assert_eq!(notice_of(&editor).0, NoticeKind::Error);
    editor.set_cursor(secs(0.3));
    editor.go_to_marker(missing);
    assert_eq!(editor.cursor(), secs(0.3));
    assert_eq!(editor.session().serial(), steps);
}

#[test]
fn an_item_is_named_renamed_and_its_name_removed() {
    let dir = scratch("item-names");
    let wav = dir.join("служение.wav");
    tone(&wav, RATE, 2, 2.0);
    let (mut editor, _card) = editor();
    editor.import_files(&[wav]);
    let item = editor.project().tracks[0].items[0].id;
    let name = |editor: &Editor| {
        editor
            .project()
            .item(item)
            .expect("элемент в проекте")
            .name
            .clone()
    };
    // запись приходит с именем своего файла
    assert_eq!(name(&editor), "служение");
    let steps = editor.session().serial();

    assert!(editor.rename_item(item, "  вступление "));
    assert_eq!(name(&editor), "вступление", "пробелы по краям в имя не входят");
    assert_eq!(
        notice_of(&editor),
        (NoticeKind::Info, "Элемент назван «вступление»".into())
    );
    assert_eq!(editor.session().undo_label(), Some("Переименовать элемент"));
    assert_eq!(editor.session().serial(), steps + 1);

    // то же имя ещё раз: ни шага отмены, ни сообщения
    editor.notify(NoticeKind::Info, "прежнее сообщение");
    assert!(!editor.rename_item(item, "вступление "));
    assert_eq!(editor.session().serial(), steps + 1);
    assert_eq!(notice_of(&editor).1, "прежнее сообщение");

    // пустое имя убирает прежнее, отмена его возвращает
    assert!(editor.rename_item(item, " "));
    assert_eq!(name(&editor), "");
    assert_eq!(notice_of(&editor).1, "Имя элемента убрано");
    editor.undo();
    assert_eq!(name(&editor), "вступление");

    // разрез оставляет имя обоим кускам, и каждый потом называется по-своему
    editor.set_cursor(secs(1.0));
    editor.select_all();
    editor.split();
    let pieces: Vec<_> = editor.project().tracks[0].items.iter().map(|it| it.id).collect();
    assert_eq!(pieces.len(), 2);
    assert!(editor.rename_item(pieces[1], "проповедь"));
    let names: Vec<&str> = editor.project().tracks[0]
        .items
        .iter()
        .map(|it| it.name.as_str())
        .collect();
    assert_eq!(names, ["вступление", "проповедь"]);

    // имена записываются в файл проекта
    assert!(editor.save_as(&dir.join("куски")));
    let (mut other, _other_card) = common::editor();
    assert!(other.open_project(&dir.join(format!("куски.{}", file::EXTENSION))));
    let names: Vec<&str> = other.project().tracks[0]
        .items
        .iter()
        .map(|it| it.name.as_str())
        .collect();
    assert_eq!(names, ["вступление", "проповедь"]);

    // элемента с таким номером нет: команда говорит об этом и ничего не меняет
    let steps = editor.session().serial();
    assert!(!editor.rename_item(ItemId(9_999), "имя"));
    assert_eq!(
        notice_of(&editor),
        (NoticeKind::Error, "Элемента с номером 9999 нет".into())
    );
    assert_eq!(editor.session().serial(), steps);
}

#[test]
fn snapping_is_switched_off_and_alt_turns_it_over() {
    let (mut editor, _card) = editor();
    assert!(editor.snap(), "привязка включена сразу");
    assert!(editor.snapping(false) && !editor.snapping(true));
    editor.set_snap(false);
    assert!(!editor.snap());
    assert!(
        !editor.snapping(false) && editor.snapping(true),
        "с Alt выключенная привязка действует"
    );
    assert_eq!(
        notice_of(&editor),
        (
            NoticeKind::Info,
            "Привязка выключена: ничего не прилипает; с Alt прилипает".into()
        )
    );
    editor.set_snap(true);
    assert!(editor.snapping(false));
    assert!(notice_of(&editor).1.starts_with("Привязка включена"));
}

#[test]
fn a_region_is_made_from_the_selected_time() {
    let dir = scratch("regions");
    let wav = dir.join("a.wav");
    tone(&wav, RATE, 2, 2.0);
    let (mut editor, _card) = editor();
    editor.import_files(&[wav]);
    editor.set_cursor(secs(0.1));
    let steps = editor.session().serial();

    // без выделения времени региону не на что лечь: редактор подсказывает, как его выделить
    assert_eq!(editor.add_region(), None);
    assert_eq!(
        notice_of(&editor),
        (
            NoticeKind::Info,
            "Выделения времени нет: протяните мышью по линейке, потом Shift+R".into()
        )
    );
    assert_eq!(editor.session().serial(), steps);

    editor.select_time(secs(1.25), secs(0.5));
    let region = editor.add_region().expect("регион встал");
    let made = editor.project().marker(region).expect("регион в проекте").clone();
    assert_eq!(
        (made.pos, made.end, made.name.as_str()),
        (secs(0.5), Some(secs(1.25)), "")
    );
    assert_eq!(
        notice_of(&editor),
        (
            NoticeKind::Info,
            "Регион 0:00.500–0:01.250: имя даёт двойной щелчок по нему на линейке".into()
        )
    );
    assert_eq!(editor.session().undo_label(), Some("Создать регион"));
    assert_eq!(editor.session().serial(), steps + 1);
    // выделение остаётся: его тут же слушают или вырезают. Курсор стоит, где стоял
    assert_eq!(editor.time_selection(), Some((secs(0.5), secs(1.25))));
    assert_eq!(editor.cursor(), secs(0.1));

    // имя и удаление говорят о регионе, а не о маркере
    assert!(editor.rename_marker(region, " куплет "));
    assert_eq!(notice_of(&editor).1, "Регион назван «куплет»");
    assert_eq!(editor.session().undo_label(), Some("Переименовать регион"));
    assert!(editor.rename_marker(region, ""));
    assert_eq!(notice_of(&editor).1, "Имя региона убрано");
    editor.undo();
    assert_eq!(notice_of(&editor).1, "Отменено: Переименовать регион");

    // курсор в начало и в конец региона; его время выделяется целиком
    editor.clear_time_selection();
    editor.go_to_marker(region);
    assert_eq!(editor.cursor(), secs(0.5));
    editor.go_to_region_end(region);
    assert_eq!(editor.cursor(), secs(1.25));
    editor.select_region(region);
    assert_eq!(editor.time_selection(), Some((secs(0.5), secs(1.25))));

    // у простого маркера конца нет: курсор и выделение остаются, как были
    editor.set_cursor(secs(1.75));
    let marker = editor.add_marker().expect("маркер встал");
    editor.set_cursor(secs(0.1));
    editor.clear_time_selection();
    editor.go_to_region_end(marker);
    editor.select_region(marker);
    assert_eq!(editor.cursor(), secs(0.1));
    assert_eq!(editor.time_selection(), None);
    // и номера, которого нет, тоже ничего не двигает
    editor.go_to_region_end(MarkerId(9_999));
    editor.select_region(MarkerId(9_999));
    assert_eq!(editor.cursor(), secs(0.1));
    assert_eq!(editor.time_selection(), None);

    // регион записывается в файл проекта вместе с концом
    assert!(editor.save_as(&dir.join("регион")));
    let (mut other, _other_card) = common::editor();
    assert!(other.open_project(&dir.join(format!("регион.{}", file::EXTENSION))));
    let opened = other.project().marker(region).expect("регион в открытом проекте");
    assert_eq!(
        (opened.pos, opened.end, opened.name.as_str()),
        (secs(0.5), Some(secs(1.25)), "куплет")
    );

    editor.remove_marker(region);
    assert!(editor.project().marker(region).is_none());
    assert_eq!(notice_of(&editor), (NoticeKind::Info, "Регион удалён".into()));
    assert_eq!(editor.session().undo_label(), Some("Удалить регион"));
    editor.remove_marker(marker);
    assert_eq!(notice_of(&editor), (NoticeKind::Info, "Маркер удалён".into()));
    editor.undo();
    editor.undo();
    let back = editor.project().marker(region).expect("отмена вернула регион");
    assert_eq!((back.end, back.name.as_str()), (Some(secs(1.25)), "куплет"));
}

#[test]
fn the_project_is_saved_and_opened_again() {
    let dir = scratch("save");
    let wav = dir.join("a.wav");
    tone(&wav, RATE, 2, 2.0);
    let (mut editor, _card) = editor();
    editor.import_files(&[wav]);
    editor.set_cursor(secs(1.0));
    editor.split();
    editor.add_marker();
    let track = editor.project().tracks[0].id;
    editor.set_track_mute(track, true);
    let saved = editor.project().clone();

    assert_eq!(editor.save(), Saved::NeedsPath, "у нового проекта ещё нет файла");
    // имя без расширения получает расширение проекта
    assert!(editor.save_as(&dir.join("мой проект")));
    let path = dir.join(format!("мой проект.{}", file::EXTENSION));
    assert!(path.is_file());
    assert_eq!(editor.title(), "мой проект — MixPilot Studio");
    assert!(!editor.session().is_dirty());
    assert_eq!(
        notice_of(&editor).1,
        format!("Сохранено: мой проект.{}", file::EXTENSION)
    );

    editor.set_track_solo(track, true);
    assert_eq!(editor.title(), "мой проект* — MixPilot Studio");
    assert_eq!(editor.save(), Saved::Done);
    assert!(!editor.session().is_dirty());
    let resaved = editor.project().clone();
    assert_ne!(saved, resaved);

    // другой редактор открывает тот же файл
    let (mut other, _other_card) = common::editor();
    assert!(other.open_project(&path));
    assert_eq!(*other.project(), resaved);
    assert!(!other.session().is_dirty() && !other.session().can_undo());
    assert_eq!(other.cursor(), Time::ZERO);
    assert!(other.fit_pending);
    assert_eq!(
        notice_of(&other),
        (NoticeKind::Info, "Открыт проект «мой проект»".into())
    );
    assert!(other.missing(resaved.sources[0].id).is_none());

    // новый проект начинается с чистого листа
    other.new_project();
    assert!(other.project().is_empty() && !other.session().is_dirty());
    assert_eq!(other.title(), "Новый проект — MixPilot Studio");
}

#[test]
fn a_project_whose_recording_is_gone_still_opens() {
    let dir = scratch("missing");
    let wav = dir.join("пропажа.wav");
    tone(&wav, RATE, 2, 1.0);
    let (mut editor, _card) = editor();
    editor.import_files(std::slice::from_ref(&wav));
    let path = dir.join(format!("p.{}", file::EXTENSION));
    assert!(editor.save_as(&path));
    drop(editor);
    fs::remove_file(&wav).unwrap();

    let (mut editor, _card) = common::editor();
    assert!(editor.open_project(&path));
    let (kind, text) = notice_of(&editor);
    assert_eq!(kind, NoticeKind::Warning);
    assert!(text.starts_with("Не открылись записи: пропажа.wav."), "{text}");
    let source = editor.project().sources[0].id;
    assert!(editor.missing(source).is_some());
    assert_eq!(editor.project().item_count(), 1, "элемент остался на ленте");

    // файл, которого нет вовсе, и файл с мусором — понятная ошибка, проект остаётся прежним
    assert!(!editor.open_project(&dir.join("нет такого.mixproj")));
    assert_eq!(notice_of(&editor).0, NoticeKind::Error);
    let junk = dir.join("мусор.mixproj");
    fs::write(&junk, "{").unwrap();
    assert!(!editor.open_project(&junk));
    let (_, text) = notice_of(&editor);
    assert!(
        text.starts_with("Проект «мусор.mixproj» не открылся: файл не читается как проект"),
        "{text}"
    );
    assert_eq!(editor.project().item_count(), 1);
}

#[test]
fn a_closed_project_lets_go_of_its_recordings_at_once() {
    // В Windows открытый файл нельзя ни заменить, ни убрать вместе с папкой. Поэтому запись
    // закрыта уже тогда, когда команда «новый проект» вернулась, а не чуть погодя: её не держит
    // ни поток, который строит волну, ни экспорт, ни поток сведения, ни сам редактор.
    let dir = scratch("release");
    let wav = dir.join("долгая.wav");
    tone(&wav, RATE, 2, 20.0);
    let (mut editor, mut card) = editor();
    let open_file = |editor: &mixpilot_editor::editor::Editor| {
        let source = editor.project().sources[0].id;
        Arc::downgrade(editor.file_of(source).expect("запись открыта"))
    };

    // волна ещё строится, экспорт идёт, звук играет
    editor.import_files(std::slice::from_ref(&wav));
    let file = open_file(&editor);
    editor.export_wav(&dir.join("готово.wav"));
    editor.toggle_play();
    card.play(editor.player(), 4_800);
    assert!(editor.busy() && editor.export_progress().is_some());
    assert!(file.upgrade().is_some());
    editor.new_project();
    assert!(file.upgrade().is_none(), "новый проект: прежняя запись закрыта");
    assert!(!editor.busy());
    assert!(
        !dir.join("готово.wav").exists(),
        "недописанный файл экспорта убран"
    );

    // то же, когда открывают другой проект
    editor.import_files(std::slice::from_ref(&wav));
    let project = dir.join(format!("p.{}", file::EXTENSION));
    assert!(editor.save_as(&project));
    let file = open_file(&editor);
    editor.toggle_play();
    card.play(editor.player(), 4_800);
    // правка во время звука: поток сведения держит и прежнее состояние, пока доигрывает переход
    let track = editor.project().tracks[0].id;
    editor.set_track_mute(track, true);
    assert!(editor.open_project(&project));
    assert!(
        file.upgrade().is_none(),
        "проект открыт заново: прежняя запись закрыта"
    );
    let reopened = open_file(&editor);
    assert!(
        reopened.upgrade().is_some(),
        "а запись открытого проекта читается с диска заново"
    );

    // и когда редактор закрывают
    editor.export_wav(&dir.join("готово.wav"));
    drop(editor);
    assert!(reopened.upgrade().is_none(), "редактор закрыт: запись закрыта");
    fs::remove_dir_all(&dir).expect("папку с записью можно убрать сразу");
}

#[test]
fn export_writes_the_whole_project_to_a_wav_file() {
    let dir = scratch("export");
    let wav = dir.join("a.wav");
    tone(&wav, 44_100, 1, 2.0);
    let (mut editor, _card) = editor();

    editor.export_wav(&dir.join("пусто.wav"));
    assert_eq!(
        notice_of(&editor),
        (
            NoticeKind::Warning,
            "Экспортировать нечего: на ленте нет ни одной записи".into()
        )
    );
    assert!(editor.export_progress().is_none());

    editor.import_files(std::slice::from_ref(&wav));
    // исходную запись готовым файлом не затереть
    let before = fs::metadata(&wav).unwrap().len();
    editor.export_wav(&wav);
    assert_eq!(notice_of(&editor).0, NoticeKind::Error);
    assert!(editor.export_progress().is_none());
    assert_eq!(fs::metadata(&wav).unwrap().len(), before);

    // вырезаем середину с подтягиванием: готовый файл станет короче
    editor.clear_selection();
    for at in [0.5, 1.0] {
        editor.set_cursor(secs(at));
        editor.split();
    }
    let middle = editor.project().tracks[0].items[1].id;
    editor.click_item(middle, false);
    editor.delete(true);

    editor.export_wav(&dir.join("готово"));
    assert!(editor.export_progress().is_some() && editor.busy());
    editor.export_wav(&dir.join("ещё раз.wav"));
    assert_eq!(
        notice_of(&editor),
        (NoticeKind::Warning, "Экспорт уже идёт".into())
    );
    wait(&mut editor, "конец экспорта", |e| {
        e.export_progress().is_none()
    });

    let (kind, text) = notice_of(&editor);
    assert_eq!(kind, NoticeKind::Info, "{text}");
    assert!(text.starts_with("Готово: готово.wav, 0:01.500 · "), "{text}");
    let info = WavFile::open(&dir.join("готово.wav")).unwrap().info();
    assert_eq!((info.sample_rate, info.channels, info.bits()), (44_100, 2, 24));
    assert_eq!(info.frames, 66_150);
    let exported = editor.last_export().expect("готовый файл запомнен");
    assert_eq!(exported.path, dir.join("готово.wav"));
    assert_eq!((exported.length, exported.report.frames), (secs(1.5), 66_150));
    assert!(!dir.join("ещё раз.wav").exists());
    assert!(
        !editor.session().is_dirty() || editor.session().can_undo(),
        "экспорт сам проект не меняет"
    );
}

/// Экспортировать проект и дождаться конца.
fn export(editor: &mut Editor, path: &std::path::Path) -> Exported {
    editor.export_wav(path);
    wait(editor, "конец экспорта", |e| {
        e.export_progress().is_none()
    });
    editor.last_export().expect("готовый файл запомнен").clone()
}

#[test]
fn the_exported_file_is_measured() {
    let dir = scratch("export-measure");
    // стереотон 1 кГц с пиком −20 дБFS: его громкость по EBU R 128 — −20 LUFS
    let wav = dir.join("тон.wav");
    steady_tone(&wav, RATE, 3.0, 1000.0, -20.0);
    let (mut editor, _card) = editor();
    assert!(editor.last_export().is_none());
    // запись лежит с половины секунды: в начале готового файла будет тишина
    editor.set_cursor(secs(0.5));
    editor.import_files(std::slice::from_ref(&wav));

    let done = export(&mut editor, &dir.join("ровно.wav"));
    // на 0,2 ниже −20: блоки по 400 мс, в которые попало начало тона, заполнены им не целиком
    assert_eq!(
        notice_of(&editor),
        (
            NoticeKind::Info,
            "Готово: ровно.wav, 0:03.500 · −20,2 LUFS · пик −20,0 dBTP".into()
        )
    );
    assert_eq!((done.path, done.length), (dir.join("ровно.wav"), secs(3.5)));
    assert_eq!(editor.export_count(), 1);
    // измерен сам файл: 24 бита, прочитанные с диска
    let m = done.measure.expect("файл измерен");
    assert_eq!((m.sample_rate, m.channels, m.frames), (RATE, 2, 168_000));
    assert!((m.lufs_integrated + 20.2).abs() < 0.05, "{}", m.lufs_integrated);
    assert!(
        (m.lufs_momentary_max + 20.0).abs() < 0.05,
        "{}",
        m.lufs_momentary_max
    );
    assert!((m.true_peak_db + 20.0).abs() < 0.05, "{}", m.true_peak_db);
    assert!((m.leading_silence - 0.5).abs() < 0.011, "{}", m.leading_silence);
    assert_eq!((m.trailing_silence, m.clip_runs, m.clicks), (0.0, 0, 0));

    // вырезаем кусок так, чтобы на стыке волна рвалась: левая часть кончается у нуля, правая
    // начинается с вершины (четверть периода тона — 12 кадров)
    editor.clear_selection();
    for at in [secs(1.5), secs(1.6) + Time::from_frames(12, RATE)] {
        editor.set_cursor(at);
        editor.split();
    }
    let items = &editor.project().tracks[0].items;
    let (left, middle) = (items[0].id, items[1].id);
    editor.click_item(middle, false);
    editor.delete(true);
    let right = editor.project().tracks[0].items[1].id;
    let done = export(&mut editor, &dir.join("стык.wav"));
    let (kind, text) = notice_of(&editor);
    assert!(
        kind == NoticeKind::Info && text.ends_with(" · щелчков: 1"),
        "{text}"
    );
    let m = done.measure.expect("файл измерен");
    assert_eq!(m.clicks, 1, "{:?}", m.click_times);
    assert!((m.click_times[0] - 1.5).abs() < 0.001, "{:?}", m.click_times);

    // с фейдами по 10 мс на стыке щелчка нет
    for action in [
        Action::SetFadeOut {
            item: left,
            len: Time::from_millis(10),
            shape: FadeShape::Linear,
        },
        Action::SetFadeIn {
            item: right,
            len: Time::from_millis(10),
            shape: FadeShape::Linear,
        },
    ] {
        assert!(editor.apply(action).is_some());
    }
    let done = export(&mut editor, &dir.join("фейды.wav"));
    assert_eq!(done.measure.expect("файл измерен").clicks, 0);
    assert_eq!(notice_of(&editor).0, NoticeKind::Info);

    // громкость дорожки +21 дБ: тон выходит за полную шкалу, и в файле он срезан
    let track = editor.project().tracks[0].id;
    assert!(editor
        .apply(Action::SetTrackGain { track, gain_db: 21.0 })
        .is_some());
    let done = export(&mut editor, &dir.join("громко.wav"));
    let (kind, text) = notice_of(&editor);
    assert_eq!(kind, NoticeKind::Warning, "{text}");
    assert!(
        text.starts_with("Готово: громко.wav, ") && text.contains("Пик +1,0 дБ: звук громче полной шкалы"),
        "{text}"
    );
    assert!(done.report.over > 0);
    let m = done.measure.expect("файл измерен");
    assert!(m.clip_runs > 0 && m.sample_peak_db.abs() < 0.001, "{m:?}");
    assert_eq!(editor.export_count(), 4);

    // готовый файл относится к своему проекту
    editor.new_project();
    assert!(editor.last_export().is_none());
}

#[test]
fn cancelling_keeps_a_file_that_is_already_written() {
    let dir = scratch("export-cancel");
    let wav = dir.join("долгая.wav");
    tone(&wav, RATE, 2, 20.0);
    let (mut editor, _card) = editor();
    editor.import_files(std::slice::from_ref(&wav));

    // отмена, пока файл пишется: файла нет
    let early = dir.join("рано.wav");
    editor.export_wav(&early);
    assert_eq!(editor.export_stage(), Some(ExportStage::Writing));
    assert!(editor.export_progress().is_some_and(|p| p < 0.5));
    editor.cancel_export();
    assert_eq!(notice_of(&editor), (NoticeKind::Info, "Экспорт отменён".into()));
    assert!(!early.exists() && editor.last_export().is_none());
    assert_eq!((editor.export_stage(), editor.export_count()), (None, 0));

    // отмена, пока записанный файл измеряется: файл остаётся, только без измерения. Измерение
    // может кончиться раньше, чем тест успеет его прервать; тогда попытка повторяется
    for attempt in 0..5 {
        let path = dir.join(format!("поздно {attempt}.wav"));
        editor.export_wav(&path);
        wait(&mut editor, "запись файла", |e| {
            e.export_stage() != Some(ExportStage::Writing)
        });
        if editor.export_stage().is_none() {
            continue;
        }
        assert!(editor.export_progress().is_some_and(|p| p >= 0.5));
        editor.cancel_export();
        let exported = editor.last_export().expect("готовый файл запомнен");
        if exported.measure.is_ok() {
            continue;
        }
        assert_eq!(exported.path, path);
        assert_eq!(exported.measure, Err("измерение прервано".to_string()));
        assert_eq!(WavFile::open(&path).unwrap().info().frames, 20 * RATE as u64);
        let (kind, text) = notice_of(&editor);
        assert_eq!(kind, NoticeKind::Info, "{text}");
        assert!(
            text.starts_with(&format!("Готово: поздно {attempt}.wav, 0:20.000, пик "))
                && text.ends_with(" дБ. Измерение прервано."),
            "{text}"
        );
        assert!(editor.export_progress().is_none() && editor.export_stage().is_none());
        return;
    }
    panic!("измерение пять раз кончилось раньше, чем его успели прервать");
}

#[test]
fn sound_starts_stops_and_remembers_where_it_was() {
    let dir = scratch("transport");
    let wav = dir.join("a.wav");
    tone(&wav, RATE, 2, 2.0);
    let (mut editor, mut card) = editor();
    editor.import_files(&[wav]);
    assert_eq!(editor.playhead(), None);

    editor.toggle_play();
    assert!(editor.playing() && editor.busy());
    assert_eq!(card.play(editor.player(), 24_000), 24_000);
    assert_eq!(editor.playhead(), Some(secs(0.5)));
    assert_eq!(editor.now(), secs(0.5));
    assert_eq!(editor.cursor(), Time::ZERO, "пока звук идёт, курсор стоит");

    // стоп: курсор остаётся там, где звук прервался, и следующий пуск продолжает оттуда
    editor.toggle_play();
    assert!(!editor.playing());
    assert_eq!(editor.cursor(), secs(0.5));
    editor.toggle_play();
    card.play(editor.player(), 4_800);
    assert_eq!(editor.playhead(), Some(secs(0.6)));

    // щелчок по ленте во время звука: звук перескакивает
    editor.set_cursor(secs(1.0));
    assert!(editor.playing());
    card.play(editor.player(), 480);
    assert_eq!(editor.playhead(), Some(secs(1.01)));

    // стоп с возвратом: курсор там, откуда начали слушать в последний раз
    card.play(editor.player(), 9_600);
    editor.stop_and_return();
    assert!(!editor.playing());
    assert_eq!(editor.cursor(), secs(1.0));
    editor.stop_and_return();
    assert_eq!(editor.cursor(), secs(1.0), "без звука команда ничего не делает");

    assert_eq!(editor.player().state().underruns, 0);
}

#[test]
fn sound_stops_by_itself_at_the_end_of_the_project() {
    let dir = scratch("transport-end");
    let wav = dir.join("a.wav");
    tone(&wav, RATE, 2, 1.0);
    let (mut editor, mut card) = editor();
    editor.import_files(&[wav]);
    editor.set_cursor(secs(0.5));

    editor.toggle_play();
    let played = card.play(editor.player(), 10 * RATE as usize);
    assert!(
        (24_000..24_000 + 2048).contains(&played),
        "звук кончился вместе с проектом: {played}"
    );
    editor.tick();
    assert!(!editor.playing(), "редактор сам остановил звук");
    assert_eq!(editor.cursor(), secs(1.0));

    // пуск у конца проекта начинает с начала
    editor.toggle_play();
    assert!(editor.playing());
    card.play(editor.player(), 480);
    assert_eq!(editor.playhead(), Some(secs(0.01)));
    editor.toggle_play();

    // «в конец» и «в начало» двигают курсор
    editor.go_end();
    assert_eq!(editor.cursor(), secs(1.0));
    editor.go_start();
    assert_eq!(editor.cursor(), Time::ZERO);
}

#[test]
fn split_and_marker_follow_the_sound_while_it_plays() {
    let dir = scratch("live-edit");
    let wav = dir.join("a.wav");
    tone(&wav, RATE, 2, 2.0);
    let (mut editor, mut card) = editor();
    editor.import_files(&[wav]);
    editor.clear_selection();

    editor.toggle_play();
    card.play(editor.player(), 36_000);
    editor.split();
    editor.add_marker();
    assert!(editor.playing(), "правки звук не прерывают");
    let project = editor.project();
    assert_eq!(project.tracks[0].items[1].pos, secs(0.75));
    assert_eq!(project.markers[0].pos, secs(0.75));
    // и элемент встаёт туда, где звучит, а не туда, откуда пустили
    let left = project.tracks[0].items[0].id;
    editor.click_item(left, false);
    editor.move_to_cursor();
    let project = editor.project();
    assert_eq!(project.item(left).map(|item| item.pos), Some(secs(0.75)));
    editor.undo();

    // звук идёт дальше с того же места, без перескока
    card.play(editor.player(), 480);
    assert_eq!(editor.playhead(), Some(secs(0.76)));
    assert_eq!(editor.player().state().underruns, 0);
}

#[test]
fn an_unfinished_gesture_is_shown_but_not_recorded() {
    let dir = scratch("preview");
    let wav = dir.join("a.wav");
    tone(&wav, RATE, 2, 1.0);
    let (mut editor, _card) = editor();
    editor.import_files(&[wav]);
    let track = editor.project().tracks[0].id;
    let steps = editor.session().serial();

    // ручку громкости тянут: на экране и в звуке уже новое значение, в истории ещё старое
    for gain_db in [-1.0, -2.5, -6.0] {
        editor.preview(&Action::SetTrackGain { track, gain_db });
    }
    assert_eq!(editor.shown().tracks[0].gain_db, -6.0);
    assert_eq!(editor.shown_snapshot().tracks[0].gain_db, -6.0);
    assert_eq!(editor.project().tracks[0].gain_db, 0.0);
    assert_eq!(editor.session().serial(), steps);

    // жест вернулся в исходное положение: показывать нечего
    editor.preview(&Action::SetTrackGain { track, gain_db: 0.0 });
    assert_eq!(editor.shown().tracks[0].gain_db, 0.0);

    // жест брошен
    editor.preview(&Action::SetTrackGain { track, gain_db: -3.0 });
    editor.end_preview();
    assert_eq!(editor.shown().tracks[0].gain_db, 0.0);

    // жест закончен: в истории один шаг, сколько бы ручку ни двигали
    editor.preview(&Action::SetTrackGain { track, gain_db: -4.0 });
    editor.apply(Action::SetTrackGain { track, gain_db: -4.5 });
    assert_eq!(editor.project().tracks[0].gain_db, -4.5);
    assert_eq!(editor.shown().tracks[0].gain_db, -4.5);
    assert_eq!(editor.session().undo_label(), Some("Громкость дорожки"));
    editor.undo();
    assert_eq!(editor.project().tracks[0].gain_db, 0.0);
    assert_eq!(editor.session().undo_label(), Some("Импорт записи"));
}

#[test]
fn a_command_that_cannot_be_done_explains_itself() {
    let dir = scratch("errors");
    let wav = dir.join("a.wav");
    tone(&wav, RATE, 2, 1.0);
    let (mut editor, _card) = editor();
    editor.import_files(&[wav]);
    let track = editor.project().tracks[0].id;
    let steps = editor.session().serial();

    // то же значение ещё раз: не ошибка, а спокойное сообщение, и в истории ничего нового
    assert!(editor
        .apply(Action::SetTrackMute { track, mute: false })
        .is_none());
    assert_eq!(notice_of(&editor).0, NoticeKind::Info);
    assert_eq!(editor.session().serial(), steps);

    // того, к чему обращаются, нет
    assert!(editor
        .apply(Action::SetTrackMute {
            track: mixpilot_editor_core::TrackId(999),
            mute: true
        })
        .is_none());
    assert_eq!(
        notice_of(&editor),
        (NoticeKind::Error, "Дорожки с номером 999 нет".into())
    );

    editor.undo();
    editor.undo();
    assert_eq!(notice_of(&editor).1, "Отменять нечего");
    editor.redo();
    editor.redo();
    assert_eq!(notice_of(&editor).1, "Возвращать нечего");
}

#[test]
fn zoom_keeps_the_cursor_in_place() {
    let dir = scratch("zoom");
    let wav = dir.join("a.wav");
    tone(&wav, RATE, 2, 10.0);
    let (mut editor, _card) = editor();
    editor.import_files(&[wav]);
    editor.lane_width = 1000.0;
    editor.zoom_fit();
    assert!(!editor.fit_pending);
    // проект виден целиком, с небольшим запасом справа
    let end = editor.view.x_of(secs(10.0));
    assert!((900.0..=1000.0).contains(&end), "{end}");
    assert_eq!(editor.view.left, 0.0);

    editor.set_cursor(secs(4.0));
    let before = editor.view.x_of(editor.cursor());
    editor.zoom(1.5);
    editor.zoom(1.5);
    let after = editor.view.x_of(editor.cursor());
    assert!(
        (before - after).abs() < 1e-6,
        "курсор остался под той же точкой экрана"
    );

    editor.go_end();
    let x = editor.view.x_of(editor.cursor());
    assert!((0.0..=1000.0).contains(&x), "конец проекта виден: {x}");
    editor.go_start();
    assert_eq!(editor.view.left, 0.0);
}

#[test]
fn repeat_goes_round_the_selected_time_or_the_whole_project() {
    let dir = scratch("repeat");
    let wav = dir.join("a.wav");
    tone(&wav, RATE, 2, 2.0);
    let (mut editor, mut card) = editor();
    editor.import_files(&[wav]);
    let steps = editor.session().serial();
    assert!(!editor.repeat());
    assert_eq!(editor.loop_range(), None);

    // без выделения по кругу идёт весь проект
    editor.set_repeat(true);
    assert_eq!(
        notice_of(&editor),
        (
            NoticeKind::Info,
            "Повтор включён: звук идёт по кругу по всему проекту, а если выделить время — по нему".into()
        )
    );
    assert_eq!(editor.player().loop_range(), Some((Time::ZERO, secs(2.0))));

    // выделили время: по кругу идёт оно, и плеер узнаёт об этом с ближайшим кадром
    editor.select_time(secs(0.5), secs(1.0));
    editor.tick();
    assert_eq!(editor.loop_range(), Some((secs(0.5), secs(1.0))));
    assert_eq!(editor.player().loop_range(), Some((secs(0.5), secs(1.0))));
    editor.set_cursor(secs(0.5));
    editor.toggle_play();
    // три четверти секунды звука: круг в полсекунды пройден, звук идёт дальше внутри выделения
    assert_eq!(card.play(editor.player(), 36_000), 36_000);
    editor.tick();
    let at = editor.playhead().expect("звук идёт");
    assert!((secs(0.5)..=secs(1.0)).contains(&at), "{} с", at.as_secs_f64());

    // повтор не правка проекта: шагов отмены нет, а урок видит заметку в журнале
    assert_eq!(editor.session().serial(), steps);
    assert!(editor
        .session()
        .journal()
        .iter()
        .any(|entry| matches!(&entry.event, JournalEvent::Note { code } if code == "repeat")));

    // повтор выключили: звук доигрывает до конца проекта и останавливается там
    editor.set_repeat(false);
    assert_eq!(notice_of(&editor).1, "Повтор выключен");
    assert_eq!(editor.player().loop_range(), None);
    card.play(editor.player(), 2 * RATE as usize);
    wait(&mut editor, "звук кончился", |editor| {
        !editor.playing()
    });
    assert_eq!(editor.cursor(), secs(2.0));
}

#[test]
fn the_cursor_goes_to_the_typed_time() {
    let dir = scratch("typed-time");
    let wav = dir.join("a.wav");
    tone(&wav, RATE, 1, 2.0);
    let (mut editor, _card) = editor();
    editor.import_files(&[wav]);
    assert!(editor.go_to_typed("0:01,5"));
    assert_eq!(editor.cursor(), secs(1.5));
    assert_eq!(
        notice_of(&editor),
        (NoticeKind::Info, "Курсор на 0:01.500".into())
    );
    // правее конца проекта курсор тоже встаёт, и лента показывает его
    assert!(editor.go_to_typed("12:34"));
    assert_eq!(editor.cursor(), secs(754.0));
    let x = editor.view.x_of(secs(754.0));
    assert!((0.0..=editor.lane_width).contains(&x), "x = {x}");
    // непонятное время курсор не двигает, а редактор подсказывает, как набирать
    assert!(!editor.go_to_typed(" 12:75 "));
    assert_eq!(editor.cursor(), secs(754.0));
    assert_eq!(
        notice_of(&editor),
        (
            NoticeKind::Warning,
            "Время «12:75» не понято: наберите минуты и секунды через двоеточие (12:34) или секунды \
             числом (754)"
                .into()
        )
    );
}

#[test]
fn the_master_is_heard_at_once() {
    let dir = scratch("master-heard");
    let wav = dir.join("a.wav");
    // ровный тон: пик в любом куске записи один и тот же, −6 дБFS
    steady_tone(&wav, RATE, 3.0, 1000.0, -6.0);
    let (mut editor, mut card) = editor();
    editor.import_files(&[wav]);
    editor.toggle_play();
    card.play(editor.player(), 4_800);
    let full = card.peak;
    assert!((full - 0.501).abs() < 0.001, "{full}");

    // мастер на −6 дБ: вдвое тише, и слышно это сразу, без стопа
    editor.set_master_gain(-6.0);
    card.play(editor.player(), 12_000);
    card.play(editor.player(), 4_800);
    assert!((card.peak / full - 0.501).abs() < 0.01, "{} из {full}", card.peak);

    // заглушённый мастер молчит, а дорожка при этом не заглушена
    editor.set_master_mute(true);
    card.play(editor.player(), 12_000);
    card.play(editor.player(), 4_800);
    assert_eq!(card.peak, 0.0);
    assert!(!editor.project().tracks[0].mute);
    assert!(editor.playing(), "звук идёт, просто его не слышно");
}
