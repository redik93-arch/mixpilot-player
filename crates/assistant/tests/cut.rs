//! Нарезка: план становится дорожками проекта, а правки руками возвращаются в план.

mod common;

use common::{line_at, service, Service};
use mixpilot_assistant::cut::{Laid, Tape, REMOVED};
use mixpilot_assistant::hearing::Hearing;
use mixpilot_assistant::map::Map;
use mixpilot_assistant::plan::Plan;
use mixpilot_editor_core::{
    Action, EffectType, Fade, FadeShape, Item, NewItem, Outcome, Project, SourceId, Time, Track, TrackId,
};
use serde_json::{json, Value};

const RATE: u32 = 48_000;

fn secs(seconds: f64) -> Time {
    Time::from_secs_f64(seconds)
}

/// Проект с записью и всё, что о ней знает помощник.
struct Work {
    project: Project,
    tape: Tape,
    heard: Vec<(SourceId, Hearing)>,
    map: Map,
}

impl Work {
    /// Файлы рекордера лежат на одной дорожке друг за другом.
    fn new(files: &[Service], goes_on: bool) -> Work {
        let mut project = Project::new(RATE);
        apply(
            &mut project,
            Action::AddTrack {
                name: "До".into(),
                index: None,
            },
        );
        let (mut track, mut pos) = (None, Time::ZERO);
        let mut heard = Vec::new();
        for (n, file) in files.iter().enumerate() {
            let hearing = file.hearing();
            let outcome = apply(
                &mut project,
                Action::ImportFile {
                    path: format!("/записи/служение {}.wav", n + 1),
                    sample_rate: RATE,
                    channels: 2,
                    frames: (hearing.seconds * f64::from(RATE)).round() as u64,
                    track,
                    pos,
                },
            );
            track = outcome.track;
            pos = project.end();
            heard.push((outcome.source.expect("запись"), hearing));
        }
        let track = track.expect("дорожка");
        let tape = Tape::of(&project, track, |_, _| goes_on).expect("запись на дорожке");
        let mut work = Work {
            project,
            tape,
            heard,
            map: Map::default(),
        };
        work.map = work
            .tape
            .map(|source| work.heard.iter().find(|(id, _)| *id == source).map(|(_, h)| h));
        work
    }

    fn plan(&self, numbers: Value, removed: Value) -> Plan {
        let made = Plan::propose(&self.map, &json!({"numbers": numbers, "removed": removed}));
        made.expect("план принят").plan
    }

    /// План маленького служения: песня, хор, проповедь.
    fn usual(&self) -> Plan {
        let line = |seconds| line_at(&self.map, seconds);
        self.plan(
            json!([
                {"kind": "Общее пение", "title": "Первый снег", "from_line": line(30.0), "to_line": line(66.0)},
                {"kind": "Хор", "title": "Утро", "from_line": line(97.0), "to_line": line(143.0)},
                {"kind": "Слово", "from_line": line(152.0), "to_line": line(208.0),
                 "first_words": "Сегодня поговорим", "last_words": "хотел сказать"},
            ]),
            json!([{"what": "Молитва", "from_line": line(75.0), "to_line": line(89.0)}]),
        )
    }

    fn cut(&mut self, plan: &Plan, before: Option<(&Plan, &Laid)>) -> Laid {
        let action = self.tape.cut(&self.project, &self.map, plan, before);
        let outcome = apply(&mut self.project, action);
        assert_eq!(self.project.validate(), Ok(()));
        Laid::new(plan, &outcome.tracks)
    }

    /// Правка словами: сначала в план возвращается сделанное руками.
    fn edit(&mut self, plan: &Plan, laid: &Laid, changes: Value) -> (Plan, Laid) {
        let now = self.tape.follow(&self.project, plan, laid);
        let made = now
            .edit(&self.map, &json!({ "changes": changes }))
            .expect("правка принята");
        let laid = self.cut(&made.plan, Some((&now, laid)));
        (made.plan, laid)
    }

    fn names(&self) -> Vec<&str> {
        self.project
            .tracks
            .iter()
            .map(|track| track.name.as_str())
            .collect()
    }

    fn track(&self, id: Option<TrackId>) -> &Track {
        self.project
            .track(id.expect("дорожка номера"))
            .expect("дорожка в проекте")
    }

    fn removed(&self) -> &Track {
        let found = self.project.tracks.iter().find(|track| track.name == REMOVED);
        found.expect("дорожка «Убрано» есть")
    }
}

fn apply(project: &mut Project, action: Action) -> Outcome {
    let (next, outcome) = project
        .applied(&action)
        .unwrap_or_else(|e| panic!("{action:?}: {e}"));
    *project = next;
    outcome
}

/// Фейд, какой нарезка кладёт сама: в файле он стоит на границе кадра проекта.
fn fast(len: f64) -> Fade {
    Fade {
        len: secs(len).snap_to_frames(RATE),
        shape: FadeShape::Fast,
    }
}

/// Где элемент лежит и откуда взят, в секундах с точностью до сотой.
fn place(item: &Item) -> [f64; 3] {
    [item.pos, item.len, item.offset].map(|time| (time.as_secs_f64() * 100.0).round() / 100.0)
}

#[test]
fn every_number_gets_its_track_and_the_rest_is_kept_muted() {
    let mut work = Work::new(&[service()], false);
    let plan = work.usual();
    let laid = work.cut(&plan, None);
    assert_eq!(
        work.names(),
        ["До", "01 Общее пение", "02 Хор", "03 Слово", "Убрано"]
    );
    let song = work.track(laid.track(1));
    let [item] = song.items.as_slice() else {
        panic!("в номере один кусок: {:?}", song.items);
    };
    // номер лежит там же, где звучал, и взят с того же места записи
    assert_eq!((item.pos, item.name.as_str()), (item.offset, "Первый снег"));
    assert!((item.pos.as_secs_f64() - 27.0).abs() < 0.2, "{:?}", place(item));
    // фейды — из плана: секунда до первого звука, а после последнего до молитвы меньше трёх
    let left = plan.numbers[0].fade_out;
    assert!((2.0..2.9).contains(&left), "{left}");
    assert_eq!((item.fade_in, item.fade_out), (fast(1.0), fast(left)));
    assert_eq!(
        work.track(laid.track(3)).items[0].name,
        "Слово",
        "без названия — вид"
    );
    let removed = work.removed();
    assert_eq!((removed.mute, Some(removed.id)), (true, laid.removed));
    let named: Vec<&str> = removed.items.iter().map(|item| item.name.as_str()).collect();
    assert_eq!(named, ["Остальное", "Молитва", "Пауза", "Остальное"]);
    // ни секунды записи не пропало
    let all = work.project.tracks.iter().flat_map(|track| &track.items);
    let sum: f64 = all.map(|item| item.len.as_secs_f64()).sum();
    assert!((sum - 230.0).abs() < 0.2, "{sum}");
}

#[test]
fn fades_of_a_short_number_do_not_touch_its_sound() {
    let mut work = Work::new(
        &[Service::new()
            .quiet(10.0)
            .speech(1.6, 0, "Короткое слово.")
            .quiet(10.0)],
        false,
    );
    let line = line_at(&work.map, 11.0);
    let plan = work.plan(
        json!([{"kind": "Ведущий", "from_line": line, "to_line": line,
                "first_words": "короткое", "last_words": "слово"}]),
        json!([]),
    );
    let laid = work.cut(&plan, None);
    let item = &work.track(laid.track(1)).items[0];
    assert_eq!((item.fade_in, item.fade_out), (fast(1.0), fast(2.0)));
    let sound = (item.pos + item.fade_in.len, item.end() - item.fade_out.len);
    assert!(sound.0 <= secs(10.0) && sound.1 >= secs(11.6), "{sound:?}");
}

#[test]
fn a_project_cut_before_gets_the_new_fades_where_it_is_cut_again() {
    let mut work = Work::new(&[service()], false);
    // в плане, который сохранили раньше, фейдов нет: тогда они были одни у всех номеров, а тишины
    // перед первым звуком оставалось полсекунды
    let mut old = work.usual();
    for number in &mut old.numbers {
        number.pieces[0].from += 0.5;
    }
    let mut old = serde_json::to_value(old).unwrap();
    for number in old["numbers"].as_array_mut().unwrap() {
        let number = number.as_object_mut().unwrap();
        number.remove("fade_in").expect("фейд в плане");
        number.remove("fade_out").expect("фейд в плане");
    }
    let plan: Plan = serde_json::from_value(old).expect("прежний план читается");
    let laid = work.cut(&plan, None);
    let track = laid.track(3);
    let fades = |work: &Work| {
        let item = &work.track(track).items[0];
        (item.fade_in, item.fade_out)
    };
    assert_eq!(fades(&work), (fast(1.3), fast(2.0)));
    let line = line_at(&work.map, 152.0);
    let (plan, laid) = work.edit(
        &plan,
        &laid,
        json!([{"do": "set", "number": 3, "from_line": line, "first_words": "Сегодня поговорим"}]),
    );
    assert_eq!(fades(&work), (fast(1.0), fast(2.0)));
    // а фейд, который человек поставил руками, правка словами не меняет
    let own = Fade {
        len: secs(0.4),
        shape: FadeShape::Smooth,
    };
    let item = work.track(track).items[0].id;
    apply(
        &mut work.project,
        Action::SetFadeIn {
            item,
            len: own.len,
            shape: own.shape,
        },
    );
    work.edit(
        &plan,
        &laid,
        json!([{"do": "set", "number": 3, "from_line": line, "first_words": "поговорим о доброте"}]),
    );
    assert_eq!(fades(&work), (own, fast(2.0)));
}

#[test]
fn a_number_split_between_two_files_is_one_number() {
    let files = [
        Service::new().quiet(10.0).singing(30.0, ""),
        Service::new().singing(25.0, "").quiet(15.0),
    ];
    for (goes_on, joint) in [(true, 0.0), (false, 0.004)] {
        let mut work = Work::new(&files, goes_on);
        let line = |seconds| line_at(&work.map, seconds);
        let plan = work.plan(
            json!([{"kind": "Хор", "title": "Длинная", "from_line": line(12.0), "to_line": line(60.0)}]),
            json!([]),
        );
        let laid = work.cut(&plan, None);
        let [first, second] = work.track(laid.track(1)).items.as_slice() else {
            panic!("номер из двух файлов");
        };
        assert!(first.source != second.source);
        assert_eq!((first.end(), second.pos), (secs(40.0), secs(40.0)));
        assert_eq!((second.offset, first.fade_in), (Time::ZERO, fast(1.0)));
        assert_eq!(
            (first.fade_out.len, second.fade_in.len),
            (secs(joint), secs(joint))
        );
        assert_eq!(second.fade_out, fast(3.0));
        // и обратно в план он читается одним куском
        assert_eq!(work.tape.follow(&work.project, &plan, &laid), plan);
    }
}

#[test]
fn the_sound_of_the_track_goes_to_the_numbers() {
    let mut work = Work::new(&[service()], false);
    let long = work.tape.track;
    apply(
        &mut work.project,
        Action::SetTrackGain {
            track: long,
            gain_db: 5.0,
        },
    );
    apply(
        &mut work.project,
        Action::AddEffect {
            chain: long.into(),
            effect: EffectType::Limiter.fresh(),
            index: None,
        },
    );
    let plan = work.usual();
    let laid = work.cut(&plan, None);
    for track in work.project.tracks.iter().filter(|track| !track.items.is_empty()) {
        assert_eq!((track.gain_db, track.fx.len()), (5.0, 1), "{}", track.name);
    }
    // и номер, который появился позже, звучит так же
    let line = |work: &Work, seconds| line_at(&work.map, seconds);
    let (from, to) = (line(&work, 75.0), line(&work, 89.0));
    let (plan, laid) = work.edit(
        &plan,
        &laid,
        json!([{"do": "add", "kind": "Молитва", "from_line": from, "to_line": to}]),
    );
    let added = plan
        .numbers
        .iter()
        .find(|number| number.kind == "Молитва")
        .expect("добавлен");
    assert_eq!(work.track(laid.track(added.id)).gain_db, 5.0);
}

#[test]
fn an_edit_in_words_touches_only_its_numbers() {
    let mut work = Work::new(&[service()], false);
    let plan = work.usual();
    let laid = work.cut(&plan, None);
    let (choir, word) = (laid.track(2).unwrap(), laid.track(3).unwrap());
    // человек поправил проповедь руками: тише на 3 дБ и плавный конец длиннее
    let sermon = work.track(Some(word)).items[0].id;
    apply(
        &mut work.project,
        Action::SetItemGain {
            item: sermon,
            gain_db: -3.0,
        },
    );
    apply(
        &mut work.project,
        Action::SetTrackPan {
            track: word,
            pan: 0.5,
        },
    );
    let old = work.track(Some(word)).items.clone();
    let (plan, laid) = work.edit(
        &plan,
        &laid,
        json!([{"do": "merge", "numbers": [1, 2], "title": "Две песни"}]),
    );
    assert_eq!(work.names(), ["До", "01 Общее пение", "02 Слово", "Убрано"]);
    assert!(work.project.track(choir).is_none());
    assert_eq!(work.track(Some(word)).items, old, "проповеди правка не касалась");
    assert_eq!(work.track(Some(word)).pan, 0.5);
    let [first, second] = work.track(laid.track(1)).items.as_slice() else {
        panic!("в склеенном номере два куска");
    };
    // молитва между ними вырезана, куски сошлись с перекрёстным фейдом: между звуками секунда
    assert_eq!(first.end() - second.pos, secs(0.1));
    let silence = (second.offset - first.source_end()).as_secs_f64();
    assert!(
        (silence - (95.0 - 0.5 - 68.3 - 0.5)).abs() < 0.3,
        "вырезано {silence} с"
    );
    assert_eq!((first.fade_out, second.fade_in), (second.fade_in, first.fade_out));
    assert_eq!(
        (first.fade_out.len, first.fade_out.shape),
        (secs(0.1), FadeShape::EqualPower)
    );
    assert_eq!((first.fade_in, second.fade_out), (fast(1.0), fast(3.0)));
    assert_eq!(
        (first.name.as_str(), second.name.as_str()),
        ("Две песни", "Две песни")
    );
    assert_eq!(work.tape.follow(&work.project, &plan, &laid), plan);
}

#[test]
fn an_edge_moved_in_words_keeps_what_was_set_by_hand() {
    let mut work = Work::new(&[service()], false);
    let plan = work.usual();
    let laid = work.cut(&plan, None);
    let track = laid.track(2).unwrap();
    let item = work.track(Some(track)).items[0].clone();
    apply(
        &mut work.project,
        Action::SetItemGain {
            item: item.id,
            gain_db: 2.0,
        },
    );
    let long = Fade {
        len: secs(4.0),
        shape: FadeShape::Smooth,
    };
    apply(
        &mut work.project,
        Action::SetFadeOut {
            item: item.id,
            len: long.len,
            shape: long.shape,
        },
    );
    let (_, laid) = work.edit(
        &plan,
        &laid,
        json!([{"do": "set", "number": 2, "start_shift": -1.0}]),
    );
    assert_eq!(laid.track(2), Some(track));
    let moved = &work.track(Some(track)).items[0];
    assert_eq!((moved.pos, moved.end()), (item.pos - secs(1.0), item.end()));
    assert_eq!((moved.gain_db, moved.fade_out), (2.0, long));
}

#[test]
fn what_the_person_did_by_hand_comes_back_to_the_plan() {
    let mut work = Work::new(&[service()], false);
    let plan = work.usual();
    let laid = work.cut(&plan, None);
    let tracks: Vec<TrackId> = (1..=3).map(|id| laid.track(id).unwrap()).collect();
    let song = work.track(Some(tracks[0])).items[0].clone();
    // край подрезан, элемент переименован, дорожка тоже
    apply(
        &mut work.project,
        Action::TrimEnd {
            item: song.id,
            to: song.end() - secs(5.0),
        },
    );
    apply(
        &mut work.project,
        Action::RenameItem {
            item: song.id,
            name: "Белый снег".into(),
        },
    );
    apply(
        &mut work.project,
        Action::RenameTrack {
            track: tracks[0],
            name: "01 Пение".into(),
        },
    );
    // хор разрезан посередине, но звучит так же; проповедь удалена вместе с дорожкой
    let choir = work.track(Some(tracks[1])).items[0].id;
    apply(
        &mut work.project,
        Action::Split {
            items: vec![choir],
            at: secs(120.0),
        },
    );
    apply(&mut work.project, Action::RemoveTrack { track: tracks[2] });
    let now = work.tape.follow(&work.project, &plan, &laid);
    let labels: Vec<String> = now.numbers.iter().map(|number| number.label()).collect();
    assert_eq!(labels, ["Пение «Белый снег»", "Хор «Утро»"]);
    assert!((plan.numbers[0].to() - now.numbers[0].to() - 5.0).abs() < 0.01);
    assert_eq!(now.numbers[1].pieces, plan.numbers[1].pieces);
    // следующая правка словами ничего из этого не теряет
    let (_, laid) = work.edit(
        &plan,
        &laid,
        json!([{"do": "set", "number": 2, "title": "Рассвет"}]),
    );
    assert_eq!(work.names(), ["До", "01 Пение", "02 Хор", "Убрано"]);
    let choir = work.track(laid.track(2));
    let named: Vec<&str> = choir.items.iter().map(|item| item.name.as_str()).collect();
    assert_eq!(named, ["Рассвет", "Рассвет"], "разрез человека остался");
    let removed: Vec<&str> = work
        .removed()
        .items
        .iter()
        .map(|item| item.name.as_str())
        .collect();
    assert!(removed.contains(&"Слово"), "{removed:?}");
}

#[test]
fn a_sound_the_person_added_stays_with_the_number() {
    let mut work = Work::new(&[service()], false);
    let plan = work.usual();
    let laid = work.cut(&plan, None);
    let choir = laid.track(2).unwrap();
    let outcome = apply(
        &mut work.project,
        Action::ImportFile {
            path: "/записи/заставка.wav".into(),
            sample_rate: RATE,
            channels: 2,
            frames: 5 * u64::from(RATE),
            track: Some(choir),
            pos: secs(150.0),
        },
    );
    let jingle = work.project.item(outcome.items[0]).unwrap().clone();
    assert_eq!(
        work.tape.follow(&work.project, &plan, &laid),
        plan,
        "заставка номер не меняет"
    );
    work.edit(
        &plan,
        &laid,
        json!([{"do": "set", "number": 2, "end_shift": -1.0}]),
    );
    let items = &work.track(Some(choir)).items;
    let kept = items
        .iter()
        .find(|item| item.source == jingle.source)
        .expect("заставка на месте");
    assert_eq!(
        (kept.pos, kept.len, kept.offset),
        (jingle.pos, jingle.len, jingle.offset)
    );
}

#[test]
fn the_cut_is_one_action_that_goes_to_the_journal() {
    let work = Work::new(&[service()], false);
    let plan = work.usual();
    let action = work.tape.cut(&work.project, &work.map, &plan, None);
    let Action::Arrange { remove, tracks } = &action else {
        panic!("{action:?}");
    };
    assert_eq!(
        (remove.as_slice(), tracks.len()),
        ([work.tape.track].as_slice(), 4)
    );
    let items: Vec<&NewItem> = tracks
        .iter()
        .flat_map(|track| track.items.iter().flatten())
        .collect();
    assert_eq!(items.len(), 7);
    let text = serde_json::to_string(&action).unwrap();
    assert_eq!(serde_json::from_str::<Action>(&text).unwrap(), action);
}

#[test]
fn a_tape_knows_its_recordings_and_leaves_muted_pieces_out() {
    let mut work = Work::new(&[Service::new().quiet(20.0), Service::new().quiet(10.0)], true);
    let sources: Vec<SourceId> = work.heard.iter().map(|(id, _)| *id).collect();
    assert_eq!(work.tape.sources(), sources);
    assert_eq!(
        work.tape
            .pieces
            .iter()
            .map(|piece| piece.goes_on)
            .collect::<Vec<_>>(),
        [false, true]
    );
    let track = work.tape.track;
    let first = work.track(Some(track)).items[0].id;
    apply(
        &mut work.project,
        Action::SetItemMute {
            item: first,
            mute: true,
        },
    );
    let tape = Tape::of(&work.project, track, |_, _| true).unwrap();
    assert_eq!((tape.pieces.len(), tape.pieces[0].goes_on), (1, false));
    let empty = work.project.tracks[0].id;
    assert!(Tape::of(&work.project, empty, |_, _| true).is_none());
    assert!(Tape::of(&work.project, TrackId(999), |_, _| true).is_none());
}

#[test]
fn a_tape_is_found_where_it_was_moved() {
    let work = Work::new(&[Service::new().quiet(20.0), Service::new().quiet(10.0)], true);
    let same = |a: SourceId, b: SourceId| a == b;
    assert_eq!(work.tape.shift_to(&work.tape, same), Some(Time::ZERO));

    // положили позже, сделали тише и разрезали на месте
    let mut later = work.tape.clone();
    for piece in &mut later.pieces {
        piece.pos += secs(4.25);
        piece.gain_db = -6.0;
    }
    let mut half = later.pieces[0].clone();
    later.pieces[0].len = secs(8.0);
    half.pos += secs(8.0);
    half.offset += secs(8.0);
    half.len -= secs(8.0);
    later.pieces.insert(1, half);
    assert_eq!(work.tape.shift_to(&later, same), Some(secs(4.25)));
    assert_eq!(later.shift_to(&work.tape, same), Some(-secs(4.25)));
    assert_eq!(later.seconds(), 30.0);

    // кусок сдвинут отдельно, подрезан, пропал или взят из другой записи
    let changed = |change: &dyn Fn(&mut Tape)| {
        let mut tape = work.tape.clone();
        change(&mut tape);
        work.tape.shift_to(&tape, same)
    };
    assert_eq!(changed(&|tape| tape.pieces[1].pos += secs(1.0)), None);
    assert_eq!(changed(&|tape| tape.pieces[1].len -= secs(1.0)), None);
    assert_eq!(changed(&|tape| tape.pieces[0].offset += secs(1.0)), None);
    assert_eq!(changed(&|tape| tape.pieces.truncate(1)), None);
    assert_eq!(changed(&|tape| tape.pieces.clear()), None);
    assert_eq!(changed(&|tape| tape.pieces[1].source = SourceId(999)), None);
}
