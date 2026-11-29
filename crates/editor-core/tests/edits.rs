//! Правки проекта: что именно делает каждое действие и где оно останавливается.

use mixpilot_editor_core::{
    Action, ActionError, Channels, Fade, FadeShape, ItemId, Project, SourceId, Time, TrackId, MIN_ITEM_LEN,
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
            match next(11) {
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
                _ => Action::AddRegion {
                    from: time,
                    to: time + Time::from_millis(next(5000) as i64 + 1),
                    name: format!("о{step}"),
                },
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
