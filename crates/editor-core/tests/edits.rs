//! Правки проекта: что именно делает каждое действие и где оно останавливается.

use mixpilot_editor_core::{
    envelope_db, Action, ActionError, Channels, EffectType, EnvPoint, Fade, FadeShape, ItemGain, ItemId,
    NewItem, NewTrack, Project, SourceId, Time, TrackId, ENVELOPE_MAX_DB, ENVELOPE_MIN_DB, GAIN_MAX_DB,
    MIN_ITEM_LEN, TRACK_DELAY_MAX,
};

const RATE: u32 = 48_000;

fn secs(s: f64) -> Time {
    Time::from_secs_f64(s)
}

fn apply(project: &mut Project, action: Action) -> mixpilot_editor_core::Outcome {
    let (next, outcome) = project
        .applied(&action)
        .unwrap_or_else(|e| panic!("действие {action:?} не выполнилось: {e}"));
    *project = next;
    outcome
}

fn import(
    project: &mut Project,
    name: &str,
    seconds: u64,
    track: Option<TrackId>,
    pos: Time,
) -> (TrackId, ItemId) {
    let outcome = apply(
        project,
        Action::ImportFile {
            path: format!("/записи/{name}.wav"),
            sample_rate: RATE,
            channels: 2,
            frames: seconds * RATE as u64,
            track,
            pos,
        },
    );
    (outcome.track.unwrap(), outcome.items[0])
}

/// Проект с одной записью в минуту длиной на одной дорожке.
fn one_minute() -> (Project, TrackId, ItemId) {
    let mut project = Project::new(RATE);
    let (track, item) = import(&mut project, "проповедь", 60, None, Time::ZERO);
    (project, track, item)
}

/// Элементы дорожки как (начало, длина, место в записи) в секундах.
fn layout(project: &Project, track: TrackId) -> Vec<(f64, f64, f64)> {
    project
        .track(track)
        .unwrap()
        .items
        .iter()
        .map(|it| {
            (
                it.pos.as_secs_f64(),
                it.len.as_secs_f64(),
                it.offset.as_secs_f64(),
            )
        })
        .collect()
}

#[test]
fn import_puts_the_whole_file_on_a_new_track() {
    let (project, track, item) = one_minute();
    assert_eq!(project.sources.len(), 1);
    assert_eq!(project.tracks.len(), 1);
    let t = project.track(track).unwrap();
    assert_eq!(t.name, "проповедь");
    let it = project.item(item).unwrap();
    assert_eq!((it.pos, it.len, it.offset), (Time::ZERO, secs(60.0), Time::ZERO));
    assert_eq!(it.name, "проповедь");
    assert_eq!(project.end(), secs(60.0));
    assert_eq!(project.validate(), Ok(()));
}

#[test]
fn importing_the_same_file_again_reuses_the_source() {
    let (mut project, track, _) = one_minute();
    import(&mut project, "проповедь", 60, Some(track), secs(70.0));
    assert_eq!(project.sources.len(), 1, "запись в проекте одна");
    assert_eq!(project.tracks.len(), 1, "новая дорожка не создаётся");
    assert_eq!(layout(&project, track), vec![(0.0, 60.0, 0.0), (70.0, 60.0, 0.0)]);
    import(&mut project, "музыка", 10, None, Time::ZERO);
    assert_eq!(project.sources.len(), 2);
    assert_eq!(project.tracks.len(), 2);
}

#[test]
fn import_rejects_empty_files_and_unknown_tracks() {
    let project = Project::new(RATE);
    let empty = Action::ImportFile {
        path: "/a.wav".into(),
        sample_rate: RATE,
        channels: 2,
        frames: 0,
        track: None,
        pos: Time::ZERO,
    };
    assert!(matches!(project.applied(&empty), Err(ActionError::Invalid(_))));
    let nowhere = Action::ImportFile {
        path: "/a.wav".into(),
        sample_rate: RATE,
        channels: 2,
        frames: 100,
        track: Some(TrackId(99)),
        pos: Time::ZERO,
    };
    assert_eq!(
        project.applied(&nowhere).unwrap_err(),
        ActionError::NoTrack(TrackId(99))
    );
}

#[test]
fn split_makes_two_items_that_play_the_same_sound() {
    let (mut project, track, item) = one_minute();
    let outcome = apply(
        &mut project,
        Action::Split {
            items: vec![item],
            at: secs(12.5),
        },
    );
    assert_eq!(
        outcome.items.len(),
        1,
        "появился один новый элемент: правая половина"
    );
    assert_eq!(
        layout(&project, track),
        vec![(0.0, 12.5, 0.0), (12.5, 47.5, 12.5)]
    );
    let right = project.item(outcome.items[0]).unwrap();
    assert_eq!(right.pos, secs(12.5));
    assert_eq!(
        project.item(item).unwrap().pos,
        Time::ZERO,
        "левая половина сохраняет номер"
    );
}

#[test]
fn split_keeps_outer_fades_and_adds_none_at_the_cut() {
    let (mut project, _, item) = one_minute();
    apply(
        &mut project,
        Action::SetFadeIn {
            item,
            len: secs(2.0),
            shape: FadeShape::Slow,
        },
    );
    apply(
        &mut project,
        Action::SetFadeOut {
            item,
            len: secs(3.0),
            shape: FadeShape::EqualPower,
        },
    );
    let outcome = apply(
        &mut project,
        Action::Split {
            items: vec![item],
            at: secs(30.0),
        },
    );
    let left = project.item(item).unwrap();
    let right = project.item(outcome.items[0]).unwrap();
    assert_eq!(
        left.fade_in,
        Fade {
            len: secs(2.0),
            shape: FadeShape::Slow
        }
    );
    assert_eq!(left.fade_out.len, Time::ZERO);
    assert_eq!(right.fade_in.len, Time::ZERO);
    assert_eq!(
        right.fade_out,
        Fade {
            len: secs(3.0),
            shape: FadeShape::EqualPower
        }
    );
}

#[test]
fn split_outside_an_item_changes_nothing() {
    let (project, _, item) = one_minute();
    for at in [secs(-1.0), Time::ZERO, secs(60.0), secs(75.0)] {
        let result = project.applied(&Action::Split {
            items: vec![item],
            at,
        });
        assert!(matches!(result, Err(ActionError::Nothing(_))), "разрез в {at:?}");
    }
    // обрезок короче самого короткого элемента не получается
    let sliver = Action::Split {
        items: vec![item],
        at: Time(MIN_ITEM_LEN.0 - 1),
    };
    assert!(matches!(project.applied(&sliver), Err(ActionError::Nothing(_))));
}

#[test]
fn split_cuts_only_the_listed_items_under_the_cursor() {
    let (mut project, track, first) = one_minute();
    let (_, second) = import(&mut project, "музыка", 30, None, secs(10.0));
    let outcome = apply(
        &mut project,
        Action::Split {
            items: vec![first, second],
            at: secs(20.0),
        },
    );
    assert_eq!(outcome.items.len(), 2);
    assert_eq!(
        layout(&project, track),
        vec![(0.0, 20.0, 0.0), (20.0, 40.0, 20.0)]
    );
    // момент попадает только в первый элемент: второй остаётся целым
    let outcome = apply(
        &mut project,
        Action::Split {
            items: vec![first, second],
            at: secs(5.0),
        },
    );
    assert_eq!(outcome.items.len(), 1);
    assert_eq!(project.item_count(), 5);
}

#[test]
fn trim_start_moves_the_edge_and_keeps_the_sound_in_place() {
    let (mut project, track, item) = one_minute();
    apply(&mut project, Action::TrimStart { item, to: secs(8.0) });
    assert_eq!(layout(&project, track), vec![(8.0, 52.0, 8.0)]);
    // край возвращается обратно: запись не изменилась
    apply(&mut project, Action::TrimStart { item, to: secs(3.0) });
    assert_eq!(layout(&project, track), vec![(3.0, 57.0, 3.0)]);
    // дальше начала записи край не уходит
    apply(&mut project, Action::TrimStart { item, to: secs(-5.0) });
    assert_eq!(layout(&project, track), vec![(0.0, 60.0, 0.0)]);
    // и не заходит за правый край
    apply(&mut project, Action::TrimStart { item, to: secs(90.0) });
    let it = project.item(item).unwrap();
    assert_eq!(it.len, MIN_ITEM_LEN);
    assert_eq!(it.end(), secs(60.0));
}

#[test]
fn trim_start_stops_at_the_project_start() {
    let (mut project, track, item) = one_minute();
    apply(&mut project, Action::TrimStart { item, to: secs(10.0) });
    apply(
        &mut project,
        Action::Move {
            items: vec![item],
            delta: secs(-10.0),
            track_delta: 0,
        },
    );
    assert_eq!(layout(&project, track), vec![(0.0, 50.0, 10.0)]);
    // в записи слева есть ещё 10 секунд, но на ленте места нет
    let result = project.applied(&Action::TrimStart { item, to: secs(-4.0) });
    assert!(matches!(result, Err(ActionError::Nothing(_))));
}

#[test]
fn trim_end_stops_at_the_end_of_the_recording() {
    let (mut project, track, item) = one_minute();
    apply(&mut project, Action::TrimEnd { item, to: secs(45.0) });
    assert_eq!(layout(&project, track), vec![(0.0, 45.0, 0.0)]);
    apply(
        &mut project,
        Action::TrimEnd {
            item,
            to: secs(500.0),
        },
    );
    assert_eq!(layout(&project, track), vec![(0.0, 60.0, 0.0)]);
    apply(&mut project, Action::TrimEnd { item, to: secs(-3.0) });
    assert_eq!(project.item(item).unwrap().len, MIN_ITEM_LEN);
}

#[test]
fn trimming_shortens_fades_that_no_longer_fit() {
    let (mut project, _, item) = one_minute();
    apply(
        &mut project,
        Action::SetFadeIn {
            item,
            len: secs(4.0),
            shape: FadeShape::Linear,
        },
    );
    apply(
        &mut project,
        Action::SetFadeOut {
            item,
            len: secs(6.0),
            shape: FadeShape::Linear,
        },
    );
    apply(&mut project, Action::TrimEnd { item, to: secs(7.0) });
    let it = project.item(item).unwrap();
    assert_eq!((it.fade_in.len, it.fade_out.len), (secs(4.0), secs(3.0)));
    apply(&mut project, Action::TrimEnd { item, to: secs(2.0) });
    let it = project.item(item).unwrap();
    assert_eq!((it.fade_in.len, it.fade_out.len), (secs(2.0), Time::ZERO));
}

#[test]
fn fades_cannot_overlap() {
    let (mut project, _, item) = one_minute();
    apply(
        &mut project,
        Action::SetFadeOut {
            item,
            len: secs(20.0),
            shape: FadeShape::Smooth,
        },
    );
    apply(
        &mut project,
        Action::SetFadeIn {
            item,
            len: secs(55.0),
            shape: FadeShape::Fast,
        },
    );
    let it = project.item(item).unwrap();
    assert_eq!(it.fade_in.len, secs(40.0));
    assert_eq!(it.fade_in.len + it.fade_out.len, it.len);
}

#[test]
fn move_stops_the_whole_group_at_the_project_start() {
    let (mut project, track, first) = one_minute();
    let (_, second) = import(&mut project, "музыка", 10, Some(track), secs(100.0));
    apply(
        &mut project,
        Action::TrimStart {
            item: first,
            to: secs(5.0),
        },
    );
    apply(
        &mut project,
        Action::Move {
            items: vec![first, second],
            delta: secs(-30.0),
            track_delta: 0,
        },
    );
    // первый упёрся в ноль через 5 секунд, второй сдвинулся на столько же
    assert_eq!(layout(&project, track), vec![(0.0, 55.0, 5.0), (95.0, 10.0, 0.0)]);
}

#[test]
fn move_between_tracks_stays_inside_the_project() {
    let (mut project, upper, item) = one_minute();
    let lower = apply(
        &mut project,
        Action::AddTrack {
            name: String::new(),
            index: None,
        },
    )
    .track
    .unwrap();
    assert_eq!(project.track(lower).unwrap().name, "Дорожка 2");
    apply(
        &mut project,
        Action::Move {
            items: vec![item],
            delta: secs(2.0),
            track_delta: 5,
        },
    );
    assert!(project.track(upper).unwrap().items.is_empty());
    assert_eq!(layout(&project, lower), vec![(2.0, 60.0, 0.0)]);
    // ниже последней дорожки и выше первой ехать некуда
    let down = Action::Move {
        items: vec![item],
        delta: Time::ZERO,
        track_delta: 1,
    };
    assert!(matches!(project.applied(&down), Err(ActionError::Nothing(_))));
    apply(
        &mut project,
        Action::Move {
            items: vec![item],
            delta: Time::ZERO,
            track_delta: -7,
        },
    );
    assert_eq!(layout(&project, upper), vec![(2.0, 60.0, 0.0)]);
}

/// Дорожка из трёх кусков по 10 секунд с промежутками: 0–10, 20–30, 40–50.
fn three_pieces() -> (Project, TrackId, Vec<ItemId>) {
    let mut project = Project::new(RATE);
    let (track, a) = import(&mut project, "а", 10, None, Time::ZERO);
    let (_, b) = import(&mut project, "б", 10, Some(track), secs(20.0));
    let (_, c) = import(&mut project, "в", 10, Some(track), secs(40.0));
    (project, track, vec![a, b, c])
}

#[test]
fn delete_leaves_a_gap_and_ripple_delete_closes_it() {
    let (mut project, track, ids) = three_pieces();
    let mut plain = project.clone();
    apply(
        &mut plain,
        Action::Delete {
            items: vec![ids[1]],
            ripple: false,
        },
    );
    assert_eq!(layout(&plain, track), vec![(0.0, 10.0, 0.0), (40.0, 10.0, 0.0)]);

    apply(
        &mut project,
        Action::Delete {
            items: vec![ids[1]],
            ripple: true,
        },
    );
    // всё, что правее, сдвинулось на длину удалённого; то, что левее, осталось на месте
    assert_eq!(layout(&project, track), vec![(0.0, 10.0, 0.0), (30.0, 10.0, 0.0)]);
}

#[test]
fn ripple_delete_of_several_items_adds_up_their_lengths() {
    let (mut project, track, ids) = three_pieces();
    apply(
        &mut project,
        Action::Delete {
            items: vec![ids[0], ids[1]],
            ripple: true,
        },
    );
    assert_eq!(layout(&project, track), vec![(20.0, 10.0, 0.0)]);
}

#[test]
fn ripple_delete_moves_only_its_own_track() {
    let (mut project, track, ids) = three_pieces();
    let (other, _) = import(&mut project, "музыка", 60, None, secs(15.0));
    apply(
        &mut project,
        Action::Delete {
            items: vec![ids[0]],
            ripple: true,
        },
    );
    assert_eq!(
        layout(&project, track),
        vec![(10.0, 10.0, 0.0), (30.0, 10.0, 0.0)]
    );
    assert_eq!(layout(&project, other), vec![(15.0, 60.0, 0.0)]);
}

#[test]
fn delete_range_cuts_a_piece_out_of_the_middle() {
    let (mut project, track, item) = one_minute();
    let outcome = apply(
        &mut project,
        Action::DeleteRange {
            from: secs(12.0),
            to: secs(14.0),
            tracks: vec![],
            ripple: false,
            xfade: Time::ZERO,
        },
    );
    assert_eq!(outcome.items.len(), 1, "правая часть получает новый номер");
    assert_eq!(
        layout(&project, track),
        vec![(0.0, 12.0, 0.0), (14.0, 46.0, 14.0)]
    );
    assert_eq!(project.item(item).unwrap().len, secs(12.0));
}

#[test]
fn delete_range_with_ripple_pulls_the_rest_and_the_markers() {
    let (mut project, track, _) = one_minute();
    for (pos, name) in [(5.0, "начало"), (13.0, "кашель"), (50.0, "конец")] {
        apply(
            &mut project,
            Action::AddMarker {
                pos: secs(pos),
                name: name.into(),
            },
        );
    }
    apply(
        &mut project,
        Action::AddRegion {
            from: secs(12.5),
            to: secs(13.5),
            name: "внутри".into(),
        },
    );
    apply(
        &mut project,
        Action::DeleteRange {
            from: secs(12.0),
            to: secs(14.0),
            tracks: vec![],
            ripple: true,
            xfade: Time::ZERO,
        },
    );
    assert_eq!(
        layout(&project, track),
        vec![(0.0, 12.0, 0.0), (12.0, 46.0, 14.0)]
    );
    assert_eq!(project.end(), secs(58.0));
    let markers: Vec<(&str, f64, bool)> = project
        .markers
        .iter()
        .map(|m| (m.name.as_str(), m.pos.as_secs_f64(), m.is_region()))
        .collect();
    assert_eq!(
        markers,
        vec![
            ("начало", 5.0, false),
            ("кашель", 12.0, false),
            ("внутри", 12.0, false),
            ("конец", 48.0, false)
        ]
    );
}

#[test]
fn delete_range_trims_items_at_its_edges() {
    let (mut project, track, _) = three_pieces();
    apply(
        &mut project,
        Action::DeleteRange {
            from: secs(5.0),
            to: secs(45.0),
            tracks: vec![],
            ripple: false,
            xfade: Time::ZERO,
        },
    );
    assert_eq!(layout(&project, track), vec![(0.0, 5.0, 0.0), (45.0, 5.0, 5.0)]);
}

#[test]
fn delete_range_on_one_track_leaves_the_others_and_the_markers() {
    let (mut project, track, _) = one_minute();
    let (other, _) = import(&mut project, "музыка", 60, None, Time::ZERO);
    apply(
        &mut project,
        Action::AddMarker {
            pos: secs(30.0),
            name: "середина".into(),
        },
    );
    apply(
        &mut project,
        Action::DeleteRange {
            from: secs(10.0),
            to: secs(20.0),
            tracks: vec![track],
            ripple: true,
            xfade: Time::ZERO,
        },
    );
    assert_eq!(
        layout(&project, track),
        vec![(0.0, 10.0, 0.0), (10.0, 40.0, 20.0)]
    );
    assert_eq!(layout(&project, other), vec![(0.0, 60.0, 0.0)]);
    assert_eq!(project.markers[0].pos, secs(30.0));
}

#[test]
fn delete_range_over_empty_time_changes_nothing() {
    let (project, _, _) = three_pieces();
    let hole = Action::DeleteRange {
        from: secs(12.0),
        to: secs(18.0),
        tracks: vec![],
        ripple: false,
        xfade: Time::ZERO,
    };
    assert!(matches!(project.applied(&hole), Err(ActionError::Nothing(_))));
    let backwards = Action::DeleteRange {
        from: secs(18.0),
        to: secs(12.0),
        tracks: vec![],
        ripple: false,
        xfade: Time::ZERO,
    };
    assert!(matches!(
        project.applied(&backwards),
        Err(ActionError::Invalid(_))
    ));
}

/// Вырезать отрезок со всех дорожек с подтягиванием и кроссфейдом `xfade`.
fn cut_with_crossfade(from: f64, to: f64, xfade: Time) -> Action {
    Action::DeleteRange {
        from: secs(from),
        to: secs(to),
        tracks: vec![],
        ripple: true,
        xfade,
    }
}

#[test]
fn the_joint_after_a_cut_gets_a_crossfade() {
    let (mut project, track, item) = one_minute();
    let xfade = Time::from_millis(10);
    let action = cut_with_crossfade(12.0, 14.0, xfade);
    assert_eq!(action.label(), "Удалить выделенную область");
    let outcome = apply(&mut project, action);
    let right = outcome.items[0];
    let (l, r) = (project.item(item).unwrap(), project.item(right).unwrap());
    // каждый кусок заходит за стык на 5 мс тем звуком, что был у краёв вырезанного
    let half = Time::from_millis(5);
    assert_eq!(
        (l.pos, l.len, l.offset),
        (Time::ZERO, secs(12.0) + half, Time::ZERO)
    );
    assert_eq!(
        (r.pos, r.len, r.offset),
        (secs(12.0) - half, secs(46.0) + half, secs(14.0) - half)
    );
    let fade = Fade {
        len: xfade,
        shape: FadeShape::EqualPower,
    };
    assert_eq!((l.fade_out, r.fade_in), (fade, fade));
    assert_eq!((l.fade_in.len, r.fade_out.len), (Time::ZERO, Time::ZERO));
    assert_eq!(
        l.end() - r.pos,
        xfade,
        "куски заходят друг на друга на длину кроссфейда"
    );
    // длина проекта та же, что без кроссфейда: стык стоит посередине наложения
    assert_eq!(project.end(), secs(58.0));
    assert_eq!(project.validate(), Ok(()));
    assert_eq!(project.track(track).unwrap().items.len(), 2);

    // без подтягивания стыка нет, и кроссфейд не нужен: остаётся дыра
    let (mut plain, track, _) = one_minute();
    let action = Action::DeleteRange {
        from: secs(12.0),
        to: secs(14.0),
        tracks: vec![],
        ripple: false,
        xfade,
    };
    assert_eq!(action.label(), "Очистить выделенную область");
    apply(&mut plain, action);
    assert_eq!(layout(&plain, track), vec![(0.0, 12.0, 0.0), (14.0, 46.0, 14.0)]);
    let items = &plain.track(track).unwrap().items;
    assert!(items
        .iter()
        .all(|it| it.fade_in.len.is_zero() && it.fade_out.len.is_zero()));
}

#[test]
fn a_crossfade_stays_on_the_frame_grid() {
    // 5 мс при 44,1 кГц — 220,5 кадра: половины разные, но вместе ровно 10 мс
    let mut project = Project::new(44_100);
    let outcome = apply(
        &mut project,
        Action::ImportFile {
            path: "/записи/служение.wav".into(),
            sample_rate: 44_100,
            channels: 2,
            frames: 60 * 44_100,
            track: None,
            pos: Time::ZERO,
        },
    );
    let item = outcome.items[0];
    let xfade = Time::from_millis(10);
    let right = apply(&mut project, cut_with_crossfade(12.0, 14.0, xfade)).items[0];
    let (l, r) = (project.item(item).unwrap(), project.item(right).unwrap());
    assert_eq!(l.end() - r.pos, xfade);
    for edge in [l.end(), r.pos, r.offset] {
        assert_eq!(edge, edge.snap_to_frames(44_100), "край между сэмплами: {edge:?}");
    }
    assert_eq!(project.end(), secs(58.0));
}

#[test]
fn without_sound_past_the_edge_the_joint_stays_butted() {
    // у каждой записи ровно её элемент: за краями звука нет
    let (mut project, track, ids) = three_pieces();
    let xfade = Time::from_millis(10);
    apply(&mut project, cut_with_crossfade(10.0, 20.0, xfade));
    assert_eq!(
        layout(&project, track),
        vec![(0.0, 10.0, 0.0), (10.0, 10.0, 0.0), (30.0, 10.0, 0.0)]
    );
    assert!(project.item(ids[0]).unwrap().fade_out.len.is_zero());
    assert!(project.item(ids[1]).unwrap().fade_in.len.is_zero());

    // слева звук за краем есть (вырезанное), а справа нет: тоже встык
    let (mut project, track, ids) = three_pieces();
    apply(&mut project, cut_with_crossfade(5.0, 20.0, xfade));
    assert_eq!(
        layout(&project, track),
        vec![(0.0, 5.0, 0.0), (5.0, 10.0, 0.0), (25.0, 10.0, 0.0)]
    );
    assert!(project.item(ids[0]).unwrap().fade_out.len.is_zero());
    assert!(project.item(ids[1]).unwrap().fade_in.len.is_zero());

    // и наоборот: справа звук есть, а слева кусок кончается вместе со своей записью
    let (mut project, track, ids) = three_pieces();
    apply(&mut project, cut_with_crossfade(10.0, 25.0, xfade));
    assert_eq!(
        layout(&project, track),
        vec![(0.0, 10.0, 0.0), (10.0, 5.0, 5.0), (25.0, 10.0, 0.0)]
    );
    assert!(project.item(ids[0]).unwrap().fade_out.len.is_zero());
    assert!(project.item(ids[1]).unwrap().fade_in.len.is_zero());
}

#[test]
fn a_piece_too_short_for_the_crossfade_stays_butted() {
    let xfade = Time::from_millis(10);
    let clear = |from: f64, to: f64| Action::DeleteRange {
        from: secs(from),
        to: secs(to),
        tracks: vec![],
        ripple: false,
        xfade: Time::ZERO,
    };
    let fades = |project: &Project| -> Vec<(Time, Time)> {
        project.tracks[0]
            .items
            .iter()
            .map(|it| (it.fade_in.len, it.fade_out.len))
            .collect()
    };

    // слева от стыка остался обрезок в 3 мс: даже продлённый на 5 мс, он короче кроссфейда
    let (mut project, track, _) = one_minute();
    apply(&mut project, clear(0.0, 11.997));
    apply(&mut project, cut_with_crossfade(12.0, 14.0, xfade));
    let pieces = layout(&project, track);
    assert_eq!(pieces.len(), 2);
    assert!((pieces[0].0 - 11.997).abs() < 1e-9 && (pieces[0].1 - 0.003).abs() < 1e-9);
    assert_eq!((pieces[1].0, pieces[1].2), (12.0, 14.0));
    assert_eq!(fades(&project), vec![(Time::ZERO, Time::ZERO); 2]);

    // справа то же
    let (mut project, track, _) = one_minute();
    apply(&mut project, clear(14.003, 60.0));
    apply(&mut project, cut_with_crossfade(12.0, 14.0, xfade));
    let pieces = layout(&project, track);
    assert_eq!(pieces[0], (0.0, 12.0, 0.0));
    assert!((pieces[1].0 - 12.0).abs() < 1e-9 && (pieces[1].1 - 0.003).abs() < 1e-9);
    assert_eq!(fades(&project), vec![(Time::ZERO, Time::ZERO); 2]);

    // кусок длинный, но почти весь занят его фейдом в начале: кроссфейд рядом не встанет, а с
    // фейдом на миллисекунду короче помещается ровно
    let with_fade_in = |len: f64| {
        let (mut project, track, item) = one_minute();
        let fade = Action::SetFadeIn {
            item,
            len: secs(len),
            shape: FadeShape::Linear,
        };
        apply(&mut project, fade);
        apply(&mut project, cut_with_crossfade(12.0, 14.0, xfade));
        assert_eq!(project.validate(), Ok(()));
        (layout(&project, track)[1].0, fades(&project))
    };
    assert_eq!(
        with_fade_in(11.996),
        (12.0, vec![(secs(11.996), Time::ZERO), (Time::ZERO, Time::ZERO)])
    );
    assert_eq!(
        with_fade_in(11.995),
        (11.995, vec![(secs(11.995), xfade), (xfade, Time::ZERO)])
    );
}

#[test]
fn a_crossfade_is_never_negative_and_old_journals_have_none() {
    let (project, _, _) = one_minute();
    assert!(matches!(
        project.applied(&cut_with_crossfade(12.0, 14.0, Time(-1))),
        Err(ActionError::Invalid(_))
    ));
    // журнал, записанный до автокроссфейда, читается: кроссфейда в нём нет
    let old = r#"{"do":"delete-range","from":0,"to":705600000,"tracks":[],"ripple":true}"#;
    let action: Action = serde_json::from_str(old).unwrap();
    assert_eq!(action, cut_with_crossfade(0.0, 1.0, Time::ZERO));
}

#[test]
fn markers_stay_sorted_and_regions_move_whole() {
    let mut project = Project::new(RATE);
    let end = apply(
        &mut project,
        Action::AddMarker {
            pos: secs(50.0),
            name: " конец ".into(),
        },
    )
    .marker
    .unwrap();
    apply(
        &mut project,
        Action::AddMarker {
            pos: secs(5.0),
            name: "начало".into(),
        },
    );
    let region = apply(
        &mut project,
        Action::AddRegion {
            from: secs(10.0),
            to: secs(20.0),
            name: "куплет".into(),
        },
    )
    .marker
    .unwrap();
    let names: Vec<&str> = project.markers.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(
        names,
        ["начало", "куплет", "конец"],
        "имя без пробелов по краям, порядок по ленте"
    );

    apply(
        &mut project,
        Action::MoveMarker {
            marker: region,
            pos: secs(60.0),
        },
    );
    let moved = project.marker(region).unwrap();
    assert_eq!((moved.pos, moved.end), (secs(60.0), Some(secs(70.0))));
    assert_eq!(project.markers.last().unwrap().id, region);

    apply(
        &mut project,
        Action::RenameMarker {
            marker: end,
            name: "финал".into(),
        },
    );
    assert_eq!(project.marker(end).unwrap().name, "финал");
    apply(&mut project, Action::RemoveMarker { marker: end });
    assert!(project.marker(end).is_none());
    assert_eq!(
        project
            .applied(&Action::RemoveMarker { marker: end })
            .unwrap_err(),
        ActionError::NoMarker(end)
    );
}

#[test]
fn track_settings_are_clamped() {
    let (mut project, track, item) = one_minute();
    apply(
        &mut project,
        Action::SetTrackGain {
            track,
            gain_db: 100.0,
        },
    );
    apply(&mut project, Action::SetTrackPan { track, pan: -3.0 });
    apply(&mut project, Action::SetTrackMute { track, mute: true });
    apply(&mut project, Action::SetTrackSolo { track, solo: true });
    apply(&mut project, Action::SetItemGain { item, gain_db: -6.0 });
    let t = project.track(track).unwrap();
    assert_eq!((t.gain_db, t.pan, t.mute, t.solo), (24.0, -1.0, true, true));
    assert_eq!(project.item(item).unwrap().gain_db, -6.0);
    let nan = Action::SetTrackGain {
        track,
        gain_db: f32::NAN,
    };
    assert!(matches!(project.applied(&nan), Err(ActionError::Invalid(_))));
}

#[test]
fn a_track_delay_moves_the_sound_and_leaves_the_items_where_they_are() {
    let (mut project, track, item) = one_minute();
    assert!(project.track(track).unwrap().delay.is_zero());
    let late = Action::SetTrackDelay {
        track,
        delay: Time::from_millis(42),
    };
    assert_eq!((late.code(), late.label()), ("track-delay", "Задержка дорожки"));
    assert_eq!(
        apply(&mut project, late),
        mixpilot_editor_core::Outcome::default()
    );
    let t = project.track(track).unwrap();
    assert_eq!(t.delay, Time::from_millis(42));
    assert_eq!(t.sounds_at(secs(1.0)), secs(1.042));
    assert_eq!(
        project.item(item).unwrap().pos,
        Time::ZERO,
        "элемент не сдвинулся"
    );
    // лента той же длины, а звук кончается позже: готовый файл не обрежет конец
    assert_eq!(project.end(), secs(60.0));
    assert_eq!(project.sound_end(), secs(60.042));
    assert_eq!(project.validate(), Ok(()));

    // раньше: дорожка замолкает до конца ленты, но лента и файл прежней длины
    apply(
        &mut project,
        Action::SetTrackDelay {
            track,
            delay: Time::from_millis_f64(-42.05),
        },
    );
    let t = project.track(track).unwrap();
    assert_eq!(t.sounds_at(secs(1.0)), secs(0.957_95));
    assert_eq!((project.end(), project.sound_end()), (secs(60.0), secs(60.0)));
    assert_eq!(project.validate(), Ok(()));

    // больше секунды не сдвинуть ни в одну сторону
    for (asked, kept) in [
        (secs(5.0), TRACK_DELAY_MAX),
        (secs(-5.0), -TRACK_DELAY_MAX),
        (Time::MAX, TRACK_DELAY_MAX),
    ] {
        apply(&mut project, Action::SetTrackDelay { track, delay: asked });
        assert_eq!(project.track(track).unwrap().delay, kept);
        assert_eq!(project.validate(), Ok(()));
    }
    // пустая дорожка с задержкой звука не добавляет
    let mut empty = Project::new(RATE);
    let bare = apply(
        &mut empty,
        Action::AddTrack {
            name: String::new(),
            index: None,
        },
    )
    .track
    .unwrap();
    apply(
        &mut empty,
        Action::SetTrackDelay {
            track: bare,
            delay: secs(1.0),
        },
    );
    assert_eq!(empty.sound_end(), Time::ZERO);
    let gone = Action::SetTrackDelay {
        track: TrackId(77),
        delay: Time::ZERO,
    };
    assert_eq!(
        project.applied(&gone).unwrap_err(),
        ActionError::NoTrack(TrackId(77))
    );
}

#[test]
fn the_master_has_its_own_volume_and_mute() {
    let (mut project, track, _) = one_minute();
    assert!(project.master.is_default());
    let step = apply(&mut project, Action::SetMasterGain { gain_db: -3.0 });
    assert_eq!(step, mixpilot_editor_core::Outcome::default());
    apply(&mut project, Action::SetMasterMute { mute: true });
    assert_eq!((project.master.gain_db, project.master.mute), (-3.0, true));
    // дорожки мастер не трогает
    let t = project.track(track).unwrap();
    assert_eq!((t.gain_db, t.mute), (0.0, false));
    apply(&mut project, Action::SetMasterGain { gain_db: 100.0 });
    assert_eq!(project.master.gain_db, 24.0);
    let nan = Action::SetMasterGain { gain_db: f32::NAN };
    assert!(matches!(project.applied(&nan), Err(ActionError::Invalid(_))));
    for (action, code, label) in [
        (
            Action::SetMasterGain { gain_db: -6.0 },
            "master-gain",
            "Громкость мастера",
        ),
        (
            Action::SetMasterMute { mute: true },
            "master-mute",
            "Заглушить мастер",
        ),
        (
            Action::SetMasterMute { mute: false },
            "master-mute",
            "Включить мастер",
        ),
    ] {
        assert_eq!((action.code(), action.label()), (code, label));
    }
}

#[test]
fn an_action_that_changes_nothing_is_reported() {
    let (project, track, item) = one_minute();
    for action in [
        Action::TrimStart { item, to: Time::ZERO },
        Action::TrimEnd { item, to: secs(60.0) },
        Action::Move {
            items: vec![item],
            delta: Time::ZERO,
            track_delta: 0,
        },
        Action::SetTrackMute { track, mute: false },
        Action::SetMasterMute { mute: false },
        Action::SetMasterGain { gain_db: 0.0 },
        Action::RenameTrack {
            track,
            name: "проповедь".into(),
        },
        Action::SetSampleRate { rate: RATE },
    ] {
        assert!(
            matches!(project.applied(&action), Err(ActionError::Nothing(_))),
            "{action:?}"
        );
    }
}

#[test]
fn unknown_numbers_are_errors_and_the_project_is_untouched() {
    let (project, _, _) = one_minute();
    let ghost = ItemId(999);
    for action in [
        Action::Split {
            items: vec![ghost],
            at: secs(1.0),
        },
        Action::TrimStart {
            item: ghost,
            to: secs(1.0),
        },
        Action::TrimEnd {
            item: ghost,
            to: secs(1.0),
        },
        Action::Delete {
            items: vec![ghost],
            ripple: true,
        },
        Action::Move {
            items: vec![ghost],
            delta: secs(1.0),
            track_delta: 0,
        },
    ] {
        assert_eq!(
            project.applied(&action).unwrap_err(),
            ActionError::NoItem(ghost),
            "{action:?}"
        );
    }
}

/// Случайные правки подряд: после каждой проект остаётся целым.
#[test]
fn random_edits_keep_the_project_valid() {
    // простой генератор с постоянным зерном: тест каждый раз идёт одним и тем же путём
    let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
    let mut next = move |limit: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % limit.max(1)
    };
    let mut project = Project::new(RATE);
    let (first_track, _) = import(&mut project, "проповедь", 120, None, Time::ZERO);
    import(&mut project, "музыка", 45, None, secs(3.0));
    let mut done = 0;
    for step in 0..3000 {
        let items: Vec<ItemId> = project
            .tracks
            .iter()
            .flat_map(|t| t.items.iter().map(|it| it.id))
            .collect();
        let pick = |n: u64| items[n as usize % items.len().max(1)];
        let time = Time::from_frames(next(150 * RATE as u64) as i64, RATE);
        let action = if items.is_empty() {
            Action::ImportFile {
                path: "/записи/ещё.wav".into(),
                sample_rate: 44_100,
                channels: 1,
                frames: 44_100 * 20,
                track: Some(first_track),
                pos: time,
            }
        } else {
            match next(14) {
                0 | 1 => Action::Split {
                    items: items.clone(),
                    at: time,
                },
                2 => Action::TrimStart {
                    item: pick(next(1000)),
                    to: time,
                },
                3 => Action::TrimEnd {
                    item: pick(next(1000)),
                    to: time,
                },
                4 => Action::Move {
                    items: vec![pick(next(1000)), pick(next(1000))],
                    delta: Time::from_frames(next(40 * RATE as u64) as i64 - 20 * RATE as i64, RATE),
                    track_delta: next(3) as i32 - 1,
                },
                5 => Action::Delete {
                    items: vec![pick(next(1000))],
                    ripple: next(2) == 0,
                },
                6 => {
                    let len = Time::from_frames(next(8 * RATE as u64) as i64 + 1, RATE);
                    Action::DeleteRange {
                        from: time,
                        to: time + len,
                        tracks: if next(2) == 0 { vec![] } else { vec![first_track] },
                        ripple: next(2) == 0,
                        xfade: Time::from_millis([0, 0, 10, 40][next(4) as usize]),
                    }
                }
                7 => Action::SetFadeIn {
                    item: pick(next(1000)),
                    len: Time::from_millis(next(9000) as i64),
                    shape: FadeShape::ALL[next(5) as usize],
                },
                8 => Action::SetFadeOut {
                    item: pick(next(1000)),
                    len: Time::from_millis(next(9000) as i64),
                    shape: FadeShape::ALL[next(5) as usize],
                },
                9 => Action::AddMarker {
                    pos: time,
                    name: format!("м{step}"),
                },
                10 => Action::AddRegion {
                    from: time,
                    to: time + Time::from_millis(next(5000) as i64 + 1),
                    name: format!("о{step}"),
                },
                11 => {
                    let tracks = project.tracks.len() as u64;
                    Action::Record {
                        track: project.tracks[next(tracks) as usize].id,
                        path: format!("/записи/дубль {step}.wav"),
                        sample_rate: [RATE, 44_100][next(2) as usize],
                        channels: 1,
                        frames: next(9 * RATE as u64) + 5000,
                        pos: time,
                        offset: Time::from_millis(next(60) as i64),
                        xfade: Time::from_millis([0, 10, 40][next(3) as usize]),
                    }
                }
                _ => {
                    // точки огибающей: и за пределами громкости, и левее начала проекта
                    let track = &project.tracks[next(project.tracks.len() as u64) as usize];
                    let gain_db = next(80) as f32 - 50.0;
                    match track.volume_envelope.len() as u64 {
                        0 => Action::AddEnvelopePoint {
                            track: track.id,
                            pos: time - secs(10.0),
                            gain_db,
                        },
                        points => match next(4) {
                            0 => Action::RemoveEnvelopePoint {
                                track: track.id,
                                index: next(points) as usize,
                            },
                            1 => Action::AddEnvelopePoint {
                                track: track.id,
                                pos: time,
                                gain_db,
                            },
                            _ => Action::MoveEnvelopePoint {
                                track: track.id,
                                index: next(points) as usize,
                                pos: time - secs(10.0),
                                gain_db,
                            },
                        },
                    }
                }
            }
        };
        match project.applied(&action) {
            Ok((changed, _)) => {
                project = changed;
                done += 1;
            }
            Err(ActionError::Nothing(_)) => continue,
            Err(other) => panic!("шаг {step}, {action:?}: {other}"),
        }
        assert_eq!(project.validate(), Ok(()), "шаг {step}, {action:?}");
        for track in &project.tracks {
            assert!(
                track.items.windows(2).all(|w| w[0].pos <= w[1].pos),
                "шаг {step}: элементы идут не по порядку"
            );
            for item in &track.items {
                assert!(item.len >= MIN_ITEM_LEN, "шаг {step}: слишком короткий элемент");
            }
        }
        assert!(
            project.markers.windows(2).all(|w| w[0].pos <= w[1].pos),
            "шаг {step}: маркеры идут не по порядку"
        );
    }
    let points: usize = project.tracks.iter().map(|t| t.volume_envelope.len()).sum();
    assert!(
        points > 3,
        "на огибающих осталось {points} точек: их почти не трогали"
    );
    assert!(
        done > 1500,
        "выполнилось только {done} правок: тест проверяет слишком мало"
    );
}

#[test]
fn collected_recordings_are_taken_from_their_new_place() {
    let (mut project, _, _) = one_minute();
    let before = project.clone();
    let source = project.sources[0].id;
    let copy = "/проекты/урок/проповедь.wav".to_string();
    let step = apply(
        &mut project,
        Action::CollectMedia {
            paths: vec![(source, copy.clone())],
        },
    );
    assert_eq!(step, mixpilot_editor_core::Outcome::default());
    assert_eq!(project.sources[0].path, copy);
    // звук тот же: частота и длина записи и элементы на ленте не меняются
    let (now, was) = (&project.sources[0], &before.sources[0]);
    assert_eq!(
        (now.id, now.sample_rate, now.channels, now.frames),
        (was.id, was.sample_rate, was.channels, was.frames)
    );
    assert_eq!(project.tracks, before.tracks);

    let collect = |source: SourceId, path: &str| Action::CollectMedia {
        paths: vec![(source, path.to_string())],
    };
    assert!(matches!(
        project.applied(&collect(source, &copy)),
        Err(ActionError::Nothing(_))
    ));
    assert!(matches!(
        project.applied(&collect(SourceId(999), "/проекты/урок/b.wav")),
        Err(ActionError::NoSource(SourceId(999)))
    ));
    assert!(matches!(
        project.applied(&collect(source, "  ")),
        Err(ActionError::Invalid(_))
    ));
    let action = collect(source, &copy);
    assert_eq!(
        (action.code(), action.label()),
        ("collect-media", "Собрать записи в папку проекта")
    );
}

#[test]
fn the_channel_mode_of_an_item_is_set_kept_by_a_cut_and_named() {
    let (mut project, track, item) = one_minute();
    assert_eq!(project.item(item).unwrap().channels, Channels::Stereo);
    let action = Action::SetItemChannels {
        item,
        channels: Channels::MonoLeft,
    };
    assert_eq!(
        (action.code(), action.label()),
        ("item-channels", "Режим каналов")
    );
    assert_eq!(
        apply(&mut project, action.clone()),
        mixpilot_editor_core::Outcome::default()
    );
    assert_eq!(project.item(item).unwrap().channels, Channels::MonoLeft);
    // тот же режим ещё раз ничего не меняет, а элемента, которого нет, не найти
    assert!(matches!(project.applied(&action), Err(ActionError::Nothing(_))));
    let ghost = Action::SetItemChannels {
        item: ItemId(999),
        channels: Channels::Mono,
    };
    assert_eq!(
        project.applied(&ghost).unwrap_err(),
        ActionError::NoItem(ItemId(999))
    );
    // разрез оставляет режим обоим кускам, остальное у элемента прежнее
    apply(
        &mut project,
        Action::Split {
            items: vec![item],
            at: secs(20.0),
        },
    );
    let pieces = &project.track(track).unwrap().items;
    let modes: Vec<Channels> = pieces.iter().map(|it| it.channels).collect();
    assert_eq!(modes, [Channels::MonoLeft, Channels::MonoLeft]);
    assert_eq!((pieces[0].gain_db, pieces[0].mute), (0.0, false));
    // в журнале режим записан словом урока
    let json = serde_json::to_string(&action).unwrap();
    assert_eq!(
        json,
        format!(
            r#"{{"do":"set-item-channels","item":{},"channels":"mono-l"}}"#,
            item.0
        )
    );
    assert_eq!(serde_json::from_str::<Action>(&json).unwrap(), action);
}

#[test]
fn normalizing_sets_the_gain_of_each_item_in_one_step() {
    let (mut project, track, item) = one_minute();
    apply(
        &mut project,
        Action::Split {
            items: vec![item],
            at: secs(20.0),
        },
    );
    let pieces: Vec<ItemId> = project
        .track(track)
        .unwrap()
        .items
        .iter()
        .map(|it| it.id)
        .collect();
    let gains = |project: &Project| -> Vec<f32> {
        project
            .track(track)
            .unwrap()
            .items
            .iter()
            .map(|it| it.gain_db)
            .collect()
    };
    let action = Action::Normalize {
        gains: vec![
            ItemGain {
                item: pieces[0],
                gain_db: 3.5,
            },
            ItemGain {
                item: pieces[1],
                gain_db: -2.25,
            },
        ],
    };
    assert_eq!((action.code(), action.label()), ("normalize", "Нормализовать"));
    apply(&mut project, action.clone());
    assert_eq!(gains(&project), [3.5, -2.25]);
    // те же громкости ещё раз ничего не меняют; без элементов делать нечего
    assert!(matches!(project.applied(&action), Err(ActionError::Nothing(_))));
    assert!(matches!(
        project.applied(&Action::Normalize { gains: vec![] }),
        Err(ActionError::Nothing("не выбран ни один элемент"))
    ));
    // элемента, которого нет, не найти, и тогда не меняется ничего
    let with_ghost = Action::Normalize {
        gains: vec![
            ItemGain {
                item: pieces[0],
                gain_db: 0.0,
            },
            ItemGain {
                item: ItemId(999),
                gain_db: 1.0,
            },
        ],
    };
    assert_eq!(
        project.applied(&with_ghost).unwrap_err(),
        ActionError::NoItem(ItemId(999))
    );
    assert_eq!(gains(&project), [3.5, -2.25]);
    // громче предела не бывает, а громкость не числом не ставится
    let too_loud = |gain_db: f32| Action::Normalize {
        gains: vec![ItemGain {
            item: pieces[1],
            gain_db,
        }],
    };
    apply(&mut project, too_loud(40.0));
    assert_eq!(gains(&project), [3.5, GAIN_MAX_DB]);
    assert!(matches!(
        project.applied(&too_loud(f32::NAN)),
        Err(ActionError::Invalid(_))
    ));
    // в журнале громкости записаны по элементам
    let json = serde_json::to_string(&action).unwrap();
    assert_eq!(
        json,
        format!(
            r#"{{"do":"normalize","gains":[{{"item":{},"gainDb":3.5}},{{"item":{},"gainDb":-2.25}}]}}"#,
            pieces[0].0, pieces[1].0
        )
    );
    assert_eq!(serde_json::from_str::<Action>(&json).unwrap(), action);

    // громкость нескольких элементов колесом — то же самое под своим именем: урок отличает её
    // от нормализации
    let turned = Action::SetItemGains {
        gains: vec![
            ItemGain {
                item: pieces[0],
                gain_db: 1.5,
            },
            ItemGain {
                item: pieces[1],
                gain_db: -1.5,
            },
        ],
    };
    assert_eq!(
        (turned.code(), turned.label()),
        ("item-gains", "Громкость элементов")
    );
    apply(&mut project, turned.clone());
    assert_eq!(gains(&project), [1.5, -1.5]);
    assert!(matches!(project.applied(&turned), Err(ActionError::Nothing(_))));
}

#[test]
fn channel_modes_have_lesson_words_numbers_names_and_routes() {
    let words: Vec<(&str, u8)> = Channels::ALL
        .iter()
        .map(|mode| (mode.code(), mode.number()))
        .collect();
    assert_eq!(
        words,
        [
            ("stereo", 0),
            ("reverse", 1),
            ("mono", 2),
            ("mono-l", 3),
            ("mono-r", 4)
        ]
    );
    for mode in Channels::ALL {
        assert_eq!(Channels::from_code(mode.code()), Some(mode));
        let shouted = format!(" {} ", mode.code().to_uppercase());
        assert_eq!(Channels::from_code(&shouted), Some(mode), "{shouted}");
    }
    for word in ["", "mono-x", "моно", "left"] {
        assert_eq!(Channels::from_code(word), None, "{word}");
    }
    assert_eq!(Channels::default(), Channels::Stereo);
    assert!(Channels::Stereo.is_stereo() && !Channels::Reverse.is_stereo());
    let names: Vec<(&str, &str)> = Channels::ALL
        .iter()
        .map(|mode| (mode.title(), mode.short()))
        .collect();
    assert_eq!(
        names,
        [
            ("Стерео", "стерео"),
            ("Каналы местами", "каналы местами"),
            ("Моно (сумма)", "моно (сумма)"),
            ("Моно (левый)", "моно L"),
            ("Моно (правый)", "моно R"),
        ]
    );
    let routes: Vec<(f32, f32)> = Channels::ALL.iter().map(|mode| mode.route(0.5, -0.25)).collect();
    assert_eq!(
        routes,
        [
            (0.5, -0.25),
            (-0.25, 0.5),
            (0.125, 0.125),
            (0.5, 0.5),
            (-0.25, -0.25)
        ]
    );
    // одинаковый звук в двух каналах от суммы громче не становится
    assert_eq!(Channels::Mono.route(0.3, 0.3), (0.3, 0.3));
}

/// Точки огибающей дорожки как (место, громкость) в секундах и децибелах.
fn points(project: &Project, track: TrackId) -> Vec<(f64, f32)> {
    project
        .track(track)
        .unwrap()
        .volume_envelope
        .iter()
        .map(|point| (point.pos.as_secs_f64(), point.gain_db))
        .collect()
}

#[test]
fn the_volume_envelope_goes_straight_between_its_points() {
    let point = |s: f64, gain_db: f32| EnvPoint {
        pos: secs(s),
        gain_db,
    };
    assert_eq!(
        envelope_db(&[], secs(3.0)),
        0.0,
        "без точек огибающая ничего не меняет"
    );
    let points = [
        point(1.0, 0.0),
        point(2.0, -12.0),
        point(4.0, -12.0),
        point(5.0, 6.0),
    ];
    for (at, expected) in [
        (0.0, 0.0),
        (1.0, 0.0),
        (1.5, -6.0),
        (1.75, -9.0),
        (2.0, -12.0),
        (3.0, -12.0),
        (4.5, -3.0),
        (5.0, 6.0),
        (60.0, 6.0),
    ] {
        assert!(
            (envelope_db(&points, secs(at)) - expected).abs() < 1e-4,
            "{at} с: {} вместо {expected}",
            envelope_db(&points, secs(at))
        );
    }
    // до первой точки держится её громкость
    assert_eq!(envelope_db(&[point(2.0, -6.0)], secs(1.0)), -6.0);
    // две точки в один момент: скачок, с этого момента звучит вторая
    let jump = [
        point(1.0, 0.0),
        point(2.0, 0.0),
        point(2.0, -10.0),
        point(3.0, -10.0),
    ];
    assert!(envelope_db(&jump, secs(2.0) - Time(1)).abs() < 1e-4);
    assert_eq!(envelope_db(&jump, secs(2.0)), -10.0);
}

#[test]
fn points_of_the_volume_envelope_are_added_moved_and_removed() {
    let (mut project, track, _) = one_minute();
    assert!(project.track(track).unwrap().volume_envelope.is_empty());
    let add = |pos: f64, gain_db: f32| Action::AddEnvelopePoint {
        track,
        pos: secs(pos),
        gain_db,
    };
    let action = add(10.0, -6.0);
    assert_eq!(
        (action.code(), action.label()),
        ("envelope-add", "Точка огибающей")
    );
    apply(&mut project, action);
    // точки встают по порядку времени, громкость — в пределах огибающей, место — не левее нуля
    apply(&mut project, add(5.0, 30.0));
    apply(&mut project, add(-3.0, -100.0));
    apply(&mut project, add(20.0, 0.0));
    assert_eq!(
        points(&project, track),
        [
            (0.0, ENVELOPE_MIN_DB),
            (5.0, ENVELOPE_MAX_DB),
            (10.0, -6.0),
            (20.0, 0.0)
        ]
    );
    assert_eq!((ENVELOPE_MIN_DB, ENVELOPE_MAX_DB), (-24.0, 12.0));
    // точка в тот же момент встаёт после той, что уже там
    apply(&mut project, add(10.0, -12.0));
    assert_eq!(points(&project, track)[2..4], [(10.0, -6.0), (10.0, -12.0)]);
    assert_eq!(project.track(track).unwrap().envelope_db(secs(10.0)), -12.0);

    // передвинуть: соседей точка не обгоняет
    let shift = |index: usize, pos: f64, gain_db: f32| Action::MoveEnvelopePoint {
        track,
        index,
        pos: secs(pos),
        gain_db,
    };
    assert_eq!(
        (shift(0, 0.0, 0.0).code(), shift(0, 0.0, 0.0).label()),
        ("envelope-move", "Передвинуть точку огибающей")
    );
    apply(&mut project, shift(1, 15.0, -3.0));
    assert_eq!(
        points(&project, track)[1],
        (10.0, -3.0),
        "правее соседа справа не уходит"
    );
    apply(&mut project, shift(1, 2.0, -3.0));
    assert_eq!(points(&project, track)[1], (2.0, -3.0));
    apply(&mut project, shift(1, -5.0, 50.0));
    assert_eq!(
        points(&project, track)[1],
        (0.0, ENVELOPE_MAX_DB),
        "левее соседа слева не уходит"
    );
    apply(&mut project, shift(4, 100.0, -2.0));
    assert_eq!(
        points(&project, track)[4],
        (100.0, -2.0),
        "последней точке справа места сколько угодно"
    );

    // убрать одну точку и все сразу
    let remove = Action::RemoveEnvelopePoint { track, index: 2 };
    assert_eq!(
        (remove.code(), remove.label()),
        ("envelope-remove", "Удалить точку огибающей")
    );
    let was = points(&project, track);
    apply(&mut project, remove);
    assert_eq!(points(&project, track), [was[0], was[1], was[3], was[4]]);
    let clear = Action::ClearEnvelope { track };
    assert_eq!(
        (clear.code(), clear.label()),
        ("envelope-clear", "Удалить огибающую")
    );
    apply(&mut project, clear.clone());
    assert!(points(&project, track).is_empty());
    assert_eq!(
        project.applied(&clear).unwrap_err(),
        ActionError::Nothing("на огибающей нет точек")
    );

    // чего нет, того не тронуть; громкость не числом не ставится
    let missing = [
        Action::RemoveEnvelopePoint { track, index: 0 },
        shift(0, 1.0, 0.0),
    ];
    for action in missing {
        assert!(
            matches!(project.applied(&action), Err(ActionError::Invalid(ref why)) if why == "такой точки на огибающей нет"),
            "{action:?}"
        );
    }
    assert!(matches!(
        project.applied(&add(1.0, f32::NAN)),
        Err(ActionError::Invalid(_))
    ));
    assert_eq!(
        project
            .applied(&Action::ClearEnvelope { track: TrackId(999) })
            .unwrap_err(),
        ActionError::NoTrack(TrackId(999))
    );
    // в журнале точка записана местом в тиках и громкостью
    let json = serde_json::to_string(&add(1.0, -6.0)).unwrap();
    assert_eq!(
        json,
        format!(
            r#"{{"do":"add-envelope-point","track":{},"pos":{},"gainDb":-6.0}}"#,
            track.0,
            secs(1.0).0
        )
    );
    assert_eq!(serde_json::from_str::<Action>(&json).unwrap(), add(1.0, -6.0));
}

#[test]
fn cutting_time_out_takes_the_volume_envelope_along() {
    let (mut project, track, ids) = three_pieces();
    let (other, _) = import(&mut project, "музыка", 60, None, Time::ZERO);
    for (pos, gain_db) in [(5.0, 0.0), (22.0, -6.0), (25.0, -6.0), (30.0, 0.0), (45.0, -3.0)] {
        for on in [track, other] {
            apply(
                &mut project,
                Action::AddEnvelopePoint {
                    track: on,
                    pos: secs(pos),
                    gain_db,
                },
            );
        }
    }
    let before = points(&project, track);

    // удаление без подтягивания огибающую не трогает
    let mut plain = project.clone();
    apply(
        &mut plain,
        Action::Delete {
            items: vec![ids[1]],
            ripple: false,
        },
    );
    assert_eq!(points(&plain, track), before);

    // с подтягиванием точки внутри удалённого элемента уходят, правее — едут вместе с элементами;
    // точка ровно на его конце встаёт на стык
    let mut rippled = project.clone();
    apply(
        &mut rippled,
        Action::Delete {
            items: vec![ids[1]],
            ripple: true,
        },
    );
    assert_eq!(points(&rippled, track), [(5.0, 0.0), (20.0, 0.0), (35.0, -3.0)]);
    assert_eq!(
        points(&rippled, other),
        points(&project, other),
        "чужая дорожка на месте"
    );

    // вырезанное время со всех дорожек уходит и с огибающих, даже где элементов не задело
    let cut = |tracks: Vec<TrackId>, ripple: bool| Action::DeleteRange {
        from: secs(24.0),
        to: secs(35.0),
        tracks,
        ripple,
        xfade: Time::ZERO,
    };
    let mut everywhere = project.clone();
    apply(&mut everywhere, cut(vec![], true));
    for on in [track, other] {
        assert_eq!(
            points(&everywhere, on),
            [(5.0, 0.0), (22.0, -6.0), (34.0, -3.0)],
            "дорожка {on:?}"
        );
    }
    let mut one = project.clone();
    apply(&mut one, cut(vec![track], true));
    assert_eq!(points(&one, track), [(5.0, 0.0), (22.0, -6.0), (34.0, -3.0)]);
    assert_eq!(points(&one, other), points(&project, other));
    // очистка области без подтягивания время не убирает, и точки остаются
    let mut cleared = project.clone();
    apply(&mut cleared, cut(vec![], false));
    assert_eq!(points(&cleared, track), before);

    // точка правее вырезанного на дорожке без элементов там тоже едет
    let mut empty = Project::new(RATE);
    let lone = apply(
        &mut empty,
        Action::AddTrack {
            name: String::new(),
            index: None,
        },
    )
    .track
    .unwrap();
    apply(
        &mut empty,
        Action::AddEnvelopePoint {
            track: lone,
            pos: secs(40.0),
            gain_db: -6.0,
        },
    );
    apply(&mut empty, cut(vec![], true));
    assert_eq!(points(&empty, lone), [(29.0, -6.0)]);
    assert_eq!(empty.validate(), Ok(()));

    // точка ровно в начале выреза остаётся на месте, а точка внутри уходит, даже когда правее
    // выреза точек нет
    let mut edge = Project::new(RATE);
    let lone = apply(
        &mut edge,
        Action::AddTrack {
            name: String::new(),
            index: None,
        },
    )
    .track
    .unwrap();
    for pos in [24.0, 30.0] {
        apply(
            &mut edge,
            Action::AddEnvelopePoint {
                track: lone,
                pos: secs(pos),
                gain_db: -6.0,
            },
        );
    }
    let mut rippled = edge.clone();
    apply(&mut rippled, cut(vec![], true));
    assert_eq!(points(&rippled, lone), [(24.0, -6.0)]);
}

/// Запись со входа: файл в `seconds` секунд, первые 20 мс которого записаны до начала.
fn recording(track: TrackId, name: &str, seconds: f64, pos: f64, xfade: Time) -> Action {
    Action::Record {
        track,
        path: format!("/записи/{name}.wav"),
        sample_rate: RATE,
        channels: 1,
        frames: ((seconds + 0.02) * f64::from(RATE)).round() as u64,
        pos: secs(pos),
        offset: secs(0.02),
        xfade,
    }
}

#[test]
fn a_recording_lands_on_its_track_from_the_moment_it_began() {
    let mut project = Project::new(RATE);
    let track = apply(
        &mut project,
        Action::AddTrack {
            name: "Вокал".into(),
            index: None,
        },
    )
    .track
    .unwrap();
    let action = recording(track, "Вокал, запись 1", 8.0, 3.5, secs(0.01));
    assert_eq!((action.code(), action.label()), ("record", "Запись на дорожку"));
    let outcome = apply(&mut project, action);
    assert_eq!((outcome.track, outcome.items.len()), (Some(track), 1));
    assert_eq!(outcome.source, Some(project.sources[0].id));
    let item = project.item(outcome.items[0]).unwrap();
    assert_eq!(item.name, "Вокал, запись 1", "элемент зовётся как файл");
    assert_eq!(
        (item.pos, item.len, item.offset),
        (secs(3.5), secs(8.0), secs(0.02))
    );
    // соседей нет: фейдов и лишних обрезков тоже
    assert_eq!((item.fade_in.len, item.fade_out.len), (Time::ZERO, Time::ZERO));
    assert_eq!(item.source_end(), project.sources[0].duration());
    assert_eq!(project.validate(), Ok(()));
}

#[test]
fn a_recording_over_an_item_takes_its_place_and_joins_what_is_left() {
    let (mut project, track, old) = one_minute();
    let (other, _) = import(&mut project, "музыка", 60, None, Time::ZERO);
    let ten = secs(0.01);
    let outcome = apply(&mut project, recording(track, "дубль", 5.0, 20.0, ten));
    assert_eq!(outcome.items.len(), 2, "новый элемент и правый остаток старого");
    let new = project.item(outcome.items[0]).unwrap().clone();
    let left = project.item(old).unwrap().clone();
    let right = project.item(outcome.items[1]).unwrap().clone();
    assert_eq!(new.name, "дубль");
    // слева и справа — кроссфейды в 10 мс с серединой ровно на стыке
    let five = secs(0.005);
    assert_eq!((left.pos, left.end()), (Time::ZERO, secs(20.0) + five));
    assert_eq!((new.pos, new.offset), (secs(20.0) - five, secs(0.02) - five));
    // за концом файла звука нет: запись заканчивается на полкроссфейда раньше, чем файл
    assert_eq!(new.end(), secs(25.0));
    assert_eq!(new.source_end(), project.source(new.source).unwrap().duration());
    assert_eq!((right.pos, right.end()), (secs(25.0) - ten, secs(60.0)));
    for (fade, what) in [
        (left.fade_out, "старый слева"),
        (new.fade_in, "новый в начале"),
        (new.fade_out, "новый в конце"),
        (right.fade_in, "старый справа"),
    ] {
        assert_eq!((fade.len, fade.shape), (ten, FadeShape::EqualPower), "{what}");
    }
    // звук старых кусков с места не сдвинулся
    assert_eq!(right.offset, right.pos);
    assert_eq!(
        layout(&project, other),
        vec![(0.0, 60.0, 0.0)],
        "чужая дорожка цела"
    );
    assert_eq!(project.validate(), Ok(()));
}

#[test]
fn without_auto_crossfade_a_recording_stands_butted() {
    let (mut project, track, old) = one_minute();
    let outcome = apply(&mut project, recording(track, "дубль", 5.0, 20.0, Time::ZERO));
    let new = project.item(outcome.items[0]).unwrap();
    assert_eq!((new.pos, new.end()), (secs(20.0), secs(25.0)));
    assert_eq!(project.item(old).unwrap().end(), secs(20.0));
    let right = project.item(outcome.items[1]).unwrap();
    assert_eq!((right.pos, right.offset), (secs(25.0), secs(25.0)));
    assert!(project
        .track(track)
        .unwrap()
        .items
        .iter()
        .all(|item| item.fade_in.len.is_zero() && item.fade_out.len.is_zero()));
}

#[test]
fn a_recording_covers_whole_items_and_may_go_past_the_end() {
    let mut project = Project::new(RATE);
    let (track, first) = import(&mut project, "а", 4, None, Time::ZERO);
    let (_, second) = import(&mut project, "б", 2, Some(track), secs(6.0));
    let (_, third) = import(&mut project, "в", 4, Some(track), secs(10.0));
    // с 5-й секунды по 30-ю: «б» и «в» под записью целиком, «а» не задет
    let outcome = apply(&mut project, recording(track, "дубль", 25.0, 5.0, secs(0.01)));
    assert_eq!(outcome.items.len(), 1);
    assert!(project.item(first).is_some());
    assert!(project.item(second).is_none() && project.item(third).is_none());
    assert_eq!(layout(&project, track), vec![(0.0, 4.0, 0.0), (5.0, 25.0, 0.02)]);
    assert_eq!(project.end(), secs(30.0));
    // запись ровно от конца соседа: звука за его краем нет, стык остаётся встык
    let outcome = apply(&mut project, recording(track, "хвост", 1.0, 30.0, secs(0.01)));
    let tail = project.item(outcome.items[0]).unwrap();
    assert_eq!((tail.pos, tail.fade_in.len), (secs(30.0), Time::ZERO));
}

#[test]
fn a_recording_needs_a_track_a_file_and_some_sound() {
    let (project, track, _) = one_minute();
    let nowhere = recording(TrackId(99), "дубль", 5.0, 0.0, Time::ZERO);
    assert_eq!(
        project.applied(&nowhere).unwrap_err(),
        ActionError::NoTrack(TrackId(99))
    );
    // звук кончился раньше начала
    let short = recording(track, "дубль", 0.0, 0.0, Time::ZERO);
    let early = recording(track, "дубль", 5.0, -1.0, Time::ZERO);
    let mut nameless = recording(track, "дубль", 5.0, 0.0, Time::ZERO);
    if let Action::Record { path, .. } = &mut nameless {
        path.clear();
    }
    for refused in [short, early, nameless] {
        let error = project.applied(&refused).unwrap_err();
        assert!(matches!(error, ActionError::Invalid(_)), "{refused:?}: {error}");
    }
}

#[test]
fn a_very_short_recording_over_a_long_item_is_not_shortened_further() {
    let (mut project, track, _) = one_minute();
    // короче кроссфейда: стыки остаются встык, но запись цела
    let outcome = apply(&mut project, recording(track, "щелчок", 0.004, 20.0, secs(0.01)));
    let item = project.item(outcome.items[0]).unwrap();
    assert_eq!((item.pos, item.len), (secs(20.0), secs(0.004)));
    assert_eq!(project.validate(), Ok(()));
}

/// Кусок записи, который на ленте лежит там же, где в записи.
fn piece(source: SourceId, name: &str, from: f64, to: f64) -> NewItem {
    let fade = |len| Fade {
        len: secs(len),
        shape: FadeShape::Fast,
    };
    NewItem {
        source,
        name: name.into(),
        pos: secs(from),
        len: secs(to - from),
        offset: secs(from),
        gain_db: 0.0,
        mute: false,
        channels: Channels::Stereo,
        fade_in: fade(1.0),
        fade_out: fade(2.0),
    }
}

fn new_track(name: &str, items: Vec<NewItem>) -> NewTrack {
    NewTrack {
        keep: None,
        like: None,
        name: name.into(),
        mute: false,
        items: Some(items),
    }
}

fn names(project: &Project) -> Vec<&str> {
    project.tracks.iter().map(|track| track.name.as_str()).collect()
}

#[test]
fn a_long_recording_is_laid_out_on_tracks_in_one_step() {
    let mut project = Project::new(RATE);
    import(&mut project, "до", 5, None, Time::ZERO);
    let (long, item) = import(&mut project, "служение", 60, None, Time::ZERO);
    import(&mut project, "после", 5, None, Time::ZERO);
    let source = project.item(item).unwrap().source;
    let mut rest = new_track(
        "Убрано",
        vec![piece(source, "б", 40.0, 60.0), piece(source, "а", 0.0, 10.0)],
    );
    rest.mute = true;
    let arrange = Action::Arrange {
        remove: vec![long],
        tracks: vec![
            new_track("01 Хор", vec![piece(source, "Песня", 10.0, 25.0)]),
            new_track(" 02 Слово ", vec![piece(source, "Проповедь", 25.0, 40.0)]),
            rest,
        ],
    };
    assert_eq!(
        (arrange.code(), arrange.label()),
        ("arrange", "Разложить по дорожкам")
    );
    let outcome = apply(&mut project, arrange);
    // номера встали на место длинной записи, соседние дорожки не сдвинулись
    assert_eq!(names(&project), ["до", "01 Хор", "02 Слово", "Убрано", "после"]);
    assert_eq!(outcome.tracks.len(), 3);
    assert_eq!((outcome.items.len(), project.end()), (4, secs(60.0)));
    assert_eq!(layout(&project, outcome.tracks[1]), [(25.0, 15.0, 25.0)]);
    assert_eq!(
        layout(&project, outcome.tracks[2]),
        [(0.0, 10.0, 0.0), (40.0, 20.0, 40.0)]
    );
    let muted: Vec<bool> = project.tracks.iter().map(|track| track.mute).collect();
    assert_eq!(muted, [false, false, false, true, false]);
    let song = &project.track(outcome.tracks[0]).unwrap().items[0];
    assert_eq!(
        (song.name.as_str(), song.fade_in.len, song.fade_out.len),
        ("Песня", secs(1.0), secs(2.0))
    );
}

#[test]
fn a_kept_track_changes_its_items_and_keeps_its_sound() {
    let (mut project, long, item) = one_minute();
    let source = project.item(item).unwrap().source;
    let laid = apply(
        &mut project,
        Action::Arrange {
            remove: vec![long],
            tracks: vec![
                new_track("01 Хор", vec![piece(source, "а", 0.0, 20.0)]),
                new_track("02 Хор", vec![piece(source, "б", 20.0, 40.0)]),
                new_track("03 Слово", vec![piece(source, "в", 40.0, 60.0)]),
            ],
        },
    );
    let [first, second, third] = laid.tracks[..] else {
        panic!("дорожек не три: {laid:?}");
    };
    apply(
        &mut project,
        Action::SetTrackGain {
            track: first,
            gain_db: -3.0,
        },
    );
    apply(
        &mut project,
        Action::SetTrackMute {
            track: third,
            mute: true,
        },
    );
    let old = project.track(third).unwrap().items.clone();
    // первые два номера склеены, у третьего поменялся только порядковый номер
    let keep = |track, name: &str, items| NewTrack {
        keep: Some(track),
        like: None,
        name: name.into(),
        mute: false,
        items,
    };
    let outcome = apply(
        &mut project,
        Action::Arrange {
            remove: vec![second],
            tracks: vec![
                keep(first, "01 Хор", Some(vec![piece(source, "а", 0.0, 40.0)])),
                keep(third, "02 Слово", None),
            ],
        },
    );
    assert_eq!(outcome.tracks, [first, third]);
    assert_eq!(names(&project), ["01 Хор", "02 Слово"]);
    assert_eq!(layout(&project, first), [(0.0, 40.0, 0.0)]);
    assert_eq!(project.track(first).unwrap().gain_db, -3.0);
    assert!(project.track(third).unwrap().mute, "кнопку M нажал человек");
    assert_eq!(project.track(third).unwrap().items, old);
}

#[test]
fn a_new_track_can_sound_like_the_one_it_replaces() {
    let (mut project, long, item) = one_minute();
    let source = project.item(item).unwrap().source;
    apply(
        &mut project,
        Action::SetTrackGain {
            track: long,
            gain_db: 4.0,
        },
    );
    apply(
        &mut project,
        Action::SetTrackSolo {
            track: long,
            solo: true,
        },
    );
    apply(
        &mut project,
        Action::SetTrackDelay {
            track: long,
            delay: Time::from_millis(-30),
        },
    );
    let effect = apply(
        &mut project,
        Action::AddEffect {
            chain: long.into(),
            effect: EffectType::Equalizer.fresh(),
            index: None,
        },
    );
    let mut quiet = piece(source, "б", 30.0, 60.0);
    quiet.mute = true;
    let like = |name: &str, mute, piece| NewTrack {
        like: Some(long),
        mute,
        ..new_track(name, vec![piece])
    };
    let outcome = apply(
        &mut project,
        Action::Arrange {
            remove: vec![long],
            tracks: vec![
                like("01 Хор", false, piece(source, "а", 0.0, 30.0)),
                like("Убрано", true, quiet),
            ],
        },
    );
    let [song, removed] = outcome.tracks[..]
        .iter()
        .map(|id| project.track(*id).unwrap())
        .collect::<Vec<_>>()[..]
    else {
        panic!("дорожек не две: {outcome:?}");
    };
    assert_eq!((song.gain_db, removed.gain_db), (4.0, 4.0));
    assert_eq!(
        (song.delay, removed.delay),
        (Time::from_millis(-30), Time::from_millis(-30))
    );
    assert_eq!(
        (song.mute, song.solo, removed.mute, removed.solo),
        (false, false, true, false)
    );
    assert_eq!((song.items[0].mute, removed.items[0].mute), (false, true));
    // эффекты те же, но у каждой дорожки свои
    let ids: Vec<_> = [song, removed].iter().map(|track| track.fx[0].id).collect();
    assert!(
        ids[0] != ids[1] && !ids.contains(&effect.effect.unwrap()),
        "{ids:?}"
    );
    assert_eq!(project.validate(), Ok(()));
}

#[test]
fn an_arrangement_that_does_not_fit_changes_nothing() {
    let (project, track, item) = one_minute();
    let source = project.item(item).unwrap().source;
    let arrange = |remove: Vec<TrackId>, tracks| Action::Arrange { remove, tracks };
    let one = |piece| vec![new_track("01", vec![piece])];
    let kept = NewTrack {
        keep: Some(track),
        ..new_track("01", Vec::new())
    };
    for refused in [
        arrange(vec![track], Vec::new()),
        arrange(vec![track], one(piece(source, "за концом", 50.0, 61.0))),
        arrange(vec![track], one(piece(source, "пустой", 5.0, 5.0))),
        arrange(vec![track], one(piece(source, "до начала", -1.0, 5.0))),
        arrange(vec![track], vec![kept.clone()]),
        arrange(Vec::new(), vec![kept.clone(), kept]),
    ] {
        let error = project.applied(&refused).unwrap_err();
        assert!(matches!(error, ActionError::Invalid(_)), "{refused:?}: {error}");
    }
    let nowhere = arrange(vec![TrackId(99)], one(piece(source, "а", 0.0, 5.0)));
    assert_eq!(
        project.applied(&nowhere).unwrap_err(),
        ActionError::NoTrack(TrackId(99))
    );
    let unknown = arrange(vec![track], one(piece(SourceId(77), "а", 0.0, 5.0)));
    assert_eq!(
        project.applied(&unknown).unwrap_err(),
        ActionError::NoSource(SourceId(77))
    );
}

#[test]
fn an_arrangement_goes_to_the_journal_and_back() {
    let (project, track, item) = one_minute();
    let source = project.item(item).unwrap().source;
    let action = Action::Arrange {
        remove: vec![track],
        tracks: vec![new_track("01", vec![piece(source, "а", 0.0, 5.0)])],
    };
    let text = serde_json::to_string(&action).unwrap();
    assert!(text.starts_with(r#"{"do":"arrange""#), "{text}");
    assert_eq!(serde_json::from_str::<Action>(&text).unwrap(), action);
}
