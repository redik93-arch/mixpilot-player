//! «Показать решение»: где решение преподавателя встаёт на ленте ученика, как оно описано
//! словами и когда занятие его показывает.

mod common;

use common::{changed, cut, parse, secs, teacher_project, Class, Desk};
use mixpilot_editor_core::{
    Action, Band, BandKind, ChainOf, Channels, EffectKind, EffectType, EnvPoint, Equalizer, Fade, FadeShape,
    ItemId, Project,
};
use mixpilot_editor_lesson::ghost::{describe, ghost, GhostEnvelope, GhostItem, GhostMarker};
use mixpilot_editor_lesson::session::{failed_checks, Hint, Regime};
use std::sync::Arc;

/// Стол ученика в начале урока: запись целиком на дорожке «Речь».
fn student() -> (Desk, ItemId) {
    let (mut desk, talk) = Desk::with_talk();
    let track = desk.track(0);
    desk.apply(Action::RenameTrack {
        track,
        name: "Речь".into(),
    });
    (desk, talk)
}

/// Где стоят элементы решения на ленте ученика: дорожка, начало, длина, найден ли этот кусок
/// записи у ученика.
fn places(student: &Project, reference: &Project) -> Vec<(usize, f64, f64, bool)> {
    ghost(student, reference)
        .items
        .iter()
        .map(|item| {
            (
                item.track,
                item.pos.as_secs_f64(),
                item.len.as_secs_f64(),
                item.mapped,
            )
        })
        .collect()
}

/// Первая проверка шага «Убери лишнее» сравнивает с преподавателем: шаг открыт, решение записано.
fn at_cut(regime: Regime) -> Class {
    let mut class = Class::new(regime);
    class.answer_step(&[Some(0)]).unwrap();
    class.next().unwrap();
    assert_eq!(class.run.step().id, "cut");
    class.run.set_reference(Some(teacher_project()), None);
    class
}

fn solution_events(class: &Class) -> Vec<(String, bool)> {
    class
        .run
        .events()
        .iter()
        .filter(|event| event["type"] == "solution")
        .map(|event| {
            (
                event["step"].as_str().unwrap().to_string(),
                event["forced"].as_bool().unwrap(),
            )
        })
        .collect()
}

#[test]
fn the_solution_stands_where_the_same_piece_of_the_recording_sounds() {
    // преподаватель оставил от записи куски 1,5–10 с и 12–20,5 с и сдвинул второй к первому
    let teacher = teacher_project();
    let (mut desk, talk) = student();
    // ученик ещё не резал: решение показывает, какие куски записи оставить
    assert_eq!(
        places(desk.project(), &teacher),
        [(0, 1.5, 8.5, true), (0, 12.0, 8.5, true)]
    );
    assert_eq!(
        ghost(desk.project(), &teacher).items[0],
        GhostItem {
            track: 0,
            pos: secs(1.5),
            len: secs(8.5),
            fade_in: Fade::default(),
            fade_out: Fade::default(),
            mapped: true,
        }
    );
    assert_eq!(ghost(desk.project(), &teacher).items[1].end(), secs(20.5));

    // ученик подрезает начало: звук остался на месте, и решение стоит там же
    desk.apply(Action::TrimStart {
        item: talk,
        to: secs(1.0),
    });
    assert_eq!(
        places(desk.project(), &teacher),
        [(0, 1.5, 8.5, true), (0, 12.0, 8.5, true)]
    );
    // а когда он несёт элемент по ленте, решение едет вместе с записью
    desk.apply(Action::Move {
        items: vec![talk],
        delta: secs(5.0),
        track_delta: 0,
    });
    assert_eq!(
        places(desk.project(), &teacher),
        [(0, 6.5, 8.5, true), (0, 17.0, 8.5, true)]
    );
}

#[test]
fn after_the_student_has_cut_the_solution_shows_how_far_off_each_edge_is() {
    let teacher = teacher_project();
    let (mut desk, talk) = student();
    // ученик начал на 0,1 с позже преподавателя, вырезал на 0,1 с меньше и кончил на 0,1 с раньше
    cut(&mut desk, talk, 1.6, (10.1, 12.0), 20.4);
    let own: Vec<(f64, f64)> = desk.project().tracks[0]
        .items
        .iter()
        .map(|item| (item.pos.as_secs_f64(), item.end().as_secs_f64()))
        .collect();
    assert_eq!(own, [(1.6, 10.1), (10.1, 18.5)]);
    // первый кусок преподавателя начинается на 0,1 с левее элемента ученика и на 0,1 с раньше
    // кончается; второй начинается там же, где у ученика, и на 0,1 с длиннее
    assert_eq!(
        places(desk.project(), &teacher),
        [(0, 1.5, 8.5, true), (0, 10.1, 8.5, true)]
    );
}

#[test]
fn a_piece_the_student_does_not_have_stands_where_the_teacher_has_it() {
    let teacher = teacher_project();
    let (mut desk, talk) = student();
    // от записи осталась вторая половина: ни одного куска преподавателя в ней нет
    desk.apply(Action::TrimStart {
        item: talk,
        to: secs(30.0),
    });
    assert_eq!(
        places(desk.project(), &teacher),
        [(0, 1.5, 8.5, false), (0, 10.0, 8.5, false)]
    );

    // элемент ученика начинается ровно там, где кончается первый кусок преподавателя: общего
    // звука у них нет, и первый кусок стоит на месте преподавателя, а второй найден
    let (mut desk, talk) = student();
    desk.apply(Action::TrimStart {
        item: talk,
        to: secs(10.0),
    });
    assert_eq!(
        places(desk.project(), &teacher),
        [(0, 1.5, 8.5, false), (0, 12.0, 8.5, true)]
    );

    // на дорожке ничего нет
    let (mut desk, talk) = student();
    desk.apply(Action::Delete {
        items: vec![talk],
        ripple: false,
    });
    assert_eq!(
        places(desk.project(), &teacher),
        [(0, 1.5, 8.5, false), (0, 10.0, 8.5, false)]
    );
}

#[test]
fn of_several_pieces_the_one_with_most_of_the_sound_carries_the_solution() {
    let teacher = teacher_project();
    let (mut desk, talk) = student();
    // запись разрезана на 5-й секунде, правая часть унесена на 10 с вправо. Первый кусок
    // преподавателя (1,5–10 с) лежит в обеих частях, в правой его больше: решение стоит по ней
    let right = desk
        .apply(Action::Split {
            items: vec![talk],
            at: secs(5.0),
        })
        .items[0];
    desk.apply(Action::Move {
        items: vec![right],
        delta: secs(10.0),
        track_delta: 0,
    });
    assert_eq!(
        places(desk.project(), &teacher),
        [(0, 11.5, 8.5, true), (0, 22.0, 8.5, true)]
    );

    // разрез ровно посередине куска преподавателя: поровну в обеих частях, берётся та, что на
    // ленте раньше
    let (mut desk, talk) = student();
    let right = desk
        .apply(Action::Split {
            items: vec![talk],
            at: secs(5.75),
        })
        .items[0];
    desk.apply(Action::Move {
        items: vec![right],
        delta: secs(10.0),
        track_delta: 0,
    });
    assert_eq!(places(desk.project(), &teacher)[0], (0, 1.5, 8.5, true));
    // левую часть унесли за правую: теперь раньше стоит правая
    desk.apply(Action::Move {
        items: vec![talk],
        delta: secs(100.0),
        track_delta: 0,
    });
    assert_eq!(places(desk.project(), &teacher)[0], (0, 11.5, 8.5, true));
    // «раньше на ленте» не зависит от порядка, в каком элементы лежат в файле проекта
    let mut shuffled = desk.project().clone();
    Arc::make_mut(&mut shuffled.tracks[0]).items.reverse();
    assert_eq!(places(&shuffled, &teacher)[0], (0, 11.5, 8.5, true));
}

#[test]
fn the_recording_is_known_by_its_file_name() {
    let teacher = teacher_project();
    // у ученика запись лежит в другой папке, и имя набрано другими буквами
    let mut desk = Desk::new();
    desk.import("C:\\Работы\\Иван Петров\\TALK.WAV", 60.0, None);
    assert_eq!(
        places(desk.project(), &teacher),
        [(0, 1.5, 8.5, true), (0, 12.0, 8.5, true)]
    );
    // другая запись с теми же местами: это не тот звук
    let mut desk = Desk::new();
    desk.import("/lessons/media/talk-2.wav", 60.0, None);
    assert_eq!(
        places(desk.project(), &teacher),
        [(0, 1.5, 8.5, false), (0, 10.0, 8.5, false)]
    );
}

#[test]
fn a_recording_the_project_does_not_name_matches_nothing() {
    // в проектах потерялось, из каких записей элементы: неизвестная запись ученика не та же, что
    // неизвестная запись преподавателя, и решение стоит там, где у преподавателя
    let mut teacher = teacher_project();
    let (desk, _) = student();
    let mut own = desk.project().clone();
    teacher.sources.clear();
    own.sources.clear();
    assert_eq!(
        places(&own, &teacher),
        [(0, 1.5, 8.5, false), (0, 10.0, 8.5, false)]
    );
}

#[test]
fn the_teachers_track_is_found_by_name_and_then_by_number() {
    let teacher = teacher_project();
    // у ученика сверху дорожка с музыкой, «Речь» вторая: решение стоит на ней и только на ней
    let mut desk = Desk::new();
    desk.import("/lessons/media/music.wav", 30.0, None);
    desk.import("/lessons/media/talk.wav", 60.0, None);
    for (index, name) in ["Музыка", " речь "].into_iter().enumerate() {
        let track = desk.track(index);
        desk.apply(Action::RenameTrack {
            track,
            name: name.into(),
        });
    }
    assert_eq!(
        places(desk.project(), &teacher),
        [(1, 1.5, 8.5, true), (1, 12.0, 8.5, true)]
    );

    // имя дорожки ученик поменял: дорожка преподавателя берётся по номеру
    let track = desk.track(1);
    desk.apply(Action::RenameTrack {
        track,
        name: "Голос".into(),
    });
    let track = desk.track(0);
    desk.apply(Action::RemoveTrack { track });
    assert_eq!(
        places(desk.project(), &teacher),
        [(0, 1.5, 8.5, true), (0, 12.0, 8.5, true)]
    );

    // две дорожки ученика с одним именем: решение нарисовано один раз, на первой
    let (mut desk, _) = student();
    desk.import("/lessons/media/talk.wav", 60.0, None);
    let track = desk.track(1);
    desk.apply(Action::RenameTrack {
        track,
        name: "Речь".into(),
    });
    assert_eq!(
        places(desk.project(), &teacher),
        [(0, 1.5, 8.5, true), (0, 12.0, 8.5, true)]
    );
    // у ученика дорожек нет вовсе
    assert_eq!(ghost(&Project::new(48_000), &teacher).items, []);

    // дорожка без имени ищется по номеру, даже если у преподавателя тоже есть дорожка без имени
    let (mut two, talk) = student();
    cut(&mut two, talk, 1.5, (10.0, 12.0), 20.5);
    two.import("/lessons/media/music.wav", 30.0, None);
    let track = two.track(1);
    two.apply(Action::RenameTrack {
        track,
        name: String::new(),
    });
    let (mut desk, _) = student();
    let track = desk.track(0);
    desk.apply(Action::RenameTrack {
        track,
        name: String::new(),
    });
    assert_eq!(two.project().tracks[1].name, "");
    assert_eq!(
        places(desk.project(), two.project()),
        [(0, 1.5, 8.5, true), (0, 12.0, 8.5, true)]
    );
}

#[test]
fn fades_and_markers_of_the_teacher_come_with_the_solution() {
    let (mut teacher, talk) = student();
    cut(&mut teacher, talk, 1.5, (10.0, 12.0), 20.5);
    let items = teacher.items(0);
    teacher.apply(Action::SetFadeIn {
        item: items[0],
        len: secs(0.02),
        shape: FadeShape::Linear,
    });
    teacher.apply(Action::SetFadeOut {
        item: items[1],
        len: secs(1.5),
        shape: FadeShape::Smooth,
    });
    teacher.apply(Action::AddMarker {
        pos: secs(1.5),
        name: "начало".into(),
    });
    teacher.apply(Action::AddRegion {
        from: secs(1.5),
        to: secs(5.0),
        name: "вступление".into(),
    });
    let (desk, _) = student();
    let ghost = ghost(desk.project(), teacher.project());
    assert_eq!(
        (ghost.items[0].fade_in, ghost.items[0].fade_out),
        (
            Fade {
                len: secs(0.02),
                shape: FadeShape::Linear
            },
            Fade::default()
        )
    );
    assert_eq!(
        ghost.items[1].fade_out,
        Fade {
            len: secs(1.5),
            shape: FadeShape::Smooth
        }
    );
    // маркеры преподавателя стоят на своих местах на ленте, где бы ни была запись ученика
    assert_eq!(
        ghost.markers,
        [
            GhostMarker {
                name: "начало".into(),
                pos: secs(1.5),
                end: None,
            },
            GhostMarker {
                name: "вступление".into(),
                pos: secs(1.5),
                end: Some(secs(5.0)),
            },
        ]
    );
}

#[test]
fn the_solution_is_told_in_words_and_numbers() {
    assert_eq!(
        describe(&teacher_project()),
        [
            "Из записи взято с 0:01,5 по 0:10,0. На ленте стоит с 0:01,5. Фейдов нет.",
            "Из записи взято с 0:12,0 по 0:20,5. На ленте стоит с 0:10,0. Фейдов нет.",
        ]
    );

    let (mut teacher, talk) = student();
    cut(&mut teacher, talk, 1.5, (10.0, 12.0), 20.5);
    let items = teacher.items(0);
    teacher.apply(Action::SetFadeIn {
        item: items[0],
        len: secs(0.02),
        shape: FadeShape::Linear,
    });
    teacher.apply(Action::SetItemMute {
        item: items[0],
        mute: true,
    });
    teacher.apply(Action::SetFadeOut {
        item: items[1],
        len: secs(1.5),
        shape: FadeShape::Smooth,
    });
    teacher.apply(Action::SetItemGain {
        item: items[1],
        gain_db: -3.0,
    });
    teacher.apply(Action::SetItemChannels {
        item: items[1],
        channels: Channels::MonoLeft,
    });
    teacher.apply(Action::AddRegion {
        from: secs(1.5),
        to: secs(5.0),
        name: "вступление".into(),
    });
    teacher.apply(Action::AddMarker {
        pos: secs(7.0),
        name: String::new(),
    });
    teacher.apply(Action::AddMarker {
        pos: secs(1.5),
        name: "начало".into(),
    });
    assert_eq!(
        describe(teacher.project()),
        [
            "Из записи взято с 0:01,5 по 0:10,0. На ленте стоит с 0:01,5. Фейд в начале 20 мс. Заглушён.",
            "Из записи взято с 0:12,0 по 0:20,5. На ленте стоит с 0:10,0. Фейд в конце 1,50 с (форма «Плавная»). \
             Громкость −3,0 дБ. Каналы: моно L.",
            "Регион «вступление» с 0:01,5 по 0:05,0.",
            "Маркер «начало» на 0:01,5.",
            "Маркер без имени на 0:07,0.",
        ]
    );

    // оба фейда у одного элемента, вторая дорожка с другой записью: названы и дорожка, и запись
    teacher.apply(Action::SetFadeIn {
        item: items[1],
        len: secs(0.5),
        shape: FadeShape::Fast,
    });
    teacher.import("/lessons/media/music.wav", 30.0, None);
    let lines = describe(teacher.project());
    assert_eq!(
        lines[1],
        "Дорожка 1. Из записи talk.wav взято с 0:12,0 по 0:20,5. На ленте стоит с 0:10,0. \
         Фейд в начале 500 мс (форма «Быстрая»), в конце 1,50 с (форма «Плавная»). Громкость −3,0 дБ. \
         Каналы: моно L."
    );
    assert_eq!(
        lines[2],
        "Дорожка 2. Из записи music.wav взято с 0:00,0 по 0:30,0. На ленте стоит с 0:00,0. Фейдов нет."
    );
    assert_eq!(describe(&Project::new(48_000)), [] as [&str; 0]);

    // мастер назван последним и только тогда, когда его трогали
    let mut master = Desk::new();
    master.apply(Action::SetMasterGain { gain_db: -3.0 });
    assert_eq!(describe(master.project()), ["Мастер: громкость −3,0 дБ."]);
    master.apply(Action::SetMasterMute { mute: true });
    assert_eq!(
        describe(master.project()),
        ["Мастер заглушён, громкость −3,0 дБ."]
    );
    master.apply(Action::SetMasterGain { gain_db: 0.0 });
    assert_eq!(describe(master.project()), ["Мастер заглушён."]);
    // эффекты мастера — перед громкостью: так через мастер идёт звук
    let mut add = |kind: EffectType| {
        master
            .apply(Action::AddEffect {
                chain: ChainOf::Master,
                effect: kind.fresh(),
                index: None,
            })
            .effect
            .unwrap()
    };
    let compressor = add(EffectType::Compressor);
    add(EffectType::Limiter);
    master.apply(Action::SetEffectEnabled {
        chain: ChainOf::Master,
        effect: compressor,
        enabled: false,
    });
    let told = describe(master.project());
    assert_eq!(told.len(), 3, "{told:?}");
    assert!(
        told[0].starts_with("Мастер. Эффект 1, Компрессор (в обходе): "),
        "{}",
        told[0]
    );
    assert!(
        told[1].starts_with("Мастер. Эффект 2, Лимитер: потолок "),
        "{}",
        told[1]
    );
    assert_eq!(told[2], "Мастер заглушён.");
    let mut with_items = teacher.project().clone();
    with_items.master.gain_db = -1.5;
    assert_eq!(
        describe(&with_items).last().map(String::as_str),
        Some("Мастер: громкость −1,5 дБ.")
    );

    // решение рассказано по порядку на ленте, в каком бы порядке оно ни лежало в файле
    let mut shuffled = teacher.project().clone();
    Arc::make_mut(&mut shuffled.tracks[0]).items.reverse();
    shuffled.markers.reverse();
    assert_eq!(describe(&shuffled), lines);
}

#[test]
fn the_teachers_effects_are_told_in_chain_order() {
    let (mut teacher, _) = student();
    let track = teacher.track(0);
    let eq = EffectKind::Equalizer(Equalizer {
        bands: vec![
            Band::new(BandKind::HighPass, 100.0),
            Band::new(BandKind::Notch, 2870.0),
        ],
    });
    teacher.apply(Action::AddEffect {
        chain: track.into(),
        effect: eq,
        index: None,
    });
    let gate = teacher
        .apply(Action::AddEffect {
            chain: track.into(),
            effect: EffectType::Gate.fresh(),
            index: None,
        })
        .effect
        .unwrap();
    teacher.apply(Action::SetEffectEnabled {
        chain: track.into(),
        effect: gate,
        enabled: false,
    });
    teacher.apply(Action::AddEffect {
        chain: track.into(),
        effect: EffectType::Denoise.fresh(),
        index: Some(1),
    });
    assert_eq!(
        describe(teacher.project()),
        [
            "Из записи взято с 0:00,0 по 1:00,0. На ленте стоит с 0:00,0. Фейдов нет.",
            "Эффект 1, Эквалайзер: ФВЧ 100 Гц; Вырез 2,87 кГц, 0,10 окт.",
            "Эффект 2, Шумоподавление: без отпечатка, глубина 18,0 дБ, порог +6,0 дБ.",
            "Эффект 3, Гейт (в обходе): порог −45,0 дБ, восстановление 200 мс.",
        ]
    );

    // дорожка без элементов, но с эффектом, тоже в счёт: строки называют дорожку
    teacher.apply(Action::AddTrack {
        name: String::new(),
        index: None,
    });
    let empty = teacher.track(1);
    teacher.apply(Action::AddEffect {
        chain: empty.into(),
        effect: EffectType::Equalizer.fresh(),
        index: None,
    });
    let lines = describe(teacher.project());
    assert_eq!(
        lines[1],
        "Дорожка 1. Эффект 1, Эквалайзер: ФВЧ 100 Гц; Вырез 2,87 кГц, 0,10 окт."
    );
    assert_eq!(
        lines.last().map(String::as_str),
        Some("Дорожка 2. Эффект 1, Эквалайзер: без полос.")
    );
}

#[test]
fn the_solution_opens_after_enough_failed_checks() {
    let mut class = Class::new(Regime::Learn);
    class.answer_step(&[Some(0)]).unwrap();
    class.next().unwrap();
    // решение преподавателя не записано: предлагать нечего
    assert!(!class.run.solution_offered());
    assert_eq!(
        class.show_solution(false).unwrap_err(),
        "решение преподавателя для этого урока ещё не записано"
    );
    assert_eq!(
        class.show_solution(true).unwrap_err(),
        "решение преподавателя для этого урока ещё не записано"
    );

    class.run.set_reference(Some(teacher_project()), None);
    // записано: кнопка есть, но закрыта, пока ученик не попробовал сам столько раз, сколько
    // просит урок (в выдуманном уроке три)
    assert!(class.run.solution_offered());
    assert!(!class.run.can_show_solution());
    assert_eq!(
        class.show_solution(false).unwrap_err(),
        "решение откроется после 3 неудачных проверок шага, пока неудачных 0"
    );
    class.check(None);
    class.check(None);
    assert!(!class.run.can_show_solution());
    assert_eq!(
        class.show_solution(false).unwrap_err(),
        "решение откроется после 3 неудачных проверок шага, пока неудачных 2"
    );
    assert!(!class.run.solution_shown());
    assert!(!class.run.step().solution);
    assert_eq!(solution_events(&class), []);
    // подсказок у шага нет: пока решение закрыто, «Подсказка» отправляет к проверкам
    assert_eq!(
        class.hint().unwrap(),
        Hint::Nothing(
            "Подсказок больше нет. Нажми «Проверить»: невыполненные строки скажут, что именно не так.".into()
        )
    );

    class.check(None);
    assert_eq!(class.run.step().failures, 3);
    assert!(class.run.can_show_solution());
    // а теперь называет кнопку
    assert_eq!(
        class.hint().unwrap(),
        Hint::Nothing(
            "Подсказок больше нет. Можно посмотреть решение преподавателя: кнопка «Показать решение».".into()
        )
    );
    class.desk.cursor = 4.25;
    class.show_solution(false).unwrap();
    assert!(class.run.solution_shown());
    assert!(class.run.step().solution);
    assert_eq!(solution_events(&class), [("cut".to_string(), false)]);
    let event = class.run.events().last().unwrap();
    assert_eq!((&event["attempt"], &event["pos"]), (&3.into(), &4.25.into()));

    // показанное второй раз не показывается и в лог второй раз не идёт
    class.show_solution(false).unwrap();
    class.show_solution(true).unwrap();
    assert_eq!(solution_events(&class).len(), 1);

    // убрали с ленты: в отчёте шаг остаётся шагом, на котором решение смотрели
    class.run.hide_solution();
    assert!(!class.run.solution_shown());
    assert!(class.run.step().solution);
    assert!(class.run.can_show_solution());
    class.show_solution(false).unwrap();
    assert_eq!(solution_events(&class).len(), 2);
}

#[test]
fn the_solution_is_put_away_with_its_step() {
    let mut class = at_cut(Regime::Learn);
    for _ in 0..3 {
        class.check(None);
    }
    class.show_solution(false).unwrap();
    // шаг сделан, открыт следующий: решение к нему просят заново, и неудачные проверки у него свои
    class.solve_cut();
    class.next().unwrap();
    assert_eq!(class.run.step().id, "export");
    assert!(!class.run.solution_shown());
    assert!(class.run.solution_offered());
    assert!(!class.run.can_show_solution());
    assert!(class.run.steps()[1].solution);
    assert!(!class.run.step().solution);

    // преподаватель стёр решение, пока оно было на ленте: показывать нечего
    let mut class = at_cut(Regime::Learn);
    class.show_solution(true).unwrap();
    class.run.set_reference(None, None);
    assert!(!class.run.solution_shown());
    assert!(!class.run.solution_offered());
    // записал заново: показанное осталось бы показанным
    let mut class = at_cut(Regime::Learn);
    class.show_solution(true).unwrap();
    class.run.set_reference(Some(teacher_project()), None);
    assert!(class.run.solution_shown());

    // урок закрыт: на ленте решения нет, и показать его уже нельзя
    class.finish("урок закрыт");
    assert!(!class.run.solution_shown());
    assert!(!class.run.solution_offered());
    for force in [false, true] {
        assert_eq!(class.show_solution(force).unwrap_err(), "урок не идёт");
    }
    assert_eq!(solution_events(&class).len(), 1);
}

#[test]
fn the_teacher_shows_the_solution_at_once_and_the_exam_never_does() {
    // преподаватель показывает решение, не дожидаясь неудачных проверок
    let mut class = at_cut(Regime::Learn);
    assert_eq!(class.run.step().failures, 0);
    class.show_solution(true).unwrap();
    assert!(class.run.solution_shown());
    assert_eq!(solution_events(&class), [("cut".to_string(), true)]);

    // на экзамене кнопки нет, сколько бы проверок ни было неудачных
    let mut exam = at_cut(Regime::Exam);
    for _ in 0..4 {
        exam.check(None);
    }
    assert_eq!(exam.run.step().failures, 4);
    assert!(!exam.run.solution_offered());
    assert!(!exam.run.can_show_solution());
    assert_eq!(
        exam.show_solution(false).unwrap_err(),
        "на экзамене решение не показывается"
    );
    assert!(!exam.run.solution_shown());
    // преподаватель может показать его и там: в логе это видно
    exam.show_solution(true).unwrap();
    assert!(exam.run.solution_shown());
    assert_eq!(solution_events(&exam), [("cut".to_string(), true)]);

    // в «Практике» правило то же, что в «Обучении»
    let mut practice = at_cut(Regime::Practice);
    assert!(practice.run.solution_offered());
    assert!(practice.show_solution(false).is_err());
    for _ in 0..3 {
        practice.check(None);
    }
    practice.show_solution(false).unwrap();
}

#[test]
fn a_lesson_may_open_the_solution_from_the_start() {
    let lesson = parse(&changed("solutionAfter: 3", "solutionAfter: 0")).unwrap();
    let mut class = Class::with_lesson(lesson, Regime::Learn);
    class.run.set_reference(Some(teacher_project()), None);
    assert!(class.run.can_show_solution());
    class.show_solution(false).unwrap();
    assert_eq!(solution_events(&class), [("listen".to_string(), false)]);

    // одна неудачная проверка
    let lesson = parse(&changed("solutionAfter: 3", "solutionAfter: 1")).unwrap();
    let mut class = Class::with_lesson(lesson, Regime::Learn);
    class.answer_step(&[Some(0)]).unwrap();
    class.next().unwrap();
    class.run.set_reference(Some(teacher_project()), None);
    assert_eq!(
        class.show_solution(false).unwrap_err(),
        "решение откроется после 1 неудачной проверки шага, пока неудачных 0"
    );
    class.check(None);
    class.show_solution(false).unwrap();
}

#[test]
fn failed_checks_are_counted_in_russian() {
    let said: Vec<String> = [0, 1, 2, 5, 11, 21, 22, 101, 111]
        .into_iter()
        .map(failed_checks)
        .collect();
    assert_eq!(
        said,
        [
            "0 неудачных проверок",
            "1 неудачной проверки",
            "2 неудачных проверок",
            "5 неудачных проверок",
            "11 неудачных проверок",
            "21 неудачной проверки",
            "22 неудачных проверок",
            "101 неудачной проверки",
            "111 неудачных проверок",
        ]
    );
}

#[test]
fn the_teachers_volume_envelope_comes_with_the_solution() {
    let (mut teacher, _) = student();
    let speech = teacher.track(0);
    let words = [(10.0, 0.0), (10.2, -6.0), (10.6, -7.5), (10.8, 0.0)];
    for (pos, gain_db) in words {
        teacher.apply(Action::AddEnvelopePoint {
            track: speech,
            pos: secs(pos),
            gain_db,
        });
    }
    let points: Vec<EnvPoint> = words
        .iter()
        .map(|&(pos, gain_db)| EnvPoint {
            pos: secs(pos),
            gain_db,
        })
        .collect();
    // огибающая стоит на дорожке ученика, которая досталась дорожке преподавателя, на своих местах
    let (mut desk, _) = student();
    desk.import("/lessons/media/music.wav", 30.0, None);
    let music = desk.track(1);
    desk.apply(Action::RenameTrack {
        track: music,
        name: "Музыка".into(),
    });
    desk.apply(Action::RemoveTrack { track: desk.track(0) });
    let speech_again = desk.apply(Action::AddTrack {
        name: "Речь".into(),
        index: None,
    });
    assert!(speech_again.track.is_some());
    assert_eq!(
        ghost(desk.project(), teacher.project()).envelopes,
        [GhostEnvelope {
            track: 1,
            points: points.clone(),
        }]
    );
    let (plain, _) = student();
    assert_eq!(
        ghost(plain.project(), teacher.project()).envelopes,
        [GhostEnvelope { track: 0, points }]
    );

    // словами: после элементов своей дорожки, все точки по порядку
    assert_eq!(
        describe(teacher.project()),
        [
            "Из записи взято с 0:00,0 по 1:00,0. На ленте стоит с 0:00,0. Фейдов нет.",
            "Огибающая громкости, 4 точки: 0:10,0 0,0 дБ; 0:10,2 −6,0 дБ; 0:10,6 −7,5 дБ; 0:10,8 0,0 дБ.",
        ]
    );
    // длинная огибающая перечисляется не вся, а на второй дорожке названа её дорожка
    let mut long = Desk::new();
    long.import("/lessons/media/talk.wav", 60.0, None);
    let empty = long
        .apply(Action::AddTrack {
            name: String::new(),
            index: None,
        })
        .track
        .unwrap();
    for k in 0..11 {
        long.apply(Action::AddEnvelopePoint {
            track: empty,
            pos: secs(k as f64),
            gain_db: if k % 2 == 0 { 0.0 } else { 3.0 },
        });
    }
    assert_eq!(
        describe(long.project())[1],
        "Дорожка 2. Огибающая громкости, 11 точек: 0:00,0 0,0 дБ; 0:01,0 +3,0 дБ; 0:02,0 0,0 дБ; \
         0:03,0 +3,0 дБ; 0:04,0 0,0 дБ; 0:05,0 +3,0 дБ; 0:06,0 0,0 дБ; 0:07,0 +3,0 дБ; и ещё 3."
    );
}
