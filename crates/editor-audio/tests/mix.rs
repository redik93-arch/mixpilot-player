//! Сведение проекта в звук: что именно звучит на каждом кадре.

mod common;

use common::{
    bank, import, left, mix, mix_in_blocks, noise, peak, right, run, scratch, secs, sine, write_wav,
};
use mixpilot_editor_audio::{db_to_gain, item_peak, Library, SampleFormat, SourceBank, WavFile};
use mixpilot_editor_core::{envelope_db, Action, Channels, FadeShape, Project, Time};

fn frames_time(frames: i64, rate: u32) -> Time {
    Time::from_frames(frames, rate)
}

#[test]
fn an_untouched_item_plays_the_file_bit_for_bit() {
    let dir = scratch("mix-exact");
    let stereo = noise(1, 2 * 4000, 24);
    let mono = noise(2, 3000, 24);
    write_wav(&dir.join("st.wav"), 48_000, 2, SampleFormat::Pcm24, &stereo);
    write_wav(&dir.join("mono.wav"), 48_000, 1, SampleFormat::Pcm24, &mono);

    let mut project = Project::new(48_000);
    import(&mut project, &dir.join("st.wav"), Time::ZERO, None);
    let out = mix(&project, &bank(&project), 48_000, 0, 4000);
    assert_eq!(out, stereo);

    // моно идёт в оба канала как есть
    let mut project = Project::new(48_000);
    import(&mut project, &dir.join("mono.wav"), Time::ZERO, None);
    let out = mix(&project, &bank(&project), 48_000, 0, 3000);
    assert_eq!(left(&out), mono);
    assert_eq!(right(&out), mono);
}

#[test]
fn position_and_trim_pick_the_right_samples() {
    let dir = scratch("mix-trim");
    let mono = noise(3, 5000, 24);
    write_wav(&dir.join("a.wav"), 48_000, 1, SampleFormat::Pcm24, &mono);
    let mut project = Project::new(48_000);
    // запись лежит с кадра 1000, слева срезано 200 кадров, справа 300
    let (item, _) = import(&mut project, &dir.join("a.wav"), frames_time(1000, 48_000), None);
    run(
        &mut project,
        Action::TrimStart {
            item,
            to: frames_time(1200, 48_000),
        },
    );
    run(
        &mut project,
        Action::TrimEnd {
            item,
            to: frames_time(5700, 48_000),
        },
    );
    let out = left(&mix(&project, &bank(&project), 48_000, 0, 7000));
    assert!(out[..1200].iter().all(|&s| s == 0.0));
    assert_eq!(out[1200..5700], mono[200..4700]);
    assert!(out[5700..].iter().all(|&s| s == 0.0));

    // блок можно начать с любого кадра, в том числе левее начала проекта
    let part = left(&mix(&project, &bank(&project), 48_000, 3333, 100));
    assert_eq!(part[..], mono[2333..2433]);
    let early = left(&mix(&project, &bank(&project), 48_000, -50, 100));
    assert!(early.iter().all(|&s| s == 0.0));
}

#[test]
fn a_cut_changes_nothing_in_the_sound() {
    let dir = scratch("mix-split");
    let stereo = noise(4, 2 * 6000, 24);
    write_wav(&dir.join("a.wav"), 48_000, 2, SampleFormat::Pcm24, &stereo);
    let mut project = Project::new(48_000);
    let (item, _) = import(&mut project, &dir.join("a.wav"), frames_time(100, 48_000), None);
    let whole = mix(&project, &bank(&project), 48_000, 0, 6200);
    run(
        &mut project,
        Action::Split {
            items: vec![item],
            at: frames_time(2500, 48_000),
        },
    );
    let first = project.tracks[0].items[0].id;
    run(
        &mut project,
        Action::Split {
            items: vec![first],
            at: frames_time(777, 48_000),
        },
    );
    assert_eq!(project.item_count(), 3);
    assert_eq!(mix(&project, &bank(&project), 48_000, 0, 6200), whole);
}

#[test]
fn the_result_does_not_depend_on_block_sizes() {
    let dir = scratch("mix-blocks");
    write_wav(
        &dir.join("a48.wav"),
        48_000,
        2,
        SampleFormat::Pcm24,
        &noise(5, 2 * 30_000, 24),
    );
    write_wav(
        &dir.join("b44.wav"),
        44_100,
        1,
        SampleFormat::Pcm16,
        &noise(6, 30_000, 16),
    );
    write_wav(
        &dir.join("c96.wav"),
        96_000,
        2,
        SampleFormat::Float32,
        &noise(7, 2 * 50_000, 24),
    );
    let mut project = Project::new(48_000);
    let (a, track_a) = import(&mut project, &dir.join("a48.wav"), secs(0.05), None);
    let (b, track_b) = import(&mut project, &dir.join("b44.wav"), secs(0.1), None);
    let (c, _) = import(&mut project, &dir.join("c96.wav"), secs(0.2), None);
    // запись на той же частоте, но сдвинутая на долю кадра: считается через фильтр
    let (d, _) = import(
        &mut project,
        &dir.join("a48.wav"),
        Time(secs(0.3).0 + 7001),
        Some(track_a),
    );
    run(
        &mut project,
        Action::TrimEnd {
            item: a,
            to: secs(0.3),
        },
    );
    run(
        &mut project,
        Action::SetFadeIn {
            item: a,
            len: secs(0.11),
            shape: FadeShape::EqualPower,
        },
    );
    run(
        &mut project,
        Action::SetFadeOut {
            item: a,
            len: secs(0.07),
            shape: FadeShape::Smooth,
        },
    );
    run(
        &mut project,
        Action::SetFadeIn {
            item: b,
            len: secs(0.2),
            shape: FadeShape::Slow,
        },
    );
    run(
        &mut project,
        Action::SetFadeOut {
            item: c,
            len: secs(0.3),
            shape: FadeShape::Fast,
        },
    );
    run(
        &mut project,
        Action::SetFadeOut {
            item: d,
            len: secs(0.05),
            shape: FadeShape::Linear,
        },
    );
    run(
        &mut project,
        Action::SetItemGain {
            item: b,
            gain_db: -3.5,
        },
    );
    run(
        &mut project,
        Action::SetTrackGain {
            track: track_b,
            gain_db: 2.0,
        },
    );
    run(
        &mut project,
        Action::SetTrackPan {
            track: track_b,
            pan: -0.4,
        },
    );
    let bank = bank(&project);

    for rate in [48_000u32, 44_100] {
        let frames = 50_000;
        let whole = mix(&project, &bank, rate, 0, frames);
        assert!(peak(&whole) > 0.1);
        for sizes in [
            &[1024usize][..],
            &[1, 7, 480, 4096, 333],
            &[8192],
            &[50_000],
            &[5],
        ] {
            if sizes == [5] && rate != 48_000 {
                continue; // по пять кадров достаточно одного прохода
            }
            let parts = mix_in_blocks(&project, &bank, rate, 0, frames, sizes);
            assert!(parts == whole, "частота {rate}, куски {sizes:?}");
        }
        // и с середины
        let tail = mix(&project, &bank, rate, 12_345, 20_000);
        assert!(
            tail[..] == whole[12_345 * 2..32_345 * 2],
            "частота {rate}, с середины"
        );
    }
}

#[test]
fn gain_pan_mute_and_solo() {
    let dir = scratch("mix-gain");
    let a = vec![0.5f32; 2 * 1000]; // стерео, оба канала по 0,5
    let b = vec![0.25f32; 1000];
    write_wav(&dir.join("a.wav"), 48_000, 2, SampleFormat::Float32, &a);
    write_wav(&dir.join("b.wav"), 48_000, 1, SampleFormat::Float32, &b);
    let mut project = Project::new(48_000);
    let (item_a, track_a) = import(&mut project, &dir.join("a.wav"), Time::ZERO, None);
    let (_, track_b) = import(&mut project, &dir.join("b.wav"), Time::ZERO, None);
    let at = |project: &Project| {
        let out = mix(project, &bank(project), 48_000, 500, 1);
        (out[0], out[1])
    };
    let close = |got: (f32, f32), want: (f32, f32)| {
        assert!(
            (got.0 - want.0).abs() < 1e-6 && (got.1 - want.1).abs() < 1e-6,
            "{got:?} вместо {want:?}"
        );
    };
    // дорожки складываются
    assert_eq!(at(&project), (0.75, 0.75));

    // громкость элемента и дорожки перемножаются
    let mut p = project.clone();
    run(
        &mut p,
        Action::SetItemGain {
            item: item_a,
            gain_db: -6.0,
        },
    );
    run(
        &mut p,
        Action::SetTrackGain {
            track: track_a,
            gain_db: 3.0,
        },
    );
    let g = db_to_gain(-6.0) * db_to_gain(3.0);
    close(at(&p), (0.5 * g + 0.25, 0.5 * g + 0.25));

    // панорама как баланс: влево уходит правый канал, левый остаётся в полную силу
    let mut p = project.clone();
    run(
        &mut p,
        Action::SetTrackPan {
            track: track_a,
            pan: -1.0,
        },
    );
    close(at(&p), (0.75, 0.25));
    let mut p = project.clone();
    run(
        &mut p,
        Action::SetTrackPan {
            track: track_b,
            pan: 0.5,
        },
    );
    close(at(&p), (0.5 + 0.125, 0.75));

    // выключенная дорожка и выключенный элемент молчат
    let mut p = project.clone();
    run(
        &mut p,
        Action::SetTrackMute {
            track: track_a,
            mute: true,
        },
    );
    assert_eq!(at(&p), (0.25, 0.25));
    let mut p = project.clone();
    run(
        &mut p,
        Action::SetItemMute {
            item: item_a,
            mute: true,
        },
    );
    assert_eq!(at(&p), (0.25, 0.25));

    // соло: звучат только дорожки с соло; выключенная молчит и с соло
    let mut p = project.clone();
    run(
        &mut p,
        Action::SetTrackSolo {
            track: track_a,
            solo: true,
        },
    );
    assert_eq!(at(&p), (0.5, 0.5));
    run(
        &mut p,
        Action::SetTrackSolo {
            track: track_b,
            solo: true,
        },
    );
    assert_eq!(at(&p), (0.75, 0.75));
    run(
        &mut p,
        Action::SetTrackMute {
            track: track_a,
            mute: true,
        },
    );
    assert_eq!(at(&p), (0.25, 0.25));

    // −150 дБ и ниже: тишина
    assert_eq!(db_to_gain(-150.0), 0.0);
    assert_eq!(db_to_gain(0.0), 1.0);
    assert!((db_to_gain(-6.0206) - 0.5).abs() < 1e-5);
}

#[test]
fn the_master_turns_everything_down_or_off() {
    let dir = scratch("mix-master");
    let stereo = noise(3, 2 * 1000, 24);
    write_wav(&dir.join("a.wav"), 48_000, 2, SampleFormat::Pcm24, &stereo);
    write_wav(
        &dir.join("b.wav"),
        48_000,
        1,
        SampleFormat::Float32,
        &vec![0.25f32; 1000],
    );
    let mut project = Project::new(48_000);
    let (_, track_a) = import(&mut project, &dir.join("a.wav"), Time::ZERO, None);
    import(&mut project, &dir.join("b.wav"), Time::ZERO, None);
    let plain = mix(&project, &bank(&project), 48_000, 0, 1000);

    // мастер на −6 дБ: тише всё сразу, громкость дорожки с ним перемножается
    let mut p = project.clone();
    run(
        &mut p,
        Action::SetTrackGain {
            track: track_a,
            gain_db: 3.0,
        },
    );
    let louder = mix(&p, &bank(&p), 48_000, 0, 1000);
    run(&mut p, Action::SetMasterGain { gain_db: -6.0 });
    let master = db_to_gain(-6.0);
    let out = mix(&p, &bank(&p), 48_000, 0, 1000);
    for (k, (got, was)) in out.iter().zip(&louder).enumerate() {
        assert!(
            (got - was * master).abs() < 1e-6,
            "сэмпл {k}: {got} вместо {}",
            was * master
        );
    }

    // заглушённый мастер молчит, даже с соло на дорожке
    run(
        &mut p,
        Action::SetTrackSolo {
            track: track_a,
            solo: true,
        },
    );
    run(&mut p, Action::SetMasterMute { mute: true });
    assert!(mix(&p, &bank(&p), 48_000, 0, 1000).iter().all(|&s| s == 0.0));

    // мастер вернули на 0 дБ: звук ровно тот, что был, бит в бит
    let mut p = project.clone();
    run(&mut p, Action::SetMasterGain { gain_db: -6.0 });
    run(&mut p, Action::SetMasterGain { gain_db: 0.0 });
    assert_eq!(mix(&p, &bank(&p), 48_000, 0, 1000), plain);
}

#[test]
fn fades_follow_their_shape() {
    let dir = scratch("mix-fades");
    write_wav(
        &dir.join("one.wav"),
        48_000,
        1,
        SampleFormat::Float32,
        &vec![1.0f32; 48_000],
    );
    let mut project = Project::new(48_000);
    let (item, _) = import(&mut project, &dir.join("one.wav"), secs(1.0), None);
    for shape in FadeShape::ALL {
        let mut p = project.clone();
        run(
            &mut p,
            Action::SetFadeIn {
                item,
                len: secs(0.1),
                shape,
            },
        );
        run(
            &mut p,
            Action::SetFadeOut {
                item,
                len: secs(0.2),
                shape,
            },
        );
        let out = left(&mix(&p, &bank(&p), 48_000, 48_000, 48_000));
        // нарастание: с нуля, по форме, до полной громкости
        assert_eq!(out[0], 0.0, "{shape:?}");
        for k in [1usize, 1200, 2400, 4799] {
            let want = shape.gain(k as f64 / 4800.0) as f32;
            assert!(
                (out[k] - want).abs() < 1e-6,
                "{shape:?}, кадр {k}: {} вместо {want}",
                out[k]
            );
        }
        assert_eq!(out[4800], 1.0, "{shape:?}");
        assert_eq!(out[20_000], 1.0, "{shape:?}");
        // затухание: последние 0,2 с, к нулю в конце элемента
        assert_eq!(out[38_399], 1.0, "{shape:?}");
        for k in [38_400usize, 40_000, 43_200, 47_999] {
            let want = shape.gain((48_000 - k) as f64 / 9600.0) as f32;
            assert!(
                (out[k] - want).abs() < 1e-6,
                "{shape:?}, кадр {k}: {} вместо {want}",
                out[k]
            );
        }
        assert!(out[47_999] < 0.02, "{shape:?}: {}", out[47_999]);
        // звук нарастает и затухает без скачков назад
        assert!(out[..4800].windows(2).all(|w| w[1] >= w[0]), "{shape:?}");
        assert!(out[38_400..].windows(2).all(|w| w[1] <= w[0]), "{shape:?}");
    }
}

#[test]
fn overlapping_fades_multiply() {
    let dir = scratch("mix-fades-overlap");
    write_wav(
        &dir.join("one.wav"),
        48_000,
        1,
        SampleFormat::Float32,
        &vec![1.0f32; 4800],
    );
    let mut project = Project::new(48_000);
    let (item, _) = import(&mut project, &dir.join("one.wav"), Time::ZERO, None);
    run(
        &mut project,
        Action::SetFadeIn {
            item,
            len: secs(0.06),
            shape: FadeShape::Linear,
        },
    );
    run(
        &mut project,
        Action::SetFadeOut {
            item,
            len: secs(0.04),
            shape: FadeShape::Linear,
        },
    );
    let item = &project.tracks[0].items[0];
    assert_eq!(
        item.fade_in.len + item.fade_out.len,
        item.len,
        "ядро держит фейды в длине элемента"
    );
    let out = left(&mix(&project, &bank(&project), 48_000, 0, 4800));
    assert!((out[1440] - 0.5).abs() < 1e-6);
    assert!((out[2880] - 1.0).abs() < 1e-6);
    assert!((out[3840] - 0.5).abs() < 1e-6);
}

#[test]
fn a_recording_at_another_rate_keeps_pitch_level_and_length() {
    let dir = scratch("mix-resample");
    // секунда тона 1 кГц на 44,1 кГц в проекте на 48 кГц
    let tone = sine(44_100, 1000.0, 44_100, 0.5);
    write_wav(&dir.join("t.wav"), 44_100, 1, SampleFormat::Float32, &tone);
    let mut project = Project::new(48_000);
    import(&mut project, &dir.join("t.wav"), secs(0.5), None);
    assert_eq!(project.end(), secs(1.5));
    let out = left(&mix(&project, &bank(&project), 48_000, 0, 96_000));
    assert!(out[..24_000].iter().all(|&s| s == 0.0));
    assert!(out[72_000..].iter().all(|&s| s == 0.0));
    // вдали от краёв это тот же тон: та же высота, тот же уровень, то же место
    for n in (24_100..71_900).step_by(97) {
        let t = (n - 24_000) as f64 / 48_000.0;
        let want = 0.5 * (2.0 * std::f64::consts::PI * 1000.0 * t).sin();
        assert!(
            (out[n] as f64 - want).abs() < 2e-4,
            "кадр {n}: {} вместо {want}",
            out[n]
        );
    }

    // и наоборот: запись на 48 кГц в сведении на 44,1 кГц
    let tone = sine(48_000, 1000.0, 48_000, 0.5);
    write_wav(
        &dir.join("t48.wav"),
        48_000,
        2,
        SampleFormat::Float32,
        &tone.iter().flat_map(|&s| [s, -s]).collect::<Vec<_>>(),
    );
    let mut project = Project::new(44_100);
    import(&mut project, &dir.join("t48.wav"), Time::ZERO, None);
    let out = mix(&project, &bank(&project), 44_100, 0, 44_100);
    for n in (200..43_900).step_by(89) {
        let want = 0.5 * (2.0 * std::f64::consts::PI * 1000.0 * n as f64 / 44_100.0).sin();
        assert!((out[n * 2] as f64 - want).abs() < 2e-4, "кадр {n}");
        assert!((out[n * 2 + 1] as f64 + want).abs() < 2e-4, "кадр {n}, правый");
    }
}

#[test]
fn a_shift_by_a_part_of_a_frame_moves_the_sound_by_that_part() {
    let dir = scratch("mix-subframe");
    let tone = sine(48_000, 2000.0, 9600, 0.5);
    write_wav(&dir.join("t.wav"), 48_000, 1, SampleFormat::Float32, &tone);
    let mut project = Project::new(48_000);
    // сдвиг на четверть кадра вправо
    let quarter = Time::from_frames(1, 48_000).0 / 4;
    import(&mut project, &dir.join("t.wav"), Time(quarter), None);
    let out = left(&mix(&project, &bank(&project), 48_000, 0, 9600));
    for n in (100..9500).step_by(53) {
        let want = 0.5 * (2.0 * std::f64::consts::PI * 2000.0 * (n as f64 - 0.25) / 48_000.0).sin();
        assert!(
            (out[n] as f64 - want).abs() < 2e-4,
            "кадр {n}: {} вместо {want}",
            out[n]
        );
    }
}

#[test]
fn a_missing_recording_is_silent_and_reported() {
    let dir = scratch("mix-missing");
    write_wav(
        &dir.join("a.wav"),
        48_000,
        1,
        SampleFormat::Float32,
        &vec![0.5f32; 1000],
    );
    write_wav(
        &dir.join("b.wav"),
        48_000,
        1,
        SampleFormat::Float32,
        &vec![0.25f32; 1000],
    );
    let mut project = Project::new(48_000);
    import(&mut project, &dir.join("a.wav"), Time::ZERO, None);
    let (_, track_b) = import(&mut project, &dir.join("b.wav"), Time::ZERO, None);
    let _ = track_b;
    std::fs::remove_file(dir.join("b.wav")).unwrap();

    let mut library = Library::default();
    let (bank, problems) = library.bank(&project);
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].0, project.sources[1].id);
    let out = mix(&project, &bank, 48_000, 0, 1000);
    assert!(out.iter().all(|&s| s == 0.5));

    // ошибка запоминается, пока запись не попросят открыть заново
    write_wav(
        &dir.join("b.wav"),
        48_000,
        1,
        SampleFormat::Float32,
        &vec![0.25f32; 1000],
    );
    assert_eq!(library.bank(&project).1.len(), 1);
    library.forget(&project.sources[1].path);
    let (bank, problems) = library.bank(&project);
    assert!(problems.is_empty());
    assert!(mix(&project, &bank, 48_000, 0, 1000).iter().all(|&s| s == 0.75));

    // без записей вообще проект звучит тишиной
    assert!(mix(&project, &SourceBank::default(), 48_000, 0, 100)
        .iter()
        .all(|&s| s == 0.0));
}

#[test]
fn the_library_opens_a_file_once() {
    let dir = scratch("mix-library");
    write_wav(
        &dir.join("a.wav"),
        48_000,
        1,
        SampleFormat::Float32,
        &vec![0.5f32; 100],
    );
    let mut library = Library::default();
    let path = dir.join("a.wav").to_string_lossy().into_owned();
    let first = library.open(&path).unwrap();
    let second = library.open(&path).unwrap();
    assert!(std::sync::Arc::ptr_eq(&first, &second));
    assert!(library.open(&dir.join("нет.wav").to_string_lossy()).is_err());
}

#[test]
fn the_channel_mode_picks_what_plays_in_each_ear() {
    let dir = scratch("mix-channels");
    let stereo = noise(7, 2 * 3000, 24);
    let mono = noise(8, 3000, 24);
    write_wav(&dir.join("st.wav"), 48_000, 2, SampleFormat::Pcm24, &stereo);
    write_wav(&dir.join("mono.wav"), 48_000, 1, SampleFormat::Pcm24, &mono);
    let pair = |a: &[f32], b: &[f32]| a.iter().zip(b).flat_map(|(x, y)| [*x, *y]).collect::<Vec<f32>>();
    let half = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| (x + y) * 0.5).collect::<Vec<f32>>();
    // что должно звучать при каждом режиме, когда без режима звучит `plain`
    let routed = |plain: &[f32], mode: Channels| {
        let (l, r) = (left(plain), right(plain));
        match mode {
            Channels::Stereo => plain.to_vec(),
            Channels::Reverse => pair(&r, &l),
            Channels::Mono => {
                let both = half(&l, &r);
                pair(&both, &both)
            }
            Channels::MonoLeft => pair(&l, &l),
            Channels::MonoRight => pair(&r, &r),
        }
    };

    let mut project = Project::new(48_000);
    let (item, _) = import(&mut project, &dir.join("st.wav"), Time::ZERO, None);
    // с пересчётом частоты режим берёт уже пересчитанные каналы
    let resampled = mix(&project, &bank(&project), 44_100, 0, 2700);
    for mode in Channels::ALL {
        let mut p = project.clone();
        if mode != Channels::Stereo {
            run(&mut p, Action::SetItemChannels { item, channels: mode });
        }
        // без пересчёта кадры записи идут бит в бит, только по своим каналам
        assert_eq!(
            mix(&p, &bank(&p), 48_000, 0, 3000),
            routed(&stereo, mode),
            "{mode:?}"
        );
        assert_eq!(
            mix(&p, &bank(&p), 44_100, 0, 2700),
            routed(&resampled, mode),
            "{mode:?} с пересчётом"
        );
    }

    // у одноканальной записи режим ничего не меняет
    let mut project = Project::new(48_000);
    let (item, _) = import(&mut project, &dir.join("mono.wav"), Time::ZERO, None);
    let plain = mix(&project, &bank(&project), 48_000, 0, 3000);
    for mode in Channels::ALL {
        let mut p = project.clone();
        if mode != Channels::Stereo {
            run(&mut p, Action::SetItemChannels { item, channels: mode });
        }
        assert_eq!(mix(&p, &bank(&p), 48_000, 0, 3000), plain, "{mode:?}");
    }
}

#[test]
fn the_volume_envelope_shapes_the_track_frame_by_frame() {
    let dir = scratch("mix-envelope");
    write_wav(
        &dir.join("one.wav"),
        48_000,
        1,
        SampleFormat::Float32,
        &vec![1.0f32; 2 * 48_000],
    );
    write_wav(
        &dir.join("noise.wav"),
        48_000,
        2,
        SampleFormat::Pcm24,
        &noise(9, 2 * 48_000, 24),
    );
    let mut project = Project::new(48_000);
    let (item, track) = import(&mut project, &dir.join("one.wav"), Time::ZERO, None);
    let plain = mix(&project, &bank(&project), 48_000, 0, 96_000);
    let point = |pos: f64, gain_db: f32| Action::AddEnvelopePoint {
        track,
        pos: secs(pos),
        gain_db,
    };

    // точки только на 0 дБ ничего не меняют, звук идёт бит в бит
    let mut flat = project.clone();
    run(&mut flat, point(0.5, 0.0));
    run(&mut flat, point(1.5, 0.0));
    assert_eq!(mix(&flat, &bank(&flat), 48_000, 0, 96_000), plain);

    // от 0 дБ на 0,5 с к −20 дБ на 1 с: до первой точки полная громкость, после последней −20 дБ
    run(&mut project, point(0.5, 0.0));
    run(&mut project, point(1.0, -20.0));
    let out = mix(&project, &bank(&project), 48_000, 0, 96_000);
    let ones = left(&out);
    assert_eq!(right(&out), ones, "в обоих ушах одинаково");
    let shaped = project.track(track).unwrap().clone();
    for k in [
        0usize, 1000, 24_000, 30_000, 36_000, 47_999, 48_000, 70_000, 95_999,
    ] {
        let want = db_to_gain(shaped.envelope_db(frames_time(k as i64, 48_000)));
        assert!(
            (ones[k] - want).abs() < 1e-6,
            "кадр {k}: {} вместо {want}",
            ones[k]
        );
    }
    assert_eq!((ones[0], ones[24_000]), (1.0, 1.0));
    assert!(
        (ones[36_000] - db_to_gain(-10.0)).abs() < 1e-6,
        "посередине −10 дБ"
    );
    assert!((ones[60_000] - 0.1).abs() < 1e-6, "после последней точки −20 дБ");
    assert!(
        ones[24_000..48_000].windows(2).all(|w| w[1] < w[0]),
        "громкость идёт вниз без скачков"
    );
    // и не зависит от того, какими кусками считают
    assert_eq!(
        mix_in_blocks(&project, &bank(&project), 48_000, 0, 96_000, &[1, 77, 512, 4096]),
        out
    );
    // элемент, который начинается внутри блока, слышит огибающую на своём месте ленты
    let mut moved = project.clone();
    run(
        &mut moved,
        Action::Move {
            items: vec![item],
            delta: secs(0.25),
            track_delta: 0,
        },
    );
    let later = left(&mix(&moved, &bank(&moved), 48_000, 0, 96_000));
    assert_eq!(later[11_999], 0.0, "до элемента тишина");
    for k in [12_000usize, 30_000, 40_000, 60_000, 95_999] {
        let want = db_to_gain(shaped.envelope_db(frames_time(k as i64, 48_000)));
        assert!(
            (later[k] - want).abs() < 1e-6,
            "кадр {k}: {} вместо {want}",
            later[k]
        );
    }

    // огибающая ложится поверх громкости элемента, дорожки и фейдов
    let mut stacked = project.clone();
    run(&mut stacked, Action::SetItemGain { item, gain_db: -6.0 });
    run(&mut stacked, Action::SetTrackGain { track, gain_db: -6.0 });
    run(
        &mut stacked,
        Action::SetFadeOut {
            item,
            len: secs(0.5),
            shape: FadeShape::Linear,
        },
    );
    let both = left(&mix(&stacked, &bank(&stacked), 48_000, 0, 96_000));
    let quarter = db_to_gain(-6.0) * db_to_gain(-6.0);
    for (k, fade) in [(10_000usize, 1.0), (36_000, 1.0), (60_000, 1.0), (84_000, 0.5)] {
        let want = ones[k] * quarter * fade;
        assert!(
            (both[k] - want).abs() < 1e-6,
            "кадр {k}: {} вместо {want}",
            both[k]
        );
    }

    // с пересчётом частоты огибающая считается по месту кадра выхода на ленте
    let resampled_plain = left(&mix(&flat, &bank(&flat), 44_100, 0, 88_200));
    let resampled = left(&mix(&project, &bank(&project), 44_100, 0, 88_200));
    for k in [100usize, 22_050, 33_075, 44_100, 60_000] {
        let gain = db_to_gain(envelope_db(
            &shaped.volume_envelope,
            frames_time(k as i64, 44_100),
        ));
        assert!(
            (resampled[k] - resampled_plain[k] * gain).abs() < 1e-5,
            "кадр {k} на 44,1 кГц: {} вместо {}",
            resampled[k],
            resampled_plain[k] * gain
        );
    }

    // другую дорожку огибающая не трогает: вместе звучит сумма двух дорожек порознь
    let (_, other) = import(&mut project, &dir.join("noise.wav"), Time::ZERO, None);
    let together = mix(&project, &bank(&project), 48_000, 0, 96_000);
    let mut noise_alone = project.clone();
    run(&mut noise_alone, Action::RemoveTrack { track });
    let noise_out = mix(&noise_alone, &bank(&noise_alone), 48_000, 0, 96_000);
    let sum: Vec<f32> = out.iter().zip(&noise_out).map(|(a, b)| a + b).collect();
    assert_eq!(together, sum, "дорожка {other:?}");
}

#[test]
fn the_peak_of_an_item_is_the_loudest_sample_it_plays() {
    let dir = scratch("mix-item-peak");
    // слева ровно 0,25 и один выброс 0,9 в самом начале, справа 0,1 и провал −0,6 на 1,25 с
    let frames = 2 * 48_000;
    let mut stereo = Vec::with_capacity(frames * 2);
    for n in 0..frames {
        let left = if n == 100 { 0.9 } else { 0.25 };
        let right = if n == 60_000 { -0.6 } else { 0.1 };
        stereo.extend_from_slice(&[left, right]);
    }
    write_wav(&dir.join("st.wav"), 48_000, 2, SampleFormat::Float32, &stereo);
    let mono: Vec<f32> = (0..frames)
        .map(|n| if n == 70_000 { -0.75 } else { 0.2 })
        .collect();
    write_wav(&dir.join("mono.wav"), 48_000, 1, SampleFormat::Float32, &mono);

    let mut project = Project::new(48_000);
    let (item, _) = import(&mut project, &dir.join("st.wav"), Time::ZERO, None);
    let file = WavFile::open(&dir.join("st.wav")).unwrap();
    let peaks = |project: &Project| -> Vec<f32> {
        Channels::ALL
            .iter()
            .map(|&mode| {
                let mut shown = project.item(item).unwrap().clone();
                shown.channels = mode;
                item_peak(&file, &shown).unwrap()
            })
            .collect()
    };
    // по режимам: стерео, каналы местами, сумма вполовину, левый, правый
    assert_eq!(Channels::ALL[2], Channels::Mono);
    assert_eq!(peaks(&project), [0.9, 0.9, 0.5, 0.9, 0.6]);
    // выброс в начале подрезан: пик того, что осталось
    run(
        &mut project,
        Action::TrimStart {
            item,
            to: frames_time(101, 48_000),
        },
    );
    // сумма вполовину: так её считает сведение, вплоть до округления
    let sum = ((0.25f32 + 0.1) * 0.5).max(((0.25f32 - 0.6) * 0.5).abs());
    assert_eq!(peaks(&project), [0.6, 0.6, sum, 0.25, 0.6]);
    // и провал справа тоже: элемент кончается перед ним
    run(
        &mut project,
        Action::TrimEnd {
            item,
            to: frames_time(60_000, 48_000),
        },
    );
    assert_eq!(peaks(&project), [0.25, 0.25, (0.25f32 + 0.1) * 0.5, 0.25, 0.1]);
    // а кадр провала — последний, что ещё звучит
    run(
        &mut project,
        Action::TrimEnd {
            item,
            to: frames_time(60_001, 48_000),
        },
    );
    assert_eq!(peaks(&project)[4], 0.6);

    // у одноканальной записи режим ничего не меняет
    let mut project = Project::new(48_000);
    let (item, _) = import(&mut project, &dir.join("mono.wav"), Time::ZERO, None);
    let file = WavFile::open(&dir.join("mono.wav")).unwrap();
    for mode in Channels::ALL {
        let mut shown = project.item(item).unwrap().clone();
        shown.channels = mode;
        assert_eq!(item_peak(&file, &shown).unwrap(), 0.75, "{mode:?}");
    }
    // элемент, сдвинутый по ленте, читает тот же кусок записи
    run(
        &mut project,
        Action::Move {
            items: vec![item],
            delta: secs(3.0),
            track_delta: 0,
        },
    );
    assert_eq!(item_peak(&file, project.item(item).unwrap()).unwrap(), 0.75);
}
