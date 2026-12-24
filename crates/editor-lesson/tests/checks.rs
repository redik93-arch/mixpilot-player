//! Проверки: что редактор говорит про проект и про готовый файл.

mod common;

use common::{check, measure, rendered, secs, Desk};
use mixpilot_editor_core::{
    Action, Band, BandKind, ChainOf, Channels, EffectId, EffectType, FadeShape, NoiseProfile, Time,
};
use mixpilot_editor_lesson::checks::{describe_target, evaluate, ActionDone, RenderOutcome, Seen};
use std::path::PathBuf;

fn yes(value: &str) -> (Option<bool>, String) {
    (Some(true), value.to_string())
}

fn no(value: &str) -> (Option<bool>, String) {
    (Some(false), value.to_string())
}

fn unknown(value: &str) -> (Option<bool>, String) {
    (None, value.to_string())
}

/// Запись разрезана на три куска: 0–10, 10–25 и 25–60 секунд, средний вырезан с подтягиванием.
fn cut_desk() -> Desk {
    let (mut desk, item) = Desk::with_talk();
    let right = desk.apply(Action::Split {
        items: vec![item],
        at: secs(10.0),
    });
    desk.apply(Action::Split {
        items: right.items.clone(),
        at: secs(25.0),
    });
    let middle = desk.items(0)[1];
    desk.apply(Action::Delete {
        items: vec![middle],
        ripple: true,
    });
    desk
}

#[test]
fn items_are_counted_and_measured() {
    let (mut desk, item) = Desk::with_talk();
    assert_eq!(desk.see("type: item, track: 1, prop: count, equals: 1"), yes("1"));
    assert_eq!(desk.see("type: item, track: 1, prop: count, min: 2"), no("1"));
    assert_eq!(
        desk.see("type: item, track: 1, prop: length, min: 59, max: 61"),
        yes("60,00 с")
    );
    assert_eq!(
        desk.see("type: item, track: 1, prop: start, max: 0.01"),
        yes("0:00,0")
    );
    assert_eq!(
        desk.see("type: item, track: 1, prop: end, near: 60, tolerance: 0.5"),
        yes("1:00,0")
    );
    // условия нет: проверка только показывает значение
    assert_eq!(desk.see("type: item, track: 1, prop: fadeIn"), yes("0 мс"));

    desk.apply(Action::TrimStart { item, to: secs(1.5) });
    desk.apply(Action::TrimEnd {
        item,
        to: secs(48.25),
    });
    desk.apply(Action::SetFadeIn {
        item,
        len: Time::from_millis(12),
        shape: FadeShape::Linear,
    });
    desk.apply(Action::SetFadeOut {
        item,
        len: secs(2.0),
        shape: FadeShape::Linear,
    });
    desk.apply(Action::SetItemGain { item, gain_db: -3.5 });
    assert_eq!(
        desk.see("type: item, track: 1, item: first, prop: srcStart, min: 1"),
        yes("0:01,5")
    );
    assert_eq!(
        desk.see("type: item, track: 1, item: last, prop: srcEnd, max: 48"),
        no("0:48,3")
    );
    assert_eq!(
        desk.see("type: item, track: 1, item: 1, prop: start, max: 0.01"),
        no("0:01,5")
    );
    let fade = desk.verdict("type: item, track: 1, prop: fadeIn, min: 0.05, max: 1");
    assert_eq!(
        (fade.ok, fade.value.as_str(), fade.detail.as_str()),
        (Some(false), "12 мс", "от 50 мс до 1,00 с")
    );
    assert_eq!(
        desk.see("type: item, track: 1, prop: fadeOut, min: 0.05"),
        yes("2,00 с")
    );
    assert_eq!(
        desk.see("type: item, track: 1, prop: vol, max: 0"),
        yes("−3,5 дБ")
    );
    assert_eq!(desk.see("type: item, track: 1, prop: takes, equals: 1"), yes("1"));
    assert_eq!(desk.see("type: item, track: 1, prop: rate, equals: 1"), yes("1"));

    // чего нет
    assert_eq!(
        desk.see("type: item, track: 1, item: 2, prop: start, max: 1"),
        no("нет такого элемента")
    );
    let missing = desk.verdict("type: item, track: 3, prop: count, equals: 1");
    assert_eq!((missing.ok, missing.value.as_str()), (Some(false), "нет дорожки"));
    assert_eq!(missing.detail, "дорожка 3 не найдена в проекте");
    assert_eq!(
        desk.verdict("type: item, track: Хор, prop: count").detail,
        "дорожка «Хор» не найдена в проекте"
    );
    desk.apply(Action::Delete {
        items: vec![item],
        ripple: false,
    });
    assert_eq!(
        desk.see("type: item, track: 1, prop: fadeIn, min: 0.05"),
        no("на дорожке нет элементов")
    );
    assert_eq!(desk.see("type: item, track: 1, prop: count, equals: 0"), yes("0"));
}

#[test]
fn several_items_show_the_ones_out_of_line() {
    let mut desk = cut_desk();
    assert_eq!(desk.see("type: item, track: 1, prop: count, equals: 2"), yes("2"));
    assert_eq!(
        desk.see("type: item, track: 1, prop: length, min: 5"),
        yes("все 2 в норме")
    );
    assert_eq!(
        desk.see("type: item, track: 1, prop: length, min: 20"),
        no("не в норме: элемент 1 10,00 с")
    );
    // по одному: первый, последний, по номеру
    assert_eq!(
        desk.see("type: item, track: 1, item: first, prop: length, min: 20"),
        no("10,00 с")
    );
    assert_eq!(
        desk.see("type: item, track: 1, item: last, prop: length, min: 20"),
        yes("35,00 с")
    );
    assert_eq!(
        desk.see("type: item, track: 1, item: 2, prop: srcStart, near: 25, tolerance: 0.1"),
        yes("0:25,0")
    );
    assert_eq!(
        desk.see("type: item, track: 1, item: 2, prop: start, near: 10, tolerance: 0.1"),
        yes("0:10,0")
    );

    // имя элемента и имя файла записи
    let second = desk.items(0)[1];
    desk.apply(Action::RenameItem {
        item: second,
        name: "Проповедь".into(),
    });
    assert_eq!(
        desk.see("type: item, track: 1, item: 2, prop: name, equals: проповедь"),
        yes("Проповедь")
    );
    assert_eq!(
        desk.see("type: item, track: 1, item: 1, prop: name, equals: проповедь"),
        no("talk")
    );
    assert_eq!(
        desk.see(r"type: item, track: 1, prop: file, matches: 'TALK\.wav$'"),
        yes("talk.wav · talk.wav")
    );
    assert_eq!(
        desk.see(r"type: item, track: 1, prop: file, matches: '\.mp3$'"),
        no("talk.wav · talk.wav")
    );
    assert_eq!(
        desk.verdict(r"type: item, track: 1, prop: file, matches: 'talk\.wav$'")
            .detail,
        "по образцу «talk.wav»"
    );

    // заглушённый элемент
    assert_eq!(
        desk.see("type: item, track: 1, prop: mute, equals: false"),
        yes("нет · нет")
    );
    desk.apply(Action::SetItemMute {
        item: second,
        mute: true,
    });
    assert_eq!(
        desk.see("type: item, track: 1, prop: mute, equals: false"),
        no("нет · да")
    );
    assert_eq!(desk.see("type: item, track: 1, item: 2, prop: mute"), yes("да"));
}

#[test]
fn items_are_compared_with_the_teachers() {
    let (mut desk, item) = Desk::with_talk();
    desk.apply(Action::TrimStart { item, to: secs(2.0) });
    desk.apply(Action::TrimEnd { item, to: secs(50.0) });
    // решения ещё нет: сказать нельзя, и ученику написано почему
    let verdict =
        desk.verdict("type: item, track: 1, item: first, prop: srcStart, near: ref, tolerance: 0.3");
    assert_eq!((verdict.ok, verdict.value.as_str()), (None, "0:02,0"));
    assert!(
        verdict.detail.starts_with("нет решения преподавателя"),
        "{}",
        verdict.detail
    );

    desk.keep_as_reference();
    desk.apply(Action::TrimStart { item, to: secs(2.2) });
    let verdict =
        desk.verdict("type: item, track: 1, item: first, prop: srcStart, near: ref, tolerance: 0.3");
    assert_eq!((verdict.ok, verdict.value.as_str()), (Some(true), "0:02,2"));
    assert_eq!(verdict.detail, "±300 мс от решения преподавателя (0:02,0)");
    desk.apply(Action::TrimStart { item, to: secs(2.5) });
    assert_eq!(
        desk.see("type: item, track: 1, item: first, prop: srcStart, near: ref, tolerance: 0.3"),
        no("0:02,5")
    );
    assert_eq!(
        desk.see("type: item, track: 1, item: last, prop: srcEnd, near: ref, tolerance: 0.3"),
        yes("0:50,0")
    );
    assert_eq!(
        desk.see("type: item, track: 1, prop: count, near: ref, tolerance: 0.5"),
        yes("1")
    );

    // у ученика элементов больше, чем у преподавателя: для лишнего сравнить не с чем
    let right = desk.apply(Action::Split {
        items: vec![item],
        at: secs(20.0),
    });
    assert_eq!(right.items.len(), 1);
    let verdict = desk.verdict("type: item, track: 1, prop: srcStart, near: ref, tolerance: 0.3");
    assert_eq!(verdict.ok, None);
    assert_eq!(
        desk.see("type: item, track: 1, prop: count, near: ref, tolerance: 0.5"),
        no("2")
    );
}

#[test]
fn joins_have_gaps_and_overlaps() {
    let (mut desk, item) = Desk::with_talk();
    // один элемент: стыков нет, и это не ошибка
    assert_eq!(
        desk.see("type: gap, track: 1, max: 0.05"),
        yes("один элемент: стыков нет")
    );
    let right = desk.apply(Action::Split {
        items: vec![item],
        at: secs(10.0),
    });
    assert_eq!(desk.see("type: gap, track: 1, max: 0.05"), yes("0 мс"));
    assert_eq!(desk.see("type: overlap, track: 1, max: 0"), yes("0 мс"));
    // правый кусок отъехал на полсекунды: дыра
    desk.apply(Action::Move {
        items: right.items.clone(),
        delta: secs(0.5),
        track_delta: 0,
    });
    assert_eq!(desk.see("type: gap, track: 1, max: 0.05"), no("500 мс"));
    assert_eq!(desk.see("type: overlap, track: 1, max: 0"), yes("0 мс"));
    // а теперь наехал на левый на секунду
    desk.apply(Action::Move {
        items: right.items,
        delta: secs(-1.5),
        track_delta: 0,
    });
    assert_eq!(desk.see("type: gap, track: 1, min: 0, max: 0.05"), no("−1,00 с"));
    assert_eq!(desk.see("type: overlap, track: 1, max: 0"), no("1,00 с"));
    assert_eq!(
        desk.see("type: overlap, track: 1, min: 0.5, max: 2"),
        yes("1,00 с")
    );

    let mut three = cut_desk();
    let last = three.items(0)[1];
    let tail = three.apply(Action::Split {
        items: vec![last],
        at: secs(30.0),
    });
    three.apply(Action::Move {
        items: tail.items,
        delta: secs(2.0),
        track_delta: 0,
    });
    assert_eq!(
        three.see("type: gap, track: 1, max: 0.05"),
        no("не в норме: стык 2 2,00 с")
    );
    assert_eq!(three.see("type: gap, track: 2, max: 0.05"), no("нет дорожки"));

    let mut empty = Desk::new();
    empty.apply(Action::AddTrack {
        name: String::new(),
        index: None,
    });
    assert_eq!(empty.see("type: gap, track: 1, max: 0.05"), yes("нет элементов"));
}

#[test]
fn markers_and_regions_are_found_by_name() {
    let (mut desk, _) = Desk::with_talk();
    let missing = desk.verdict("type: marker, name: начало");
    assert_eq!(
        (missing.ok, missing.value.as_str(), missing.detail.as_str()),
        (Some(false), "нет", "нужен маркер «начало»")
    );
    assert_eq!(
        desk.see("type: marker, name: начало, prop: pos, near: 1.5, tolerance: 0.5"),
        no("нет")
    );
    assert_eq!(desk.see("type: marker, max: 4"), yes("0"));

    desk.apply(Action::AddMarker {
        pos: secs(1.7),
        name: " Начало ".into(),
    });
    desk.apply(Action::AddMarker {
        pos: secs(48.0),
        name: "конец".into(),
    });
    desk.apply(Action::AddRegion {
        from: secs(5.0),
        to: secs(12.5),
        name: "Вступление".into(),
    });
    // имя сравнивается без различия букв; пробелы по краям редактор убирает сам, когда маркер называют
    assert_eq!(
        desk.see("type: marker, name: начало"),
        yes("маркер «Начало» 0:01,7")
    );
    assert_eq!(
        desk.see("type: marker, name: ' НАЧАЛО '"),
        yes("маркер «Начало» 0:01,7")
    );
    assert_eq!(
        desk.see("type: marker, name: начало, prop: pos, near: 1.5, tolerance: 0.5"),
        yes("0:01,7")
    );
    assert_eq!(
        desk.see("type: marker, name: конец, prop: pos, near: 40, tolerance: 0.5"),
        no("0:48,0")
    );
    assert_eq!(desk.see("type: marker, equals: 2"), yes("2"));
    assert_eq!(
        desk.see("type: marker, name: конец, prop: count, equals: 1"),
        yes("1")
    );
    // маркер, которого быть не должно
    let absent = desk.verdict("type: marker, name: конец, equals: false");
    assert_eq!(
        (absent.ok, absent.detail.as_str()),
        (Some(false), "маркера «конец» быть не должно")
    );
    assert_eq!(
        desk.see("type: marker, name: середина, equals: false"),
        yes("нет")
    );
    // у маркера нет конца и длины
    assert_eq!(desk.see("type: marker, name: конец, prop: end, min: 1"), no("—"));

    // регион — не маркер, маркер — не регион
    assert_eq!(desk.see("type: marker, name: вступление"), no("нет"));
    assert_eq!(desk.see("type: region, name: начало"), no("нет"));
    assert_eq!(
        desk.verdict("type: region, name: начало").detail,
        "нужен регион «начало»"
    );
    assert_eq!(
        desk.see("type: region, name: вступление"),
        yes("регион «Вступление» 0:05,0–0:12,5")
    );
    assert_eq!(
        desk.see("type: region, name: вступление, prop: length, min: 2"),
        yes("7,50 с")
    );
    assert_eq!(
        desk.see("type: region, name: вступление, prop: end, max: 12"),
        no("0:12,5")
    );
    assert_eq!(desk.see("type: region, equals: 1"), yes("1"));
    assert_eq!(
        desk.verdict("type: region, name: вступление, equals: false")
            .detail,
        "региона «вступление» быть не должно"
    );

    // рядом с маркером преподавателя
    desk.keep_as_reference();
    let marker = desk.project().markers[0].id;
    desk.apply(Action::MoveMarker {
        marker,
        pos: secs(2.4),
    });
    let verdict = desk.verdict("type: marker, name: начало, prop: pos, near: ref, tolerance: 0.5");
    assert_eq!((verdict.ok, verdict.value.as_str()), (Some(false), "0:02,4"));
    assert_eq!(verdict.detail, "±500 мс от решения преподавателя (0:01,7)");
    assert_eq!(desk.see("type: marker, near: ref, tolerance: 0.5"), yes("2"));
}

#[test]
fn tracks_show_their_knobs() {
    let (mut desk, _) = Desk::with_talk();
    desk.import("/lessons/media/music.wav", 30.0, None);
    let (first, second) = (desk.track(0), desk.track(1));
    desk.apply(Action::RenameTrack {
        track: first,
        name: "Речь".into(),
    });
    assert_eq!(desk.see("type: track, prop: count, equals: 2"), yes("2"));
    assert_eq!(
        desk.see("type: track, track: 2, prop: exists"),
        yes(&format!("есть: 2. {}", desk.project().tracks[1].name))
    );
    assert_eq!(
        desk.see("type: track, track: речь, prop: exists"),
        yes("есть: 1. Речь")
    );
    let absent = desk.verdict("type: track, track: 3, prop: exists");
    assert_eq!(
        (absent.ok, absent.value.as_str(), absent.detail.as_str()),
        (Some(false), "нет", "нужна дорожка 3")
    );
    assert_eq!(
        desk.verdict("type: track, track: 2, prop: exists, equals: false")
            .detail,
        "дорожки 2 быть не должно"
    );
    assert_eq!(
        desk.see("type: track, track: 3, prop: exists, equals: false"),
        yes("нет")
    );
    assert_eq!(
        desk.see("type: track, track: 1, prop: name, equals: речь"),
        yes("Речь")
    );
    assert_eq!(
        desk.see("type: track, track: 1, prop: name, matches: '^муз'"),
        no("Речь")
    );
    assert_eq!(
        desk.see("type: track, track: 1, prop: items, equals: 1"),
        yes("1")
    );
    assert_eq!(
        desk.see("type: track, track: 5, prop: vol, max: 0"),
        no("нет дорожки")
    );

    assert_eq!(
        desk.see("type: track, track: 1, prop: vol, near: 0, tolerance: 0.1"),
        yes("0,0 дБ")
    );
    assert_eq!(
        desk.see("type: track, track: 1, prop: mute, equals: false"),
        yes("нет")
    );
    assert_eq!(desk.see("type: track, track: 2, prop: solo"), no("нет"));
    desk.apply(Action::SetTrackGain {
        track: first,
        gain_db: -6.0,
    });
    desk.apply(Action::SetTrackPan {
        track: second,
        pan: -0.3,
    });
    desk.apply(Action::SetTrackMute {
        track: first,
        mute: true,
    });
    desk.apply(Action::SetTrackSolo {
        track: second,
        solo: true,
    });
    assert_eq!(
        desk.see("type: track, track: 1, prop: vol, max: -3"),
        yes("−6,0 дБ")
    );
    assert_eq!(
        desk.see("type: track, track: 2, prop: pan, max: -10"),
        yes("−30%")
    );
    assert_eq!(desk.see("type: track, track: 2, prop: pan, min: 10"), no("−30%"));
    assert_eq!(
        desk.see("type: track, track: 1, prop: mute, equals: false"),
        no("да")
    );
    assert_eq!(desk.see("type: track, track: 1, prop: mute"), yes("да"));
    assert_eq!(desk.see("type: track, track: 2, prop: solo"), yes("да"));

    // разница двух дорожек
    assert_eq!(
        desk.see("type: relative, a: { track: 1 }, b: { track: 2 }, min: -8, max: -4"),
        yes("разница −6,0 дБ")
    );
    assert_eq!(
        desk.see("type: relative, a: { track: 2 }, b: { track: 1 }, max: 0"),
        no("разница +6,0 дБ")
    );
    assert_eq!(
        desk.see("type: relative, a: { track: 1, prop: pan }, b: { track: 2, prop: pan }, min: 20"),
        yes("разница +30%")
    );
    assert_eq!(
        desk.see("type: relative, a: { track: 1 }, b: { track: 4 }, max: 0"),
        no("нет дорожки")
    );
    assert_eq!(
        desk.verdict("type: relative, a: { track: 1 }, b: { track: 4 }, max: 0")
            .detail,
        "дорожка 4 не найдена в проекте"
    );
}

#[test]
fn the_project_is_checked_as_a_whole() {
    let (mut desk, _) = Desk::with_talk();
    assert_eq!(
        desk.see("type: project, prop: srate, equals: 48000"),
        yes("48 кГц")
    );
    assert_eq!(
        desk.see("type: project, prop: srate, equals: 44100"),
        no("48 кГц")
    );
    // «как у записи» становится числом при чтении урока
    assert_eq!(
        desk.see("type: project, prop: srate, equals: material"),
        yes("48 кГц")
    );
    assert_eq!(desk.see("type: project, prop: length, min: 59"), yes("60,00 с"));
    assert_eq!(desk.see("type: project, prop: tracks, equals: 1"), yes("1"));
    desk.cursor = 12.34;
    assert_eq!(desk.see("type: project, prop: cursor, min: 10"), yes("0:12,3"));

    // у выделения времени проверяется длина; когда его нет, длина нулевая
    let wanted = "type: project, prop: timeSel, min: 1.5";
    let none = desk.verdict(wanted);
    assert_eq!(
        (none.ok, none.value.as_str(), none.detail.as_str()),
        (Some(false), "нет выделения", "не меньше 1,50 с")
    );
    desk.time_sel = Some((2.0, 2.0));
    assert_eq!(desk.see(wanted), no("нет выделения"));
    desk.time_sel = Some((1.0, 3.25));
    assert_eq!(desk.see(wanted), yes("0:01,0–0:03,3 (2,25 с)"));
    assert_eq!(
        desk.see("type: project, prop: timeSel, max: 0.5"),
        no("0:01,0–0:03,3 (2,25 с)")
    );
    desk.time_sel = Some((4.0, 4.4));
    assert_eq!(
        desk.see("type: project, prop: timeSel, max: 0.5"),
        yes("0:04,0–0:04,4 (400 мс)")
    );
    desk.time_sel = None;

    // не сохранён, сохранён, изменён после сохранения
    let saved = desk.verdict("type: project, prop: saved, equals: true");
    assert_eq!(
        (saved.ok, saved.value.as_str()),
        (Some(false), "проект не сохранён ни разу")
    );
    assert_eq!(saved.detail, "проект сохранён (Ctrl+S)");
    assert_eq!(
        desk.see("type: project, prop: file, matches: '\\.mixproj$'"),
        no("без имени")
    );
    assert_eq!(
        desk.see("type: project, prop: folder, equals: student"),
        no("без имени")
    );

    desk.work_dir = Some(PathBuf::from("/students/ivan/probe-cut-01_2026-11-28T19-05"));
    desk.session.mark_saved(PathBuf::from(
        "/students/ivan/probe-cut-01_2026-11-28T19-05/Проповедь.mixproj",
    ));
    assert_eq!(
        desk.see("type: project, prop: saved, equals: true"),
        yes("сохранён")
    );
    assert_eq!(
        desk.see("type: project, prop: file, matches: '^проповедь.*\\.mixproj$'"),
        yes("Проповедь.mixproj")
    );
    assert_eq!(
        desk.see("type: project, prop: file, equals: другое.mixproj"),
        no("Проповедь.mixproj")
    );
    assert_eq!(
        desk.see("type: project, prop: folder, equals: student"),
        yes("/students/ivan/probe-cut-01_2026-11-28T19-05")
    );
    desk.apply(Action::AddMarker {
        pos: secs(1.0),
        name: String::new(),
    });
    assert_eq!(
        desk.see("type: project, prop: saved, equals: true"),
        no("есть несохранённые изменения")
    );

    // проект в своей подпапке папки урока — тоже в папке урока; в чужой папке — нет
    desk.session.mark_saved(PathBuf::from(
        "/students/ivan/probe-cut-01_2026-11-28T19-05/Проповедь/Проповедь.mixproj",
    ));
    assert_eq!(
        desk.verdict("type: project, prop: folder, equals: student").ok,
        Some(true)
    );
    desk.session
        .mark_saved(PathBuf::from("/students/ivan/Проповедь.mixproj"));
    let elsewhere = desk.verdict("type: project, prop: folder, equals: student");
    assert_eq!(
        (elsewhere.ok, elsewhere.value.as_str()),
        (Some(false), "/students/ivan")
    );
    assert_eq!(
        elsewhere.detail,
        "нужна папка урока: /students/ivan/probe-cut-01_2026-11-28T19-05. Файл → Сохранить проект как… и выбрать её"
    );
    // папка названа прямо: косая черта и буквы не важны
    assert_eq!(
        desk.verdict(r"type: project, prop: folder, equals: '\Students\Ivan\'")
            .ok,
        Some(true)
    );
    assert_eq!(
        desk.verdict("type: project, prop: folder, matches: 'ivan$'").ok,
        Some(true)
    );
    assert_eq!(
        desk.verdict("type: project, prop: folder, matches: 'petr$'").ok,
        Some(false)
    );
}

#[test]
fn actions_of_the_step_are_matched_by_name() {
    let (mut desk, _) = Desk::with_talk();
    let split = desk.verdict("type: action, name: [Разрез, split]");
    assert_eq!((split.ok, split.value.as_str()), (Some(false), "не замечено"));
    assert_eq!(split.detail, "ожидается действие «Разрез»");
    let unused = desk.verdict("type: action, name: Удалить, used: false");
    assert_eq!(
        (unused.ok, unused.detail.as_str()),
        (Some(true), "действие «Удалить» не используем")
    );

    desk.actions.insert(ActionDone {
        code: "split".into(),
        label: "Разрезать".into(),
    });
    desk.actions.insert(ActionDone {
        code: "delete-ripple".into(),
        label: "Удалить с подтягиванием".into(),
    });
    // по названию из меню и по короткому имени, буквы любые
    assert_eq!(desk.see("type: action, name: [РАЗРЕЗ]"), yes("было: «Разрезать»"));
    assert_eq!(desk.see("type: action, name: Split"), yes("было: «Разрезать»"));
    assert_eq!(desk.see("type: action, name: [Склеить, Glue]"), no("не замечено"));
    assert_eq!(
        desk.see("type: action, name: подтягиванием"),
        yes("было: «Удалить с подтягиванием»")
    );
    assert_eq!(
        desk.see("type: action, name: Удалить, used: false"),
        no("было: «Удалить с подтягиванием»")
    );
    // нормализацию урок узнаёт по названию в меню и по английскому
    let normalize = Action::Normalize { gains: vec![] };
    desk.actions.insert(ActionDone {
        code: normalize.code().into(),
        label: normalize.label().into(),
    });
    for check in [
        "type: action, name: [Нормализовать, Normalize]",
        "type: action, name: normalize",
    ] {
        assert_eq!(desk.see(check), yes("было: «Нормализовать»"), "{check}");
    }
}

#[test]
fn what_the_student_did_is_remembered_per_step() {
    let (mut desk, _) = Desk::with_talk();
    let track = desk.track(0);
    let playing = desk.verdict("type: seen, what: playing");
    assert_eq!((playing.ok, playing.value.as_str()), (Some(false), "пока нет"));
    assert_eq!(
        playing.detail,
        "воспроизведение включали: хотя бы раз за этот шаг"
    );
    desk.seen.insert(Seen::Playing);
    assert_eq!(desk.see("type: seen, what: playing"), yes("да"));
    assert_eq!(desk.see("type: seen, what: cursorMoved"), no("пока нет"));
    desk.seen.insert(Seen::CursorMoved);
    assert_eq!(desk.see("type: seen, what: cursorMoved"), yes("да"));
    let selected = desk.verdict("type: seen, what: timeSel");
    assert_eq!(
        (selected.ok, selected.detail.as_str()),
        (Some(false), "выделение времени было: хотя бы раз за этот шаг")
    );
    desk.seen.insert(Seen::TimeSel);
    assert_eq!(desk.see("type: seen, what: timeSel"), yes("да"));
    let repeat = desk.verdict("type: seen, what: repeat");
    assert_eq!(
        (repeat.ok, repeat.detail.as_str()),
        (Some(false), "повтор включали: хотя бы раз за этот шаг")
    );
    desk.seen.insert(Seen::Repeat);
    assert_eq!(desk.see("type: seen, what: repeat"), yes("да"));

    let mute = desk.verdict("type: seen, what: mute, track: 1");
    assert_eq!(
        (mute.ok, mute.detail.as_str()),
        (
            Some(false),
            "кнопка M горела (дорожка 1): хотя бы раз за этот шаг"
        )
    );
    desk.seen.insert(Seen::Mute(track));
    assert_eq!(desk.see("type: seen, what: mute, track: 1"), yes("да"));
    // на другой дорожке не нажимали, а третьей нет вовсе
    desk.import("/lessons/media/music.wav", 30.0, None);
    assert_eq!(desk.see("type: seen, what: mute, track: 2"), no("пока нет"));
    assert_eq!(desk.see("type: seen, what: solo, track: 1"), no("пока нет"));
    assert_eq!(desk.see("type: seen, what: pan, track: 3"), no("нет дорожки"));
    desk.seen
        .extend([Seen::Solo(track), Seen::Pan(track), Seen::Vol(track)]);
    for what in ["solo", "pan", "vol"] {
        assert_eq!(
            desk.see(&format!("type: seen, what: {what}, track: 1")),
            yes("да"),
            "{what}"
        );
    }
}

#[test]
fn the_finished_file_is_there_or_not() {
    let (mut desk, _) = Desk::with_talk();
    let before = desk.verdict("type: render, prop: exists");
    assert_eq!(
        (before.ok, before.value.as_str()),
        (None, "готового файла ещё нет")
    );
    assert_eq!(
        before.detail,
        "нажми «Проверить»: Studio соберёт готовый файл и измерит его"
    );
    assert_eq!(
        desk.see("type: result, prop: lufs, near: -16, tolerance: 1"),
        unknown("готового файла ещё нет")
    );

    desk.render = Some(rendered(measure()));
    assert_eq!(
        desk.see("type: render, prop: exists"),
        yes("probe-cut-01_попытка-1.wav")
    );

    desk.render = Some(RenderOutcome {
        exists: false,
        measure: None,
        bits: None,
        error: Some("диск полон".into()),
        ..rendered(measure())
    });
    let failed = desk.verdict("type: render, prop: exists");
    assert_eq!(
        (failed.ok, failed.value.as_str()),
        (Some(false), "файл не появился")
    );
    assert!(
        failed
            .detail
            .starts_with("готовый файл не получился: диск полон · ждали "),
        "{}",
        failed.detail
    );
    assert_eq!(
        desk.see("type: result, prop: lufs, near: -16, tolerance: 1"),
        no("файл не появился")
    );

    // файл есть, а измерить не вышло
    desk.render = Some(RenderOutcome {
        measure: None,
        error: Some("файл занят".into()),
        ..rendered(measure())
    });
    let unmeasured = desk.verdict("type: result, prop: lufs, near: -16, tolerance: 1");
    assert_eq!(
        (unmeasured.ok, unmeasured.detail.as_str()),
        (None, "готовый файл не удалось измерить: файл занят")
    );
}

#[test]
fn the_finished_file_is_measured() {
    let (mut desk, _) = Desk::with_talk();
    desk.render = Some(rendered(measure()));
    let loud = desk.verdict("type: result, prop: lufs, near: -16, tolerance: 1");
    assert_eq!(
        (loud.ok, loud.value.as_str(), loud.detail.as_str()),
        (Some(true), "−16,2 LUFS", "±1,0 LU от −16,0 LUFS")
    );
    assert_eq!(
        desk.see("type: result, prop: lufs, near: -14, tolerance: 1"),
        no("−16,2 LUFS")
    );
    let peak = desk.verdict("type: result, prop: truePeak, max: -1");
    assert_eq!(
        (peak.ok, peak.value.as_str(), peak.detail.as_str()),
        (Some(true), "−2,9 dBTP", "не больше −1,0 dBTP")
    );
    assert_eq!(desk.see("type: result, prop: peak, max: -6"), no("−3,2 дБFS"));
    assert_eq!(desk.see("type: result, prop: clips, equals: 0"), yes("0"));
    assert_eq!(desk.see("type: result, prop: clippedSamples, max: 0"), yes("0"));
    assert_eq!(
        desk.see("type: result, prop: leadingSilence, max: 0.5"),
        yes("120 мс")
    );
    assert_eq!(
        desk.see("type: result, prop: trailingSilence, max: 0.2"),
        no("300 мс")
    );
    assert_eq!(
        desk.see("type: result, prop: duration, min: 9, max: 11"),
        yes("10,00 с")
    );
    assert_eq!(
        desk.see("type: result, prop: noiseFloor, max: -55"),
        yes("−62,0 дБFS")
    );
    assert_eq!(desk.see("type: result, prop: lra, max: 8"), yes("6,4 LU"));
    assert_eq!(
        desk.see("type: result, prop: lufsShortTermMax, max: -12"),
        yes("−13,5 LUFS")
    );
    assert_eq!(
        desk.see("type: result, prop: lufsMomentaryMax, max: -12"),
        no("−11,0 LUFS")
    );
    assert_eq!(
        desk.see("type: result, prop: srate, equals: 48000"),
        yes("48 кГц")
    );
    assert_eq!(desk.see("type: result, prop: channels, equals: 2"), yes("2"));
    assert_eq!(desk.see("type: result, prop: bits, equals: 24"), yes("24"));
    assert_eq!(desk.see("type: result, prop: dcOffset, max: 0.001"), no("0,12%"));
    assert_eq!(desk.see("type: result, prop: channelDiff, max: 1"), yes("0,5 дБ"));
    assert_eq!(
        desk.see("type: result, prop: channelMin, min: -30"),
        yes("−20,9 дБFS")
    );
    assert_eq!(desk.see("type: result, prop: correlation, min: 0.9"), yes("0,97"));
    // разброс уровня по секундам: тихая секунда ниже −50 дБ в счёт не идёт
    let spread = desk.verdict("type: result, prop: rmsSpread, max: 6");
    assert_eq!(spread.ok, Some(true), "{spread:?}");
    assert!(
        spread.value.ends_with(" дБ") && !spread.value.starts_with('+'),
        "{}",
        spread.value
    );

    // щелчки — ещё и где
    assert_eq!(desk.see("type: result, prop: clicks, max: 0"), yes("0"));
    let mut clicked = measure();
    clicked.clicks = 6;
    clicked.click_times = vec![0.01, 12.3, 65.8, 70.0, 71.0, 72.0];
    desk.render = Some(rendered(clicked));
    assert_eq!(
        desk.see("type: result, prop: clicks, max: 0"),
        no("6 (на 0:00,0, 0:12,3, 1:05,8, 1:10,0 и ещё 2)")
    );

    // тишина в готовом файле: громкости нет, пик на минус бесконечности
    let mut silent = measure();
    silent.lufs_integrated = f64::NEG_INFINITY;
    silent.true_peak_db = f64::NEG_INFINITY;
    desk.render = Some(rendered(silent));
    assert_eq!(
        desk.see("type: result, prop: lufs, near: -16, tolerance: 1"),
        no("−∞")
    );
    assert_eq!(desk.see("type: result, prop: truePeak, max: -1"), yes("−∞"));

    // гул, звон и полоса речи
    let mut noisy = measure();
    noisy.hum_db = -52.0;
    desk.render = Some(rendered(noisy.clone()));
    assert_eq!(
        desk.see("type: result, prop: hum, max: -60, severity: soft"),
        no("−52,0 дБFS")
    );
    assert_eq!(desk.see("type: result, prop: ring, max: -40"), yes("звона нет"));
    assert_eq!(desk.see("type: result, prop: rings, equals: 0"), yes("0"));
    assert_eq!(
        desk.see("type: result, prop: speechBand, min: -8"),
        yes("−6,1 дБ")
    );
    noisy.ring_db = -38.0;
    noisy.ring_count = 2;
    desk.render = Some(rendered(noisy));
    assert_eq!(desk.see("type: result, prop: ring, max: -40"), no("−38,0 дБFS"));
    assert_eq!(desk.see("type: result, prop: rings, equals: 0"), no("2"));
}

#[test]
fn a_ring_taken_out_entirely_is_compared_with_the_recording_too() {
    let (mut desk, _) = Desk::with_talk();
    let mut ringing = measure();
    ringing.ring_db = -38.0;
    ringing.ring_count = 1;
    let clean = measure();
    let ring = "type: result, prop: ring, vs: material, max: -12";
    // в записи звон был, в готовом файле его нет совсем
    desk.material_measure = Some(ringing.clone());
    desk.render = Some(rendered(clean.clone()));
    let gone = desk.verdict(ring);
    assert_eq!(
        (gone.ok, gone.value.as_str()),
        (Some(true), "звона нет (в записи было −38,0 дБFS)")
    );
    // стал тише, но мало
    let mut quieter = ringing.clone();
    quieter.ring_db = -44.0;
    desk.render = Some(rendered(quieter));
    let little = desk.verdict(ring);
    assert_eq!(
        (little.ok, little.value.as_str()),
        (Some(false), "−6,0 дБ к записи (−38,0 дБFS → −44,0 дБFS)")
    );
    assert_eq!(little.detail, "разница с записью: не больше −12,0 дБ");
    // не было нигде — хорошо; появился — плохо
    desk.material_measure = Some(clean.clone());
    desk.render = Some(rendered(clean));
    assert_eq!(desk.see(ring), yes("звона нет, как и в записи"));
    desk.render = Some(rendered(ringing));
    assert_eq!(desk.see(ring), no("−38,0 дБFS, а в записи не было"));

    // гул и полоса речи: разница с записью в децибелах
    let mut material = measure();
    material.hum_db = -45.0;
    material.speech_band_db = -5.0;
    desk.material_measure = Some(material);
    desk.render = Some(rendered(measure()));
    assert_eq!(
        desk.see("type: result, prop: hum, vs: material, max: -4"),
        yes("−33,0 дБ к записи (−45,0 дБFS → −78,0 дБFS)")
    );
    assert_eq!(
        desk.see("type: result, prop: speechBand, vs: material, min: -3"),
        yes("−1,1 дБ к записи (−5,0 дБ → −6,1 дБ)")
    );
    assert_eq!(
        desk.see("type: result, prop: speechBand, vs: material, min: -1"),
        no("−1,1 дБ к записи (−5,0 дБ → −6,1 дБ)")
    );
}

#[test]
fn the_finished_file_is_compared_with_the_recording_and_the_teacher() {
    let (mut desk, _) = Desk::with_talk();
    desk.render = Some(rendered(measure()));
    // запись ещё не измерена, решения нет
    let verdict = desk.verdict("type: result, prop: noiseFloor, vs: material, max: -3");
    assert_eq!((verdict.ok, verdict.value.as_str()), (None, "−62,0 дБFS"));
    assert_eq!(
        verdict.detail,
        "запись урока ещё не измерена: это делается в начале урока"
    );
    let verdict = desk.verdict("type: result, prop: duration, vs: ref, near: 0, tolerance: 1");
    assert_eq!(verdict.ok, None);
    assert!(verdict.detail.starts_with("нет решения преподавателя"));
    assert_eq!(
        desk.verdict("type: result, prop: lufs, near: ref, tolerance: 1")
            .ok,
        None
    );

    let mut material = measure();
    material.noise_floor_db = -50.0;
    material.clicks = 1;
    material.lufs_integrated = -23.0;
    material.frames = 600_000;
    desk.material_measure = Some(material);
    let quieter = desk.verdict("type: result, prop: noiseFloor, vs: material, max: -3");
    assert_eq!(quieter.ok, Some(true));
    assert_eq!(quieter.value, "−12,0 дБ к записи (−50,0 дБFS → −62,0 дБFS)");
    assert_eq!(quieter.detail, "разница с записью: не больше −3,0 дБ");
    assert_eq!(
        desk.verdict("type: result, prop: noiseFloor, vs: material, max: -20")
            .ok,
        Some(false)
    );
    let louder = desk.verdict("type: result, prop: lufs, vs: material, min: 3");
    assert_eq!(
        (louder.ok, louder.value.as_str()),
        (Some(true), "+6,8 LU к записи (−23,0 LUFS → −16,2 LUFS)")
    );
    let clicks = desk.verdict("type: result, prop: clicks, vs: material, max: 0");
    assert_eq!(
        (clicks.ok, clicks.value.as_str()),
        (Some(true), "−1 к записи (1 → 0)")
    );
    assert_eq!(clicks.detail, "разница с записью: не больше 0");
    let shorter = desk.verdict("type: result, prop: duration, vs: material, max: -1");
    assert_eq!(
        (shorter.ok, shorter.value.as_str()),
        (Some(true), "−2,50 с к записи (12,50 с → 10,00 с)")
    );

    let mut teacher = measure();
    teacher.frames = 504_000;
    teacher.lufs_integrated = -16.0;
    desk.reference_measure = Some(teacher);
    let length = desk.verdict("type: result, prop: duration, vs: ref, near: 0, tolerance: 1");
    assert_eq!(
        (length.ok, length.value.as_str()),
        (Some(true), "−500 мс к решению преподавателя (10,50 с → 10,00 с)")
    );
    assert_eq!(length.detail, "разница с решением преподавателя: ±1,00 с от 0 мс");
    let near = desk.verdict("type: result, prop: lufs, near: ref, tolerance: 0.5");
    assert_eq!(
        (near.ok, near.detail.as_str()),
        (Some(true), "±0,5 LU от решения преподавателя (−16,0 LUFS)")
    );

    // в записи была тишина (минус бесконечность): разницу не посчитать
    let mut silent = measure();
    silent.noise_floor_db = f64::NEG_INFINITY;
    desk.material_measure = Some(silent.clone());
    let appeared = desk.verdict("type: result, prop: noiseFloor, vs: material, max: -3");
    assert_eq!(
        (appeared.ok, appeared.value.as_str()),
        (Some(false), "−62,0 дБFS, а в записи не было")
    );
    desk.render = Some(rendered(silent));
    let both = desk.verdict("type: result, prop: noiseFloor, vs: material, max: -3");
    assert_eq!((both.ok, both.value.as_str()), (Some(true), "−∞, как и в записи"));
    // было и не стало
    desk.material_measure = Some(measure());
    let gone = desk.verdict("type: result, prop: noiseFloor, vs: material, max: -3");
    assert_eq!(
        (gone.ok, gone.value.as_str()),
        (Some(true), "−∞ (в записи было −62,0 дБFS)")
    );
}

#[test]
fn what_sounds_from_the_recording_is_tracked() {
    // звучит 0–10 и 25–60 секунд записи, вырезано 10–25
    let mut desk = cut_desk();
    assert_eq!(
        desk.see("type: source, track: 1, prop: order"),
        yes("кусков в порядке записи: 2")
    );
    let removed = desk.verdict("type: source, track: 1, intervals: [[10, 25]]");
    assert_eq!(
        (removed.ok, removed.value.as_str()),
        (Some(true), "вырезано отрезков: 1")
    );
    assert_eq!(
        removed.detail,
        "вырезать (время в записи): 0:10,0–0:25,0; может остаться до 300 мс каждого"
    );
    // вырезать надо было больше: осталось пять секунд
    assert_eq!(
        desk.see("type: source, track: 1, intervals: [[5, 25]]"),
        no("осталось: 5,00 с из 0:05,0–0:25,0")
    );
    assert_eq!(
        desk.see("type: source, track: 1, intervals: [[5, 25]], tolerance: 6"),
        yes("вырезано отрезков: 1")
    );
    let kept = desk.verdict("type: source, track: 1, prop: kept, intervals: [[0, 10], [25, 60]]");
    assert_eq!(
        (kept.ok, kept.value.as_str()),
        (Some(true), "всё на месте, кусков: 2")
    );
    assert_eq!(
        kept.detail,
        "оставить (время в записи): 0:00,0–0:10,0, 0:25,0–1:00,0; запас по краям 500 мс"
    );
    assert_eq!(
        desk.see("type: source, track: 1, prop: kept, intervals: [[0, 12]]"),
        no("не хватает: 1,50 с из 0:00,0–0:12,0")
    );
    // запас по краям прощает секунду
    assert_eq!(
        desk.verdict("type: source, track: 1, prop: kept, intervals: [[0, 11]], tolerance: 1")
            .ok,
        Some(true)
    );
    assert_eq!(desk.see("type: source, track: 2, prop: order"), no("нет дорожки"));
    assert_eq!(
        desk.see("type: source, track: 1, file: music.wav"),
        no("на дорожке нет элементов с записью")
    );
    assert_eq!(
        desk.verdict("type: source, track: 1, file: music.wav").detail,
        "нужны элементы из файла music.wav"
    );
    assert_eq!(
        desk.verdict("type: source, track: 1, file: TALK.WAV, intervals: [[10, 25]]")
            .ok,
        Some(true)
    );

    // без отрезков сравнение идёт с решением преподавателя, а его нет
    assert_eq!(desk.see("type: source, track: 1"), unknown("—"));
    assert_eq!(desk.see("type: source, track: 1, prop: kept"), unknown("—"));

    // решение преподавателя — нынешний стол; ученик начинает заново с целой записи
    let reference = desk.project().clone();
    let (mut student, item) = Desk::with_talk();
    student.reference = Some(reference);
    assert_eq!(
        student.see("type: source, track: 1"),
        no("осталось: 15,00 с из 0:10,0–0:25,0")
    );
    assert_eq!(
        student.verdict("type: source, track: 1, prop: kept").ok,
        Some(true)
    );
    // ученик отрезал лишнее с конца: вырезанное на месте, а нужного не хватает
    student.apply(Action::TrimEnd { item, to: secs(40.0) });
    assert_eq!(
        student.see("type: source, track: 1, prop: kept"),
        no("не хватает: 19,50 с из 0:25,0–1:00,0")
    );
    // начало и конец записи, которые преподаватель отрезал, тоже считаются вырезанным
    let (mut teacher, whole) = Desk::with_talk();
    teacher.apply(Action::TrimStart {
        item: whole,
        to: secs(2.0),
    });
    teacher.apply(Action::TrimEnd {
        item: whole,
        to: secs(50.0),
    });
    let (mut pupil, _) = Desk::with_talk();
    pupil.reference = Some(teacher.project().clone());
    let verdict = pupil.verdict("type: source, track: 1");
    assert_eq!(verdict.ok, Some(false));
    assert_eq!(
        verdict.value,
        "осталось: 2,00 с из 0:00,0–0:02,0, 10,00 с из 0:50,0–1:00,0"
    );
    // у преподавателя на этой дорожке пусто
    pupil.reference = Some(mixpilot_editor_core::Project::new(48_000));
    assert_eq!(
        pupil.verdict("type: source, track: 1").detail,
        "в решении преподавателя на дорожке 1 нет элементов с записью"
    );

    // куски переставлены: порядок записи нарушен
    let first = desk.items(0)[0];
    desk.apply(Action::Move {
        items: vec![first],
        delta: secs(100.0),
        track_delta: 0,
    });
    assert_eq!(
        desk.see("type: source, track: 1, prop: order"),
        no("элемент 2 стоит после элемента 1, а в записи он раньше (0:00,0 против 0:25,0)")
    );
    let (single, _) = Desk::with_talk();
    assert_eq!(
        single.see("type: source, track: 1, prop: order"),
        yes("один кусок")
    );
}

fn add_effect(desk: &mut Desk, kind: EffectType) -> EffectId {
    let track = desk.track(0);
    desk.apply(Action::AddEffect {
        chain: track.into(),
        effect: kind.fresh(),
        index: None,
    })
    .effect
    .unwrap()
}

#[test]
fn an_effect_is_found_by_its_name_and_its_place_in_the_chain() {
    let (mut desk, _) = Desk::with_talk();
    let track = desk.track(0);
    assert_eq!(desk.see("type: fx, track: 1, name: Parametric EQ"), no("нет"));
    let absent = desk.verdict("type: fx, track: 1, name: Parametric EQ, equals: false");
    assert_eq!(
        (absent.ok, absent.detail.as_str()),
        (Some(true), "эффекта «Эквалайзер» быть не должно")
    );
    let missing = desk.verdict("type: fx, track: 1, name: Noise Gate, prop: enabled");
    assert_eq!(
        (missing.ok, missing.value.as_str(), missing.detail.as_str()),
        (Some(false), "нет", "в цепочке дорожки нужен эффект «Гейт»")
    );
    assert_eq!(
        desk.see("type: track, track: 1, prop: fxCount, equals: 0"),
        yes("0")
    );

    let eq = add_effect(&mut desk, EffectType::Equalizer);
    add_effect(&mut desk, EffectType::Denoise);
    // эффект узнаётся по части названия из других программ и по своему названию
    for name in ["Parametric EQ", "эквалайзер", "Equalizer"] {
        assert_eq!(
            desk.see(&format!("type: fx, track: 1, name: {name}")),
            yes("Эквалайзер"),
            "{name}"
        );
    }
    for name in ["FIR subtract", "Denoiser", "noise reduction", "Шумоподавление"] {
        assert_eq!(
            desk.see(&format!("type: fx, track: 1, name: {name}")),
            yes("Шумоподавление"),
            "{name}"
        );
    }
    assert_eq!(desk.see("type: fx, track: 1, name: Noise Gate"), no("нет"));
    assert_eq!(desk.see("type: track, track: 1, prop: fxCount, min: 2"), yes("2"));

    assert_eq!(
        desk.see("type: fx, track: 1, name: EQ, prop: enabled, equals: true"),
        yes("включён")
    );
    desk.apply(Action::SetEffectEnabled {
        chain: track.into(),
        effect: eq,
        enabled: false,
    });
    assert_eq!(
        desk.see("type: fx, track: 1, name: EQ, prop: enabled"),
        no("в обходе")
    );
    assert_eq!(
        desk.see("type: fx, track: 1, name: EQ, prop: enabled, equals: false"),
        yes("в обходе")
    );
    assert_eq!(
        desk.see("type: track, track: 1, prop: fxCount, equals: 2"),
        yes("2"),
        "эффект в обходе в цепочке считается"
    );
    // эффект в обходе стоит в цепочке: он есть
    assert_eq!(
        desk.see("type: fx, track: 1, name: EQ"),
        yes("Эквалайзер (в обходе)")
    );

    let order = "type: fx, track: 1, name: EQ, prop: position, before: FIR subtract";
    assert_eq!(desk.see(order), yes("Эквалайзер 1-й, Шумоподавление 2-й"));
    assert_eq!(
        desk.verdict(order).detail,
        "Эквалайзер раньше, чем шумоподавление"
    );
    desk.apply(Action::MoveEffect {
        chain: track.into(),
        effect: eq,
        index: 1,
    });
    assert_eq!(desk.see(order), no("Эквалайзер 2-й, Шумоподавление 1-й"));
    assert_eq!(
        desk.see("type: fx, track: 1, name: EQ, prop: position, before: Noise Gate"),
        no("Эквалайзер — 2-й, Гейт нет")
    );
    assert_eq!(
        desk.see("type: fx, track: 1, name: EQ, prop: position, equals: 2"),
        yes("2")
    );
    desk.keep_as_reference();
    assert_eq!(
        desk.see("type: fx, track: 1, name: EQ, prop: position, near: ref, tolerance: 0.5"),
        yes("2")
    );
}

#[test]
fn a_parameter_of_an_effect_is_read_as_the_window_shows_it() {
    let (mut desk, _) = Desk::with_talk();
    let track = desk.track(0);
    let denoise = add_effect(&mut desk, EffectType::Denoise);
    let gate = add_effect(&mut desk, EffectType::Gate);
    // режим словами: без отпечатка шум не вычитается
    let mode = "type: fx, track: 1, name: denoise, prop: param, param: Mode, matches: \"subtract|вычит\"";
    assert_eq!(desk.see(mode), no("Режим: нет отпечатка: шум не убирается"));
    desk.apply(Action::SetNoiseProfile {
        chain: track.into(),
        effect: denoise,
        profile: Some(NoiseProfile {
            rate: 48_000,
            bins: vec![-90.0; 1025],
            from: Time::ZERO,
            len: secs(1.0),
        }),
    });
    assert_eq!(desk.see(mode), yes("Режим: вычитание шума по отпечатку"));

    // числа: по английскому названию, по русскому и по его части
    let threshold = desk
        .verdict("type: fx, track: 1, name: Noise Gate, prop: param, param: Threshold, min: -60, max: -25");
    assert_eq!(
        (threshold.ok, threshold.value.as_str(), threshold.detail.as_str()),
        (Some(true), "Порог: −45,0 дБ", "от −60,0 дБ до −25,0 дБ")
    );
    let hold = desk.verdict("type: fx, track: 1, name: гейт, prop: param, param: Удержание, max: 30");
    assert_eq!(
        (hold.ok, hold.value.as_str(), hold.detail.as_str()),
        (Some(false), "Удержание: 50 мс", "не больше 30 мс")
    );
    // точное название берёт верх над частью другого: Hold — удержание, а не порог (Threshold)
    assert_eq!(
        desk.see("type: fx, track: 1, name: Gate, prop: param, param: Hold, max: 60"),
        yes("Удержание: 50 мс")
    );
    assert_eq!(
        desk.see("type: fx, track: 1, name: denoise, prop: param, param: глуб, min: 12"),
        yes("Глубина: +18,0 дБ")
    );
    desk.apply(Action::SetDenoise {
        chain: track.into(),
        effect: denoise,
        reduction_db: 9.0,
        threshold_db: 6.0,
    });
    assert_eq!(
        desk.see("type: fx, track: 1, name: denoise, prop: param, param: Reduction, min: 12"),
        no("Глубина: +9,0 дБ")
    );
    // как у преподавателя
    desk.keep_as_reference();
    desk.apply(Action::SetGate {
        chain: track.into(),
        effect: gate,
        gate: mixpilot_editor_core::Gate {
            threshold_db: -40.0,
            ..Default::default()
        },
    });
    let near = desk
        .verdict("type: fx, track: 1, name: Gate, prop: param, param: Threshold, near: ref, tolerance: 3");
    assert_eq!(
        (near.ok, near.value.as_str(), near.detail.as_str()),
        (
            Some(false),
            "Порог: −40,0 дБ",
            "±3,0 дБ от решения преподавателя (−45,0 дБ)"
        )
    );
    // параметр-переключатель: «вкл» или нет
    let flag = desk.verdict("type: fx, track: 1, name: denoise, prop: param, param: Mode, equals: true");
    assert_eq!(
        (flag.ok, flag.value.as_str()),
        (Some(false), "вычитание шума по отпечатку")
    );
}

#[test]
fn the_compressor_deesser_limiter_and_reverb_are_checked_like_the_other_effects() {
    let (mut desk, _) = Desk::with_talk();
    let track = desk.track(0);
    let comp = add_effect(&mut desk, EffectType::Compressor);
    let deesser = add_effect(&mut desk, EffectType::DeEsser);
    let reverb = add_effect(&mut desk, EffectType::Reverb);
    let limiter = add_effect(&mut desk, EffectType::Limiter);
    // по русским именам и по английским
    for (name, title) in [
        ("Compressor", "Компрессор"),
        ("компрессор", "Компрессор"),
        ("De-esser", "Де-эссер"),
        ("Reverb", "Ревербератор"),
        ("Limiter", "Лимитер"),
    ] {
        assert_eq!(
            desk.see(&format!("type: fx, track: 1, name: {name}")),
            yes(title),
            "{name}"
        );
    }
    assert_eq!(
        desk.see("type: fx, track: 1, name: Compressor, prop: position, before: Limiter"),
        yes("Компрессор 1-й, Лимитер 4-й")
    );
    assert_eq!(
        desk.see("type: track, track: 1, prop: fxCount, equals: 4"),
        yes("4")
    );

    // параметры пишутся со своими единицами: дБ, отношение числом, мс, Гц, секунды, проценты
    let threshold =
        desk.verdict("type: fx, track: 1, name: Compressor, prop: param, param: Thresh, min: -24, max: -12");
    assert_eq!(
        (threshold.ok, threshold.value.as_str(), threshold.detail.as_str()),
        (Some(true), "Порог: −18,0 дБ", "от −24,0 дБ до −12,0 дБ")
    );
    let ratio =
        desk.verdict("type: fx, track: 1, name: Compressor, prop: param, param: Ratio, min: 2, max: 4");
    assert_eq!(
        (ratio.ok, ratio.value.as_str(), ratio.detail.as_str()),
        (Some(true), "Отношение: 3:1", "от 2 до 4")
    );
    desk.apply(Action::SetCompressor {
        chain: track.into(),
        effect: comp,
        compressor: mixpilot_editor_core::Compressor {
            ratio: 8.0,
            attack_ms: 2.5,
            ..Default::default()
        },
    });
    assert_eq!(
        desk.see("type: fx, track: 1, name: Compressor, prop: param, param: Ratio, min: 2, max: 4"),
        no("Отношение: 8:1")
    );
    let attack = desk.verdict("type: fx, track: 1, name: компрессор, prop: param, param: Атака, max: 5");
    assert_eq!(
        (attack.ok, attack.value.as_str(), attack.detail.as_str()),
        (Some(true), "Атака: 2,5 мс", "не больше 5,0 мс")
    );
    let freq = desk
        .verdict("type: fx, track: 1, name: de-esser, prop: param, param: Frequency, min: 4000, max: 9000");
    assert_eq!(
        (freq.ok, freq.value.as_str(), freq.detail.as_str()),
        (Some(true), "Частота: 6 кГц", "от 4,0 кГц до 9,0 кГц")
    );
    desk.apply(Action::SetDeEsser {
        chain: track.into(),
        effect: deesser,
        deesser: mixpilot_editor_core::DeEsser {
            range_db: 4.0,
            ..Default::default()
        },
    });
    assert_eq!(
        desk.see("type: fx, track: 1, name: де-эссер, prop: param, param: Глубина, min: 6"),
        no("Глубина: +4,0 дБ")
    );
    let ceiling = desk.verdict("type: fx, track: 1, name: Limiter, prop: param, param: Ceiling, max: -1");
    assert_eq!(
        (ceiling.ok, ceiling.value.as_str(), ceiling.detail.as_str()),
        (Some(true), "Потолок: −1,0 дБ", "не больше −1,0 дБ")
    );
    desk.apply(Action::SetLimiter {
        chain: track.into(),
        effect: limiter,
        limiter: mixpilot_editor_core::Limiter {
            ceiling_db: -0.3,
            ..Default::default()
        },
    });
    assert_eq!(
        desk.see("type: fx, track: 1, name: лимитер, prop: param, param: Потолок, max: -1"),
        no("Потолок: −0,3 дБ")
    );

    // ревербератор: вид словами, время в секундах, доля в процентах
    assert_eq!(
        desk.see("type: fx, track: 1, name: Reverb, prop: param, param: Type, matches: \"зал|hall\""),
        yes("Вид: Зал")
    );
    let decay = desk.verdict("type: fx, track: 1, name: Reverb, prop: param, param: Decay, min: 1, max: 2");
    assert_eq!(
        (decay.ok, decay.value.as_str(), decay.detail.as_str()),
        (Some(false), "Время: 2,2 с", "от 1,00 с до 2,00 с")
    );
    let mix = desk.verdict("type: fx, track: 1, name: ревербератор, prop: param, param: Доля, max: 30");
    assert_eq!(
        (mix.ok, mix.value.as_str(), mix.detail.as_str()),
        (Some(true), "Доля: 20 %", "не больше 30 %")
    );
    let low_cut = desk.verdict("type: fx, track: 1, name: Reverb, prop: param, param: Low cut, min: 80");
    assert_eq!(
        (low_cut.ok, low_cut.value.as_str(), low_cut.detail.as_str()),
        (Some(true), "Срез низа: 120 Гц", "не меньше 80 Гц")
    );
    // как у преподавателя
    desk.keep_as_reference();
    desk.apply(Action::SetReverb {
        chain: track.into(),
        effect: reverb,
        reverb: mixpilot_editor_core::Reverb {
            decay_sec: 3.5,
            mix: 0.4,
            ..mixpilot_editor_core::ReverbKind::Plate.usual()
        },
    });
    let near =
        desk.verdict("type: fx, track: 1, name: Reverb, prop: param, param: Mix, near: ref, tolerance: 10");
    assert_eq!(
        (near.ok, near.value.as_str(), near.detail.as_str()),
        (Some(false), "Доля: 40 %", "±10 % от решения преподавателя (20 %)")
    );
    let near = desk
        .verdict("type: fx, track: 1, name: Reverb, prop: param, param: Время, near: ref, tolerance: 0.5");
    assert_eq!(
        (near.ok, near.value.as_str(), near.detail.as_str()),
        (
            Some(false),
            "Время: 3,5 с",
            "±500 мс от решения преподавателя (2,20 с)"
        )
    );
    assert_eq!(
        desk.see("type: fx, track: 1, name: Reverb, prop: param, param: Вид, equals: Пластина"),
        yes("Вид: Пластина")
    );
}

#[test]
fn bands_of_the_equalizer_are_found_by_kind() {
    let (mut desk, _) = Desk::with_talk();
    let track = desk.track(0);
    let eq = add_effect(&mut desk, EffectType::Equalizer);
    let filter = "type: fx, track: 1, name: EQ, prop: band, band: hpf, field: enabled";
    let none = desk.verdict(&format!("{filter}, equals: true"));
    assert_eq!(
        (none.ok, none.value.as_str(), none.detail.as_str()),
        (Some(false), "полосы нет", "в эквалайзере нужна полоса ФВЧ")
    );
    assert_eq!(desk.see(&format!("{filter}, equals: false")), yes("полосы нет"));

    let mut off = Band::new(BandKind::Notch, 3900.0);
    off.enabled = false;
    let peak = Band {
        gain_db: -6.0,
        ..Band::new(BandKind::Peak, 1000.0)
    };
    desk.apply(Action::SetEqualizer {
        chain: track.into(),
        effect: eq,
        bands: vec![
            Band::new(BandKind::HighPass, 100.0),
            Band::new(BandKind::Notch, 2870.0),
            off,
            peak,
        ],
    });
    assert_eq!(desk.see(&format!("{filter}, equals: true")), yes("ФВЧ включена"));
    assert_eq!(
        desk.see("type: fx, track: 1, name: EQ, prop: band, band: hpf, field: freq, min: 60, max: 150"),
        yes("ФВЧ: 100 Гц")
    );
    // полос нескольких видов: берётся та, что подходит, даже выключенная
    assert_eq!(
        desk.see("type: fx, track: 1, name: EQ, prop: band, band: \"notch|peak\", field: freq, min: 2800, max: 2950"),
        yes("Вырез / Полоса: 2,9 кГц (полос Вырез / Полоса: 3)")
    );
    assert_eq!(
        desk.see("type: fx, track: 1, name: EQ, prop: band, band: \"notch|peak\", field: freq, min: 3850, max: 3950"),
        yes("Вырез / Полоса (выкл): 3,9 кГц (полос Вырез / Полоса: 3)")
    );
    // а если ни одна не подходит — ближайшая к нужному
    let far = desk
        .verdict("type: fx, track: 1, name: EQ, prop: band, band: notch, field: freq, min: 5000, max: 6000");
    assert_eq!(
        (far.ok, far.value.as_str(), far.detail.as_str()),
        (
            Some(false),
            "Вырез (выкл): 3,9 кГц (полос Вырез: 2)",
            "от 5,0 кГц до 6,0 кГц"
        )
    );
    assert_eq!(
        desk.see("type: fx, track: 1, name: EQ, prop: band, band: peak, field: gain, max: -3"),
        yes("Полоса: −6,0 дБ")
    );
    assert_eq!(
        desk.see("type: fx, track: 1, name: EQ, prop: band, band: notch, field: q, max: 0.2"),
        yes("Вырез: 0,10 (полос Вырез: 2)")
    );
    // у фильтра нет усиления
    let gain = desk.verdict("type: fx, track: 1, name: EQ, prop: band, band: hpf, field: gain, max: 0");
    assert_eq!(
        (gain.ok, gain.value.as_str(), gain.detail.as_str()),
        (Some(false), "—", "у полосы ФВЧ нет поля gain")
    );
    // как у преподавателя
    desk.keep_as_reference();
    desk.apply(Action::SetEqualizer {
        chain: track.into(),
        effect: eq,
        bands: vec![Band::new(BandKind::HighPass, 160.0)],
    });
    let near = desk.verdict(
        "type: fx, track: 1, name: EQ, prop: band, band: hpf, field: freq, near: ref, tolerance: 30",
    );
    assert_eq!(
        (near.ok, near.value.as_str(), near.detail.as_str()),
        (
            Some(false),
            "ФВЧ: 160 Гц",
            "±30 Гц от решения преподавателя (100 Гц)"
        )
    );
    // полоса есть, но выключена: она не работает
    desk.apply(Action::SetEqualizer {
        chain: track.into(),
        effect: eq,
        bands: vec![Band {
            enabled: false,
            ..Band::new(BandKind::HighPass, 100.0)
        }],
    });
    assert_eq!(desk.see(&format!("{filter}, equals: true")), no("ФВЧ выключена"));
    assert_eq!(
        desk.see(&format!("{filter}, equals: false")),
        yes("ФВЧ выключена")
    );
}

#[test]
fn checks_the_editor_cannot_count_say_so() {
    let (desk, _) = Desk::with_talk();
    for fields in [
        "type: fx, track: 1, name: Хорус",
        "type: fx, track: master, name: Хорус",
        "type: fx, track: 1, name: Эквалайзер, prop: position, before: Хорус",
        "type: fx, track: 1, name: Reverb, prop: param, param: Room size",
        "type: fx, track: 1, name: Гейт, prop: param, param: Ratio",
        "type: fx, track: 1, name: Гейт, prop: band, band: hpf",
        "type: envelope, track: 1, name: Pan",
        "type: envelope, track: master, prop: range, max: 6",
        "type: track, track: master, prop: pan, max: 0",
        "type: project, prop: tabs, equals: 1",
        "type: seen, what: paused",
        "type: render, prop: format, equals: wav",
    ] {
        let verdict = desk.verdict(fields);
        assert_eq!(verdict.ok, None, "{fields}");
        assert!(
            verdict.detail.starts_with("Studio пока не проверяет: "),
            "{fields}: {}",
            verdict.detail
        );
    }
}

#[test]
fn every_check_names_what_it_looks_at() {
    for (fields, target) in [
        ("type: item, track: 1, prop: count, equals: 1", "дорожка 1"),
        (
            "type: item, track: 1, prop: fadeIn, min: 0.05",
            "дорожка 1, элементы",
        ),
        (
            "type: item, track: Речь, item: first, prop: start",
            "дорожка «Речь», первый элемент",
        ),
        (
            "type: item, track: 1, item: last, prop: start",
            "дорожка 1, последний элемент",
        ),
        (
            "type: item, track: 1, item: 3, prop: start",
            "дорожка 1, элемент 3",
        ),
        ("type: gap, track: 1, max: 0.05", "дорожка 1, стыки"),
        ("type: overlap, track: 1, max: 0", "дорожка 1, перекрытия"),
        ("type: fx, track: 1, name: Эквалайзер", "Эквалайзер на дорожке 1"),
        ("type: envelope, track: 1", "огибающая Volume, дорожка 1"),
        ("type: marker, name: начало", "маркер «начало»"),
        ("type: marker, max: 4", "маркеры"),
        ("type: region, name: вступление", "регион «вступление»"),
        ("type: region, max: 4", "регионы"),
        ("type: track, prop: count, equals: 1", "дорожки проекта"),
        ("type: track, track: 2, prop: mute", "дорожка 2"),
        ("type: project, prop: saved", "проект"),
        ("type: action, name: Разрезать", "действия за шаг"),
        ("type: seen, what: playing", "что делали"),
        ("type: seen, what: mute, track: 1", "дорожка 1, что делали"),
        ("type: render, prop: exists", "готовый файл"),
        (
            "type: render, prop: dither, equals: 1",
            "настройки готового файла",
        ),
        ("type: result, prop: lufs, max: -14", "готовый файл (измерение)"),
        (
            "type: relative, a: { track: 1 }, b: { track: Музыка }, max: 0",
            "дорожка 1 − дорожка «Музыка»",
        ),
        ("type: source, track: 1", "запись на дорожке 1, что вырезано"),
        (
            "type: source, track: 1, prop: kept",
            "запись на дорожке 1, что оставлено",
        ),
        (
            "type: source, track: 1, prop: order",
            "запись на дорожке 1, порядок кусков",
        ),
    ] {
        assert_eq!(describe_target(&check(fields)), target, "{fields}");
    }
    // вердикт считается и для проверки, прочитанной из целого урока
    let lesson = common::lesson();
    let (desk, _) = Desk::with_talk();
    let verdict = evaluate(&lesson.steps[0].checks[1], &desk.context());
    assert_eq!((verdict.ok, verdict.value.as_str()), (Some(true), "1"));
}

#[test]
fn the_master_has_its_volume_and_mute_button() {
    let (mut desk, _) = Desk::with_talk();
    assert_eq!(desk.see("type: track, track: master, prop: exists"), yes("есть"));
    assert_eq!(
        desk.see("type: track, track: master, prop: vol, min: -0.5, max: 0.5"),
        yes("0,0 дБ")
    );
    assert_eq!(
        desk.see("type: track, track: master, prop: mute, equals: false"),
        yes("нет")
    );
    desk.apply(Action::SetMasterGain { gain_db: -3.0 });
    desk.apply(Action::SetMasterMute { mute: true });
    let vol = desk.verdict("type: track, track: master, prop: vol, min: -4.5, max: -1.5");
    assert_eq!((vol.ok, vol.value.as_str()), (Some(true), "−3,0 дБ"));
    assert_eq!(
        describe_target(&check("type: track, track: master, prop: vol")),
        "мастер"
    );
    assert_eq!(desk.see("type: track, track: master, prop: mute"), yes("да"));
    // дорожка при этом какой была, такой и осталась
    assert_eq!(
        desk.see("type: track, track: 1, prop: vol, min: -0.5, max: 0.5"),
        yes("0,0 дБ")
    );
    assert_eq!(desk.see("type: track, track: 1, prop: mute"), no("нет"));

    // что делали с мастером за шаг
    let muted = desk.verdict("type: seen, what: mute, track: master");
    assert_eq!(
        (muted.ok, muted.detail.as_str()),
        (Some(false), "кнопка M горела (мастер): хотя бы раз за этот шаг")
    );
    desk.seen.insert(Seen::MasterMute);
    assert_eq!(desk.see("type: seen, what: mute, track: master"), yes("да"));
    assert_eq!(desk.see("type: seen, what: mute, track: 1"), no("пока нет"));
    assert_eq!(desk.see("type: seen, what: vol, track: master"), no("пока нет"));
    desk.seen.insert(Seen::MasterVol);
    assert_eq!(desk.see("type: seen, what: vol, track: master"), yes("да"));

    // громкость мастера сравнивается с мастером преподавателя
    let near = "type: track, track: master, prop: vol, near: ref, tolerance: 1.5";
    assert_eq!(desk.verdict(near).ok, None, "решения ещё нет");
    desk.keep_as_reference();
    desk.apply(Action::SetMasterGain { gain_db: -4.0 });
    let verdict = desk.verdict(near);
    assert_eq!((verdict.ok, verdict.value.as_str()), (Some(true), "−4,0 дБ"));
    assert_eq!(verdict.detail, "±1,5 дБ от решения преподавателя (−3,0 дБ)");
    desk.apply(Action::SetMasterGain { gain_db: -6.0 });
    assert_eq!(desk.see(near), no("−6,0 дБ"));

    // соло и панорамы у мастера нет
    for fields in [
        "type: track, track: master, prop: solo",
        "type: seen, what: pan, track: master",
    ] {
        let verdict = desk.verdict(fields);
        assert_eq!(
            (verdict.ok, verdict.detail.as_str()),
            (
                None,
                "Studio пока не проверяет: у мастера в Studio только громкость, заглушение и эффекты"
            ),
            "{fields}"
        );
    }
}

#[test]
fn the_effects_of_the_master_are_checked_like_the_effects_of_a_track() {
    let (mut desk, _) = Desk::with_talk();
    let count = "type: track, track: master, prop: fxCount";
    assert_eq!(desk.see(&format!("{count}, equals: 0")), yes("0"));
    let exists = "type: fx, track: master, name: Limiter";
    let missing = desk.verdict(exists);
    assert_eq!(
        (missing.ok, missing.value.as_str(), missing.detail.as_str()),
        (Some(false), "нет", "на мастере нужен эффект «Лимитер»")
    );
    assert_eq!(describe_target(&check(exists)), "Лимитер на мастере");

    // лимитер дорожки — не лимитер мастера, и наоборот
    let of_track = add_effect(&mut desk, EffectType::Limiter);
    assert_eq!(desk.see(exists), no("нет"));
    let track = desk.track(0);
    desk.apply(Action::RemoveEffect {
        chain: track.into(),
        effect: of_track,
    });
    let mut add = |kind: EffectType| {
        desk.apply(Action::AddEffect {
            chain: ChainOf::Master,
            effect: kind.fresh(),
            index: None,
        })
        .effect
        .unwrap()
    };
    let eq = add(EffectType::Equalizer);
    let limiter = add(EffectType::Limiter);
    assert_eq!(desk.see(exists), yes("Лимитер"));
    assert_eq!(desk.see("type: fx, track: 1, name: Limiter"), no("нет"));
    assert_eq!(
        desk.see("type: track, track: 1, prop: fxCount, equals: 0"),
        yes("0")
    );
    let two = desk.verdict(&format!("{count}, equals: 2"));
    assert_eq!((two.ok, two.value.as_str()), (Some(true), "2"));

    // порядок, обход, полосы и параметры
    assert_eq!(
        desk.see("type: fx, track: master, name: EQ, prop: position, before: Limiter"),
        yes("Эквалайзер 1-й, Лимитер 2-й")
    );
    desk.apply(Action::SetEffectEnabled {
        chain: ChainOf::Master,
        effect: eq,
        enabled: false,
    });
    assert_eq!(
        desk.see("type: fx, track: master, name: EQ, prop: enabled"),
        no("в обходе")
    );
    desk.apply(Action::SetEqualizer {
        chain: ChainOf::Master,
        effect: eq,
        bands: vec![Band::new(BandKind::HighPass, 40.0)],
    });
    assert_eq!(
        desk.see("type: fx, track: master, name: EQ, prop: band, band: hpf, field: freq, max: 60"),
        yes("ФВЧ: 40 Гц")
    );
    desk.apply(Action::SetLimiter {
        chain: ChainOf::Master,
        effect: limiter,
        limiter: mixpilot_editor_core::Limiter {
            ceiling_db: -2.0,
            ..Default::default()
        },
    });
    let ceiling = "type: fx, track: master, name: Limiter, prop: param, param: Ceiling";
    assert_eq!(desk.see(&format!("{ceiling}, max: -1")), yes("Потолок: −2,0 дБ"));

    // как у преподавателя: сравнивается с его мастером
    let near = format!("{ceiling}, near: ref, tolerance: 0.5");
    assert_eq!(desk.verdict(&near).ok, None, "решения ещё нет");
    desk.keep_as_reference();
    assert_eq!(desk.see(&near).0, Some(true));
    desk.apply(Action::SetLimiter {
        chain: ChainOf::Master,
        effect: limiter,
        limiter: mixpilot_editor_core::Limiter {
            ceiling_db: -4.0,
            ..Default::default()
        },
    });
    let far = desk.verdict(&near);
    assert_eq!((far.ok, far.value.as_str()), (Some(false), "Потолок: −4,0 дБ"));
    assert!(far.detail.contains("решения преподавателя"), "{}", far.detail);
    assert_eq!(desk.see(&format!("{count}, near: ref, tolerance: 0.5")), yes("2"));
}

#[test]
fn the_recordings_of_the_items_lie_in_the_project_folder() {
    let inside = "type: project, prop: mediaInside, equals: true";
    let mut desk = Desk::new();
    assert_eq!(desk.see(inside), no("проект не сохранён"));
    desk.session
        .mark_saved(PathBuf::from("/students/ivan/урок/Беседа.mixproj"));
    assert_eq!(desk.see(inside), no("элементов нет"));
    let talk = desk.import("/lessons/media/talk.wav", 60.0, None);
    let verdict = desk.verdict(inside);
    assert_eq!(
        (verdict.ok, verdict.value.as_str()),
        (Some(false), "вне папки проекта: talk.wav")
    );
    assert_eq!(
        verdict.detail,
        "записи элементов лежат в папке проекта: Файл → Собрать записи в папку проекта"
    );
    assert_eq!(
        desk.see("type: project, prop: mediaInside, equals: false"),
        yes("вне папки проекта: talk.wav")
    );

    // записи собраны: проект берёт копии из своей папки; косая черта и буквы не важны
    let source = desk.project().sources[0].id;
    desk.apply(Action::CollectMedia {
        paths: vec![(source, r"\Students\Ivan\Урок\talk.wav".into())],
    });
    assert_eq!(desk.see(inside), yes("в папке проекта: talk.wav"));
    // подпапка проекта — тоже его папка
    desk.import("/students/ivan/урок/записи/music.wav", 30.0, None);
    assert_eq!(desk.see(inside), yes("в папке проекта: music.wav, talk.wav"));
    // соседняя папка с похожим именем — уже не папка проекта
    let near = desk.import("/students/ivan/урок-2/b.wav", 30.0, None);
    desk.import("/other/c.wav", 30.0, None);
    assert_eq!(desk.see(inside), no("вне папки проекта: c.wav, b.wav"));
    desk.import("/other/d.wav", 30.0, None);
    assert_eq!(desk.see(inside), no("вне папки проекта: c.wav, d.wav…"));

    // в счёт идут записи элементов на ленте: запись, от которой элементов не осталось, может
    // лежать где угодно
    let others: Vec<_> = (3..5).map(|track| desk.items(track)[0]).collect();
    desk.apply(Action::Delete {
        items: [vec![near], others].concat(),
        ripple: false,
    });
    assert_eq!(desk.project().sources.len(), 5);
    assert_eq!(desk.see(inside), yes("в папке проекта: music.wav, talk.wav"));
    let _ = talk;
}

#[test]
fn the_project_is_known_by_its_file_name() {
    let mut desk = Desk::new();
    for name in ["Беседа.mixproj", "Беседа.MIXPROJ"] {
        desk.session
            .mark_saved(PathBuf::from(format!("/students/ivan/урок/{name}")));
        // большие и маленькие буквы не различаются
        assert_eq!(
            desk.see(r"type: project, prop: file, matches: '^беседа.*\.mixproj$'"),
            yes(name)
        );
        assert_eq!(
            desk.see("type: project, prop: file, equals: беседа.mixproj"),
            yes(name)
        );
        assert_eq!(
            desk.see("type: project, prop: file, equals: другое.mixproj"),
            no(name)
        );
    }
}

#[test]
fn the_channel_mode_of_an_item_is_checked_by_word_or_number() {
    let (mut desk, talk) = Desk::with_talk();
    let mode = |equals: &str| format!("type: item, track: 1, prop: chanMode, equals: {equals}");
    assert_eq!(desk.see("type: item, track: 1, prop: chanMode"), yes("стерео"));
    assert_eq!(desk.see(&mode("mono-l")), no("стерео"));
    assert_eq!(desk.verdict(&mode("mono-l")).detail, "= моно L");
    desk.apply(Action::SetItemChannels {
        item: talk,
        channels: Channels::MonoLeft,
    });
    for equals in ["mono-l", "Mono-L", "3"] {
        assert_eq!(desk.see(&mode(equals)), yes("моно L"), "{equals}");
    }
    assert_eq!(desk.see(&mode("mono")), no("моно L"));
    assert_eq!(desk.verdict(&mode("mono")).detail, "= моно (сумма)");
    assert_eq!(desk.verdict(&mode("7")).detail, "= режим 7");

    // проверка всех элементов называет тот, у которого режим другой
    let right = desk.apply(Action::Split {
        items: vec![talk],
        at: secs(20.0),
    });
    assert_eq!(desk.see(&mode("mono-l")), yes("все 2 в норме"));
    desk.apply(Action::SetItemChannels {
        item: right.items[0],
        channels: Channels::Mono,
    });
    assert_eq!(
        desk.see(&mode("mono-l")),
        no("не в норме: элемент 2 моно (сумма)")
    );
}

#[test]
fn the_volume_envelope_is_checked_by_points_values_and_range() {
    let (mut desk, _) = Desk::with_talk();
    let track = desk.track(0);
    let count = "type: envelope, track: 1, name: Volume, prop: count, min: 2";
    assert_eq!(desk.see(count), no("0 точек"));
    assert_eq!(desk.verdict(count).detail, "не меньше 2");
    assert_eq!(
        desk.see("type: envelope, track: 1, prop: range, max: 12"),
        no("нет точек")
    );
    // точки на одно слово: две по краям на уровне, две внутри опущены
    for (pos, gain_db) in [(10.0, 0.0), (10.2, -6.0), (10.6, -7.5), (10.8, 0.0)] {
        desk.apply(Action::AddEnvelopePoint {
            track,
            pos: secs(pos),
            gain_db,
        });
    }
    assert_eq!(desk.see(count), yes("4 точки"));
    assert_eq!(
        desk.see("type: envelope, track: 1, name: громкость, prop: count, equals: 4"),
        yes("4 точки")
    );
    assert_eq!(
        desk.see("type: envelope, track: 1, prop: range, max: 12"),
        yes("7,5 дБ")
    );
    assert_eq!(
        desk.see("type: envelope, track: 1, prop: range, max: 6"),
        no("7,5 дБ")
    );
    assert_eq!(
        desk.see("type: envelope, track: 1, prop: value, min: -6"),
        no("не в норме: точка 3 (0:10,6) −7,5 дБ")
    );
    assert_eq!(
        desk.see("type: envelope, track: 1, prop: value, min: -12, max: 0"),
        yes("все 4 в норме")
    );
    // окно: только точки между from и to, края входят
    assert_eq!(
        desk.see("type: envelope, track: 1, prop: count, from: 10.2, to: 10.6, equals: 2"),
        yes("2 точки в окне 0:10,2–0:10,6")
    );
    assert_eq!(
        desk.see("type: envelope, track: 1, prop: count, from: 10.5"),
        yes("2 точки в окне 0:10,5–конец")
    );
    assert_eq!(
        desk.see("type: envelope, track: 1, prop: value, from: 10.6, to: 10.6, max: -7"),
        yes("−7,5 дБ")
    );
    assert_eq!(
        desk.see("type: envelope, track: 1, prop: range, from: 30, max: 12"),
        no("нет точек в окне 0:30,0–конец")
    );

    // число точек сравнивается с решением преподавателя
    let near = "type: envelope, track: 1, prop: count, near: ref, tolerance: 1";
    assert_eq!(desk.verdict(near).ok, None, "без решения сказать нельзя");
    desk.keep_as_reference();
    desk.apply(Action::ClearEnvelope { track });
    assert_eq!(desk.see(near), no("0 точек"));
    assert_eq!(desk.verdict(near).detail, "±1 от решения преподавателя (4)");
    desk.apply(Action::AddEnvelopePoint {
        track,
        pos: secs(1.0),
        gain_db: -3.0,
    });
    for pos in [2.0, 3.0] {
        desk.apply(Action::AddEnvelopePoint {
            track,
            pos: secs(pos),
            gain_db: 0.0,
        });
    }
    assert_eq!(desk.see(near), yes("3 точки"));
    // с окном и у решения считаются только точки в нём: у преподавателя их там две
    let late = "type: envelope, track: 1, prop: count, from: 10.5, near: ref, tolerance: 2";
    assert_eq!(desk.see(late), yes("0 точек в окне 0:10,5–конец"));
    assert_eq!(desk.verdict(late).detail, "±2 от решения преподавателя (2)");

    // чего нет, о том и сказано
    assert_eq!(
        desk.see("type: envelope, track: 2, prop: count, min: 2"),
        no("нет дорожки")
    );
    assert_eq!(describe_target(&check(count)), "огибающая Volume, дорожка 1");
}
