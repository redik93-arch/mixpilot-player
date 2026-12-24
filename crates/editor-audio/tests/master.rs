//! Эффекты мастера в звуке: сумма дорожек идёт через них и только потом через громкость мастера —
//! в проигрывании, в готовом файле и на индикаторах. Правка дорожек на ходу через них не щёлкает.

mod common;

use common::{bank, import, left, mix, mix_in_blocks, noise, peak, run, scratch, secs, sine, write_wav};
use mixpilot_editor_audio::{
    db_to_gain, learn_noise, limiter_ahead, render_to_file, Chain, Mixer, RenderSpec, SampleFormat,
    SourceBank, WavFile, METER_EFFECTS,
};
use mixpilot_editor_core::{
    Action, Band, BandKind, ChainOf, Compressor, Denoise, EffectId, EffectKind, EffectType, Equalizer, Gate,
    Limiter, Project, Reverb, ReverbKind, Time, TrackId,
};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32};
use std::sync::Arc;

const RATE: u32 = 48_000;
/// Длина плавного перехода после правки: 5 мс.
const FADE: usize = 240;

fn add(project: &mut Project, chain: impl Into<ChainOf>, effect: EffectKind) -> EffectId {
    run(
        project,
        Action::AddEffect {
            chain: chain.into(),
            effect,
            index: None,
        },
    )
    .effect
    .unwrap()
}

fn gain(project: &mut Project, track: TrackId, gain_db: f32) {
    run(project, Action::SetTrackGain { track, gain_db });
}

/// Моно-запись `samples` на новой дорожке с начала ленты.
fn track_of(project: &mut Project, dir: &Path, name: &str, samples: &[f32]) -> TrackId {
    let path = dir.join(name);
    write_wav(&path, RATE, 1, SampleFormat::Float32, samples);
    import(project, &path, Time::ZERO, None).1
}

/// Две дорожки шума по секунде: каждая сама по себе тише порога, вместе громче.
fn two_tracks(name: &str) -> (Project, SourceBank, TrackId, TrackId) {
    let dir = scratch(name);
    let mut project = Project::new(RATE);
    let first = track_of(&mut project, &dir, "a.wav", &noise(1, RATE as usize, 24));
    let second = track_of(&mut project, &dir, "b.wav", &noise(2, RATE as usize, 24));
    gain(&mut project, first, -6.0);
    run(
        &mut project,
        Action::SetTrackPan {
            track: second,
            pan: 0.4,
        },
    );
    let bank = bank(&project);
    (project, bank, first, second)
}

fn squeeze() -> EffectKind {
    EffectKind::Compressor(Compressor {
        threshold_db: -20.0,
        ratio: 8.0,
        attack_ms: 1.0,
        release_ms: 60.0,
        knee_db: 0.0,
        makeup_db: 3.0,
    })
}

fn ceiling(ceiling_db: f32) -> EffectKind {
    EffectKind::Limiter(Limiter {
        gain_db: 0.0,
        ceiling_db,
        ..Limiter::default()
    })
}

fn denoise() -> EffectKind {
    EffectKind::Denoise(Denoise::default())
}

fn max_difference(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).fold(0.0f32, |m, (x, y)| m.max((x - y).abs()))
}

/// Наибольший скачок между соседними сэмплами левого канала.
fn steepest(stereo: &[f32]) -> f32 {
    let left = left(stereo);
    left.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()))
}

#[test]
fn the_master_effects_take_the_sum_of_the_tracks_and_stand_before_its_fader() {
    let (mut project, bank, _, _) = two_tracks("master-order");
    let frames = RATE as usize;
    // сумма дорожек без эффектов мастера, на задержку лимитера длиннее
    let ahead = limiter_ahead(RATE);
    let dry = mix(&project, &bank, RATE, 0, frames + ahead);
    let compressor = add(&mut project, ChainOf::Master, squeeze());
    let limiter = add(&mut project, ChainOf::Master, ceiling(-3.0));
    run(&mut project, Action::SetMasterGain { gain_db: -4.5 });
    let heard = mix(&project, &bank, RATE, 0, frames);

    // та же сумма через ту же цепочку отдельно от сведения, потом громкость мастера
    let mut chain = Chain::new(&project.master.fx, RATE);
    assert_eq!(chain.latency(), ahead);
    // разгон на тишине перед началом ленты
    chain.process(&mut vec![0.0; RATE as usize * 2]);
    let mut wet = dry.clone();
    chain.process(&mut wet);
    let want: Vec<f32> = wet[ahead * 2..].iter().map(|s| s * db_to_gain(-4.5)).collect();
    assert!(max_difference(&heard, &want) < 1e-6);
    // эффекты слышно, и порядок важен: фейдер стоит после них и порог не сдвигает
    let faded: Vec<f32> = dry[..frames * 2].iter().map(|s| s * db_to_gain(-4.5)).collect();
    assert!(max_difference(&heard, &faded) > 0.05);
    assert!(peak(&heard) <= db_to_gain(-3.0 - 4.5) + 1e-6);

    // в обходе эффекты мастера звук не трогают
    for effect in [compressor, limiter] {
        run(
            &mut project,
            Action::SetEffectEnabled {
                chain: ChainOf::Master,
                effect,
                enabled: false,
            },
        );
    }
    let bypassed = mix(&project, &bank, RATE, 0, frames);
    project.master.fx.clear();
    assert!(bypassed == mix(&project, &bank, RATE, 0, frames));
    assert!(max_difference(&bypassed, &faded) < 1e-6);
}

#[test]
fn a_flat_equalizer_on_the_master_leaves_every_sample() {
    let (mut project, bank, _, _) = two_tracks("master-flat");
    let dry = mix(&project, &bank, RATE, 0, 20_000);
    add(
        &mut project,
        ChainOf::Master,
        EffectKind::Equalizer(Equalizer::default()),
    );
    assert!(mix(&project, &bank, RATE, 0, 20_000) == dry);
}

#[test]
fn only_the_tracks_that_are_heard_reach_the_master_effects() {
    let (mut project, bank, first, second) = two_tracks("master-heard");
    add(&mut project, ChainOf::Master, squeeze());
    let mut alone = project.clone();
    run(&mut alone, Action::RemoveTrack { track: second });
    let want = mix(&alone, &bank, RATE, 0, 20_000);
    let mut muted = project.clone();
    run(
        &mut muted,
        Action::SetTrackMute {
            track: second,
            mute: true,
        },
    );
    assert!(mix(&muted, &bank, RATE, 0, 20_000) == want);
    run(
        &mut project,
        Action::SetTrackSolo {
            track: first,
            solo: true,
        },
    );
    assert!(mix(&project, &bank, RATE, 0, 20_000) == want);
}

/// Эффекты и на дорожках, и на мастере, с задержкой и без неё.
fn full_chain(name: &str) -> (Project, SourceBank) {
    let (mut project, bank, first, second) = two_tracks(name);
    add(&mut project, first, squeeze());
    add(&mut project, first, denoise());
    add(&mut project, second, EffectKind::Gate(Gate::default()));
    let mut low_cut = Band::new(BandKind::HighPass, 90.0);
    low_cut.width = 1.0;
    add(
        &mut project,
        ChainOf::Master,
        EffectKind::Equalizer(Equalizer { bands: vec![low_cut] }),
    );
    add(&mut project, ChainOf::Master, denoise());
    add(&mut project, ChainOf::Master, squeeze());
    add(&mut project, ChainOf::Master, ceiling(-6.0));
    run(&mut project, Action::SetMasterGain { gain_db: 2.0 });
    (project, bank)
}

#[test]
fn the_master_sounds_the_same_in_blocks_of_any_length() {
    let (project, bank) = full_chain("master-blocks");
    let whole = mix(&project, &bank, RATE, 3000, 24_000);
    for sizes in [&[1024][..], &[1, 7, 480, 3000, 64][..], &[8192][..]] {
        assert!(
            mix_in_blocks(&project, &bank, RATE, 3000, 24_000, sizes) == whole,
            "блоками {sizes:?}"
        );
    }
}

#[test]
fn the_master_effects_keep_the_sound_on_its_place_on_the_tape() {
    let dir = scratch("master-place");
    let mut click = vec![0.0f32; RATE as usize];
    click[20_000] = 0.5;
    let mut project = Project::new(RATE);
    let track = track_of(&mut project, &dir, "click.wav", &click);
    let bank = bank(&project);
    // задержка и на дорожке, и на мастере: окно шумоподавления и взгляд лимитера вперёд
    add(&mut project, track, denoise());
    add(&mut project, ChainOf::Master, denoise());
    add(&mut project, ChainOf::Master, ceiling(-1.0));
    let heard = left(&mix(&project, &bank, RATE, 0, RATE as usize));
    let loudest = (0..heard.len())
        .max_by(|&a, &b| heard[a].abs().total_cmp(&heard[b].abs()))
        .unwrap();
    assert_eq!(loudest, 20_000);
    assert!((heard[loudest] - 0.5).abs() < 1e-4, "{}", heard[loudest]);
}

#[test]
fn playing_from_any_place_sounds_like_playing_through_the_master() {
    let (mut project, bank) = full_chain("master-start");
    let hall = Reverb {
        decay_sec: 0.4,
        mix: 0.3,
        ..ReverbKind::Room.usual()
    };
    add(&mut project, ChainOf::Master, EffectKind::Reverb(hall));
    let through = mix(&project, &bank, RATE, 0, RATE as usize);
    for start in [9000usize, 31_007] {
        let here = mix(&project, &bank, RATE, start as i64, 12_000);
        let diff = max_difference(&here, &through[start * 2..(start + 12_000) * 2]);
        assert!(diff < 2e-3, "с кадра {start}: расхождение {diff}");
        // перемотка в том же сведении — то же, что пуск с нового места
        let mut mixer = Mixer::new(RATE);
        let mut out = vec![0.0; 2048 * 2];
        mixer.render(&project, &bank, 500, &mut out);
        let mut jumped = vec![0.0; 12_000 * 2];
        mixer.render(&project, &bank, start as i64, &mut jumped);
        assert!(jumped == here, "перемотка на кадр {start}");
    }
}

#[test]
fn the_ready_file_carries_the_master_effects_and_their_tail() {
    let dir = scratch("master-file");
    let mut project = Project::new(RATE);
    track_of(&mut project, &dir, "a.wav", &sine(RATE, 440.0, 24_000, 0.9));
    track_of(&mut project, &dir, "b.wav", &sine(RATE, 440.0, 24_000, 0.9));
    let room = Reverb {
        decay_sec: 0.3,
        mix: 0.4,
        ..ReverbKind::Room.usual()
    };
    let tail = EffectKind::Reverb(room).tail();
    add(&mut project, ChainOf::Master, EffectKind::Reverb(room));
    add(&mut project, ChainOf::Master, ceiling(-1.0));
    let bank = bank(&project);
    assert_eq!(project.end(), secs(0.5));
    assert_eq!(project.sound_end(), secs(0.5) + tail);

    let path = dir.join("ready.wav");
    let spec = RenderSpec::whole_project(&project, path.clone());
    let report = render_to_file(
        &project,
        &bank,
        &spec,
        &AtomicU32::new(0),
        &AtomicBool::new(false),
    )
    .unwrap()
    .unwrap();
    let frames = project.sound_end().to_frames_ceil(RATE) as usize;
    assert_eq!(report.frames, frames as u64);
    // сумма двух дорожек — почти вдвое выше полной шкалы; лимитер на мастере её удержал
    assert_eq!(report.over, 0);
    assert!(report.peak <= db_to_gain(-1.0) + 1e-6 && report.peak > db_to_gain(-1.5));
    let mut written = vec![0.0; frames * 2];
    WavFile::open(&path)
        .unwrap()
        .read(0, &mut written, &mut Vec::new())
        .unwrap();
    // в файле 24 бита: сэмплы те же с точностью до их шага
    assert!(max_difference(&written, &mix(&project, &bank, RATE, 0, frames)) < 2e-7);
    // хвост за последним элементом в файл попал
    assert!(peak(&written[(24_000 + 2400) * 2..]) > 1e-3);
}

#[test]
fn a_silent_master_keeps_its_effects_ready_only_for_the_meters() {
    let (mut project, bank) = full_chain("master-muted");
    let loud = mix(&project, &bank, RATE, 0, 30_000);
    run(&mut project, Action::SetMasterMute { mute: true });
    assert!(mix(&project, &bank, RATE, 0, 30_000).iter().all(|&s| s == 0.0));

    // с индикаторами: в выход не идёт ничего, но дорожки и сжатие на мастере видно
    let mut mixer = Mixer::new(RATE);
    mixer.set_metering(true);
    let mut out = vec![0.0; 10_000 * 2];
    mixer.render(&project, &bank, 0, &mut out);
    assert!(out.iter().all(|&s| s == 0.0));
    let levels = mixer.take_levels();
    assert_eq!(levels.master, [0.0; 2]);
    assert_eq!(levels.tracks().len(), 2);
    let compressor = project.master.fx[2].id;
    assert!(levels.effect(compressor).unwrap().reduction_db > 1.0);
    // включённый снова мастер продолжает с того же места: цепочка всё это время слышала звук
    run(&mut project, Action::SetMasterMute { mute: false });
    let mut next = vec![0.0; 20_000 * 2];
    mixer.render(&project, &bank, 10_000, &mut next);
    assert!(next == loud[10_000 * 2..]);
}

#[test]
fn the_meters_of_the_master_effects_have_their_own_room() {
    let dir = scratch("master-meters");
    let mut project = Project::new(RATE);
    let track = track_of(&mut project, &dir, "a.wav", &sine(RATE, 440.0, 9600, 0.9));
    let gate = |threshold_db| {
        EffectKind::Gate(Gate {
            threshold_db,
            ..Gate::default()
        })
    };
    for _ in 0..METER_EFFECTS + 5 {
        add(&mut project, track, gate(-70.0));
    }
    let limiter = add(&mut project, ChainOf::Master, ceiling(-12.0));
    let bank = bank(&project);
    let mut mixer = Mixer::new(RATE);
    mixer.set_metering(true);
    let mut out = vec![0.0; 9600 * 2];
    mixer.render(&project, &bank, 0, &mut out);
    let levels = mixer.take_levels();
    // эффектов на дорожке больше, чем мест, а сжатие на мастере всё равно видно
    assert_eq!(levels.effects().len(), METER_EFFECTS + 1);
    let reduction = levels.effect(limiter).unwrap().reduction_db;
    assert!((reduction - 11.1).abs() < 0.3, "{reduction}");
    let mut merged = mixer.take_levels();
    merged.merge(&levels);
    assert_eq!(merged.effect(limiter), levels.effect(limiter));
}

#[test]
fn the_meters_show_what_is_heard_and_not_the_warm_up() {
    let dir = scratch("master-meters-warm");
    let mut project = Project::new(RATE);
    // громкое начало, потом тихо: разгон с тихого места проходит по громкому
    let mut sound = sine(RATE, 440.0, 48_000, 0.9);
    for s in &mut sound[24_000..] {
        *s *= 0.01;
    }
    let track = track_of(&mut project, &dir, "a.wav", &sound);
    let on_track = add(&mut project, track, squeeze());
    let on_master = add(&mut project, ChainOf::Master, squeeze());
    let bank = bank(&project);
    let mut mixer = Mixer::new(RATE);
    mixer.set_metering(true);
    let mut out = vec![0.0; 2400 * 2];
    mixer.render(&project, &bank, 44_000, &mut out);
    let levels = mixer.take_levels();
    for effect in [on_track, on_master] {
        let meter = levels.effect(effect).unwrap();
        assert!(meter.level_db < -30.0 && meter.reduction_db < 0.1, "{meter:?}");
    }
    assert!(levels.track(track).unwrap()[0] < 0.05);
}

#[test]
fn the_noise_print_of_the_master_is_taken_from_the_sum_of_the_tracks() {
    let (mut project, bank, _, second) = two_tracks("master-learn");
    let mut cut = Band::new(BandKind::LowPass, 2000.0);
    cut.width = 1.0;
    let eq = EffectKind::Equalizer(Equalizer { bands: vec![cut] });
    add(&mut project, ChainOf::Master, eq);
    let ranges = [(secs(0.2), secs(0.7))];
    // то, что приходит на вход шумоподавления: сумма дорожек через эквалайзер мастера
    let dry = mix(&project, &bank, RATE, 9600, 24_000);
    let want = mixpilot_editor_audio::noise_profile(&dry, RATE).unwrap();
    let on_master = add(&mut project, ChainOf::Master, denoise());
    add(&mut project, ChainOf::Master, ceiling(-20.0));
    run(&mut project, Action::SetMasterGain { gain_db: -12.0 });
    let learned = learn_noise(&project, &bank, ChainOf::Master, on_master, &ranges).unwrap();
    assert_eq!(learned.bins, want);
    assert_eq!(
        (learned.rate, learned.from, learned.len),
        (RATE, secs(0.2), secs(0.5))
    );

    // заглушённой дорожки в сумме нет: фон меньше
    run(
        &mut project,
        Action::SetTrackMute {
            track: second,
            mute: true,
        },
    );
    let quieter = learn_noise(&project, &bank, ChainOf::Master, on_master, &ranges).unwrap();
    assert!(quieter.bins[40] < learned.bins[40] - 1.0);

    // отпечаток снимает только шумоподавление этой цепочки
    let track = project.tracks[0].id;
    assert!(learn_noise(&project, &bank, track, on_master, &ranges).is_err());
    let eq = project.master.fx[0].id;
    assert!(learn_noise(&project, &bank, ChainOf::Master, eq, &ranges).is_err());
}

/// Свести блоками по 1024 кадра, а перед блоком `at` поправить проект: так же, как это делает
/// воспроизведение, с плавным переходом от прежнего звука к новому.
fn edited_on_the_fly(before: &Project, after: &Project, bank: &SourceBank, at: usize) -> Vec<f32> {
    let mut mixer = Mixer::new(RATE);
    let mut heard = vec![0.0; 1024 * 24 * 2];
    for (k, block) in heard.chunks_exact_mut(1024 * 2).enumerate() {
        let start = 4000 + k as i64 * 1024;
        if k < at {
            mixer.render(before, bank, start, block);
            continue;
        }
        if k == at {
            let mut old = vec![0.0; 1024 * 2];
            mixer.clone().render(before, bank, start, &mut old);
            mixer.after_edit(Arc::new(before.clone()), bank.clone(), FADE);
            mixer.render(after, bank, start, block);
            for (n, (new, old)) in block
                .chunks_exact_mut(2)
                .zip(old.chunks_exact(2))
                .take(FADE)
                .enumerate()
            {
                let g = (n + 1) as f32 / FADE as f32;
                new[0] = old[0] + (new[0] - old[0]) * g;
                new[1] = old[1] + (new[1] - old[1]) * g;
            }
            continue;
        }
        mixer.render(after, bank, start, block);
    }
    heard
}

#[test]
fn an_edit_of_a_track_does_not_click_in_the_master_effects() {
    let dir = scratch("master-edit");
    let mut project = Project::new(RATE);
    // низкий тон: сам он между соседними сэмплами меняется еле-еле
    let track = track_of(&mut project, &dir, "a.wav", &sine(RATE, 60.0, 48_000, 0.4));
    let other = track_of(&mut project, &dir, "b.wav", &sine(RATE, 45.0, 48_000, 0.4));
    let bank = bank(&project);
    let mut low_cut = Band::new(BandKind::HighPass, 40.0);
    low_cut.width = 1.0;
    let chains = [
        vec![EffectKind::Equalizer(Equalizer { bands: vec![low_cut] })],
        vec![ceiling(-0.5)],
        vec![denoise(), ceiling(-0.5)],
    ];
    for fx in chains {
        let mut before = project.clone();
        for effect in &fx {
            add(&mut before, ChainOf::Master, effect.clone());
        }
        let edits = [
            Action::SetTrackMute { track, mute: true },
            Action::SetTrackSolo {
                track: other,
                solo: true,
            },
            Action::SetTrackGain {
                track,
                gain_db: -20.0,
            },
            Action::RemoveTrack { track },
        ];
        for edit in edits {
            let mut after = before.clone();
            run(&mut after, edit.clone());
            // блок правки приходится на разные места волны
            for at in [6, 7, 9] {
                let heard = edited_on_the_fly(&before, &after, &bank, at);
                let step = steepest(&heard);
                assert!(step < 0.012, "{fx:?}, {edit:?}, блок {at}: скачок {step}");
            }
        }
    }
}

#[test]
fn an_edit_the_master_does_not_hear_changes_no_sample() {
    let (project, bank) = full_chain("master-edit-quiet");
    let mut after = project.clone();
    run(
        &mut after,
        Action::AddMarker {
            pos: secs(0.5),
            name: "здесь".into(),
        },
    );
    let heard = edited_on_the_fly(&project, &after, &bank, 5);
    assert!(heard == mix_in_blocks(&project, &bank, RATE, 4000, 1024 * 24, &[1024]));
}

#[test]
fn a_new_effect_on_the_master_starts_from_the_sound_it_would_have_heard() {
    let (mut project, bank, _, _) = two_tracks("master-new-effect");
    let before = project.clone();
    for kind in EffectType::ALL {
        project = before.clone();
        add(&mut project, ChainOf::Master, kind.fresh());
        let heard = edited_on_the_fly(&before, &project, &bank, 8);
        // после перехода — то же, что при пуске с этого места
        let from = (4000 + 8 * 1024) as i64;
        let fresh = mix_in_blocks(&project, &bank, RATE, from, 1024 * 16, &[1024]);
        let after = (8 * 1024 + FADE) * 2;
        assert!(heard[after..] == fresh[FADE * 2..], "{}", kind.title());
    }
}
