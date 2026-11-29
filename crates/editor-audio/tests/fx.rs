//! Эффекты дорожки в звуке: эквалайзер, шумоподавление по отпечатку, гейт; цепочка в сведении,
//! при пуске с любого места и в готовом файле.

mod common;

use common::{bank, import, left, mix, mix_in_blocks, run, scratch, secs, write_wav};
use mixpilot_editor_audio::{
    equalizer_response, learn_noise, noise_window, render_to_file, Mixer, RenderSpec, SampleFormat,
    SourceBank, WavFile,
};
use mixpilot_editor_core::{
    Action, Band, BandKind, Denoise, EffectId, EffectKind, Equalizer, Gate, NoiseProfile, Project, Time,
    TrackId,
};
use std::f64::consts::PI;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32};

const RATE: u32 = 48_000;

fn frames(seconds: f64) -> usize {
    (seconds * f64::from(RATE)).round() as usize
}

/// Кадры отрезка от `from` до `to` секунд.
fn span(from: f64, to: f64) -> std::ops::Range<usize> {
    frames(from)..frames(to)
}

/// Белый шум с уровнем `rms_db` дБFS. Зерно постоянное: шум каждый раз один и тот же.
fn hiss(seed: u32, count: usize, rms_db: f64) -> Vec<f32> {
    let amp = 10f64.powf(rms_db / 20.0);
    let mut state = seed.max(1);
    let mut uniform = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        (f64::from(state) + 1.0) / (f64::from(u32::MAX) + 2.0)
    };
    (0..count)
        .map(|_| {
            let (u1, u2) = (uniform(), uniform());
            (amp * (-2.0 * u1.ln()).sqrt() * (2.0 * PI * u2).cos()) as f32
        })
        .collect()
}

/// Синус `freq` с пиком `peak_db` дБFS.
fn tone(freq: f64, count: usize, peak_db: f64) -> Vec<f32> {
    let amp = 10f64.powf(peak_db / 20.0);
    (0..count)
        .map(|n| (amp * (2.0 * PI * freq * n as f64 / f64::from(RATE)).sin()) as f32)
        .collect()
}

/// «Голос»: шум, сглаженный до голосовой окраски, громкость ходит слогами. Звучит с `from` до
/// `to` секунд, вокруг тишина.
fn voice(seed: u32, count: usize, from: f64, to: f64, db: f64) -> Vec<f32> {
    let mut out = hiss(seed, count, db);
    let mut y = 0.0f32;
    for (n, v) in out.iter_mut().enumerate() {
        y += 0.15 * (*v - y);
        let t = n as f64 / f64::from(RATE);
        let syllable = if (from..to).contains(&t) {
            0.6 + 0.4 * (2.0 * PI * 3.1 * (t - from)).sin()
        } else {
            0.0
        };
        *v = y * 3.0 * syllable as f32;
    }
    out
}

/// Сумма звуков одинаковой длины.
fn sum(parts: &[&[f32]]) -> Vec<f32> {
    (0..parts[0].len())
        .map(|n| parts.iter().map(|p| p[n]).sum())
        .collect()
}

fn rms_db(samples: &[f32]) -> f64 {
    let power = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum::<f64>() / samples.len() as f64;
    10.0 * power.log10()
}

fn max_difference(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).fold(0.0f32, |m, (x, y)| m.max((x - y).abs()))
}

/// Проект из одной моно-записи `samples` с начала ленты.
fn project_of(dir: &Path, name: &str, samples: &[f32]) -> (Project, TrackId) {
    let path = dir.join(name);
    write_wav(&path, RATE, 1, SampleFormat::Float32, samples);
    let mut project = Project::new(RATE);
    let (_, track) = import(&mut project, &path, Time::ZERO, None);
    (project, track)
}

fn add_effect(project: &mut Project, track: TrackId, effect: EffectKind) -> EffectId {
    run(
        project,
        Action::AddEffect {
            track,
            effect,
            index: None,
        },
    )
    .effect
    .unwrap()
}

fn equalizer(bands: &[Band]) -> EffectKind {
    EffectKind::Equalizer(Equalizer {
        bands: bands.to_vec(),
    })
}

fn band(kind: BandKind, freq: f32, gain_db: f32) -> Band {
    Band {
        gain_db,
        ..Band::new(kind, freq)
    }
}

/// Снять отпечаток шума с отрезков и поставить его шумоподавлению.
fn learn(project: &mut Project, bank: &SourceBank, track: TrackId, effect: EffectId, ranges: &[(f64, f64)]) {
    let ranges: Vec<(Time, Time)> = ranges.iter().map(|&(a, b)| (secs(a), secs(b))).collect();
    let profile = learn_noise(project, bank, track, effect, &ranges).unwrap();
    run(
        project,
        Action::SetNoiseProfile {
            track,
            effect,
            profile: Some(profile),
        },
    );
}

#[test]
fn the_equalizer_changes_each_tone_as_its_graph_shows() {
    let dir = scratch("fx-eq");
    let eq = Equalizer {
        bands: vec![
            Band::new(BandKind::HighPass, 100.0),
            band(BandKind::Peak, 1000.0, -6.0),
            Band::new(BandKind::Notch, 2870.0),
            band(BandKind::HighShelf, 8000.0, 4.0),
        ],
    };
    let freqs = [40.0, 100.0, 400.0, 1000.0, 2870.0, 5000.0, 12_000.0];
    let graph = equalizer_response(&eq, RATE, &freqs);
    // ФВЧ Баттерворта второго порядка: −3 дБ на своей частоте, 12 дБ на октаву ниже
    assert!(
        (graph[0] - -10.0 * (1.0f64 + 2.5f64.powi(4)).log10()).abs() < 0.1,
        "{graph:?}"
    );
    assert!((graph[1] + 3.0).abs() < 0.1, "{graph:?}");
    // полоса шириной в октаву задевает и соседние октавы
    assert!((-1.0..0.0).contains(&graph[2]), "{graph:?}");
    assert!((graph[3] + 6.0).abs() < 0.1, "{graph:?}");
    assert!(graph[4] < -60.0, "{graph:?}");
    assert!((graph[6] - 4.0).abs() < 1.0, "{graph:?}");

    for (i, &freq) in freqs.iter().enumerate() {
        let input = tone(freq, frames(1.0), -12.0);
        let (mut project, track) = project_of(&dir, &format!("{i}.wav"), &input);
        add_effect(&mut project, track, EffectKind::Equalizer(eq.clone()));
        let out = left(&mix(&project, &bank(&project), RATE, 0, frames(1.0)));
        // последние полсекунды: фильтры успокоились
        let steady = span(0.5, 1.0);
        let change = rms_db(&out[steady.clone()]) - rms_db(&input[steady]);
        if graph[i] < -60.0 {
            assert!(change < -50.0, "{freq} Гц: {change:.2} дБ");
        } else {
            assert!(
                (change - graph[i]).abs() < 0.05,
                "{freq} Гц: {change:.2} дБ, а на графике {:.2}",
                graph[i]
            );
        }
    }
}

#[test]
fn a_bypassed_effect_and_a_flat_equalizer_leave_every_sample() {
    let dir = scratch("fx-bypass");
    let input = sum(&[
        &voice(3, frames(2.0), 0.3, 1.7, -20.0),
        &hiss(4, frames(2.0), -50.0),
    ]);
    let (mut project, track) = project_of(&dir, "a.wav", &input);
    let bank = bank(&project);
    let dry = mix(&project, &bank, RATE, 0, frames(2.0));
    assert_eq!(left(&dry), input);

    let eq = add_effect(
        &mut project,
        track,
        equalizer(&[band(BandKind::Peak, 1000.0, -12.0)]),
    );
    let gate = add_effect(&mut project, track, EffectKind::Gate(Gate::default()));
    assert_ne!(mix(&project, &bank, RATE, 0, frames(2.0)), dry);
    for effect in [eq, gate] {
        run(
            &mut project,
            Action::SetEffectEnabled {
                track,
                effect,
                enabled: false,
            },
        );
    }
    assert_eq!(mix(&project, &bank, RATE, 0, frames(2.0)), dry);

    // включённый эквалайзер, в котором все полосы выключены или ровные, звук тоже не трогает
    run(
        &mut project,
        Action::SetEffectEnabled {
            track,
            effect: eq,
            enabled: true,
        },
    );
    let mut off = band(BandKind::Peak, 1000.0, -12.0);
    off.enabled = false;
    run(
        &mut project,
        Action::SetEqualizer {
            track,
            effect: eq,
            bands: vec![off],
        },
    );
    assert_eq!(mix(&project, &bank, RATE, 0, frames(2.0)), dry);
}

#[test]
fn the_effects_sound_the_same_in_blocks_of_any_length() {
    let dir = scratch("fx-blocks");
    let count = frames(3.0);
    let input = sum(&[&voice(5, count, 1.0, 2.5, -18.0), &hiss(6, count, -50.0)]);
    let (mut project, track) = project_of(&dir, "a.wav", &input);
    let bank = bank(&project);
    add_effect(
        &mut project,
        track,
        equalizer(&[
            Band::new(BandKind::HighPass, 80.0),
            band(BandKind::Peak, 2500.0, 3.0),
        ]),
    );
    let denoise = add_effect(&mut project, track, EffectKind::Denoise(Denoise::default()));
    learn(&mut project, &bank, track, denoise, &[(0.0, 0.9)]);
    add_effect(&mut project, track, EffectKind::Gate(Gate::default()));

    let whole = mix(&project, &bank, RATE, 0, count);
    for sizes in [&[1usize, 7, 333, 4096, 1000][..], &[8192], &[517]] {
        assert_eq!(
            mix_in_blocks(&project, &bank, RATE, 0, count, sizes),
            whole,
            "блоки {sizes:?}"
        );
    }
    // и с середины: разгон цепочки один и тот же, как бы ни резался звук после него
    let from = frames(1.3) as i64;
    let tail = mix(&project, &bank, RATE, from, count - from as usize);
    assert_eq!(
        mix_in_blocks(&project, &bank, RATE, from, count - from as usize, &[300, 2000]),
        tail
    );
}

#[test]
fn the_denoiser_keeps_the_sound_on_its_place_on_the_tape() {
    let dir = scratch("fx-latency");
    let count = frames(2.0);
    let input = voice(7, count, 0.2, 1.8, -20.0);
    let (mut project, track) = project_of(&dir, "a.wav", &input);
    let bank = bank(&project);
    let dry = mix(&project, &bank, RATE, 0, count);
    let denoise = add_effect(&mut project, track, EffectKind::Denoise(Denoise::default()));

    // без отпечатка шум не убирается: звук тот же и на том же месте
    let wet = mix(&project, &bank, RATE, 0, count);
    assert!(
        max_difference(&wet, &dry) < 1e-6,
        "{}",
        max_difference(&wet, &dry)
    );

    // отпечаток далеко под звуком: звук почти не меняется и тоже не сдвигается на окно
    let quiet = NoiseProfile {
        rate: RATE,
        bins: vec![-200.0; noise_window(RATE) / 2 + 1],
        from: Time::ZERO,
        len: secs(1.0),
    };
    run(
        &mut project,
        Action::SetNoiseProfile {
            track,
            effect: denoise,
            profile: Some(quiet),
        },
    );
    let wet = mix(&project, &bank, RATE, 0, count);
    assert!(
        max_difference(&wet, &dry) < 1e-4,
        "{}",
        max_difference(&wet, &dry)
    );
}

#[test]
fn the_noise_print_takes_the_hiss_out_of_the_pauses_and_leaves_the_voice() {
    let dir = scratch("fx-denoise");
    let count = frames(6.0);
    let talk = voice(8, count, 1.5, 4.0, -20.0);
    let input = sum(&[&talk, &hiss(9, count, -50.0)]);
    let (mut project, track) = project_of(&dir, "a.wav", &input);
    let bank = bank(&project);
    let denoise = add_effect(&mut project, track, EffectKind::Denoise(Denoise::default()));
    learn(&mut project, &bank, track, denoise, &[(0.2, 1.2)]);
    let out = left(&mix(&project, &bank, RATE, 0, count));

    // обычные настройки: глубина 18 дБ, линия шума на 6 дБ выше отпечатка
    let pause = span(4.6, 5.8);
    let quieter = rms_db(&input[pause.clone()]) - rms_db(&out[pause.clone()]);
    assert!((12.0..18.5).contains(&quieter), "фон тише на {quieter:.1} дБ");
    let words = span(2.0, 3.5);
    let change = rms_db(&out[words.clone()]) - rms_db(&input[words.clone()]);
    assert!(change.abs() < 0.5, "голос изменился на {change:.2} дБ");

    // порог выше — уходят и редкие всплески шума: фон почти на всю глубину
    run(
        &mut project,
        Action::SetDenoise {
            track,
            effect: denoise,
            reduction_db: 30.0,
            threshold_db: 9.0,
        },
    );
    let out = left(&mix(&project, &bank, RATE, 0, count));
    let deeper = rms_db(&input[pause.clone()]) - rms_db(&out[pause.clone()]);
    assert!(deeper > quieter + 8.0, "фон тише на {deeper:.1} дБ");
    let change = rms_db(&out[words.clone()]) - rms_db(&input[words]);
    assert!(change.abs() < 0.5, "голос изменился на {change:.2} дБ");

    // отпечаток снят на 48 кГц, а звуковая карта играет на 44,1: линия шума пересчитывается
    let slow = 44_100.0 / f64::from(RATE);
    let at = |range: std::ops::Range<usize>| {
        (range.start as f64 * slow) as usize..(range.end as f64 * slow) as usize
    };
    let out = left(&mix(&project, &bank, 44_100, 0, at(0..count).end));
    let resampled = left(&mix(
        &Project {
            tracks: Vec::new(),
            ..project.clone()
        },
        &bank,
        44_100,
        0,
        1,
    ));
    assert!(resampled.iter().all(|s| *s == 0.0));
    let deeper_there = rms_db(&input[pause.clone()]) - rms_db(&out[at(pause)]);
    assert!(
        (deeper_there - deeper).abs() < 1.5,
        "на 44,1 кГц фон тише на {deeper_there:.1} дБ"
    );
}

#[test]
fn the_gate_closes_the_pauses_and_opens_for_the_sound() {
    let dir = scratch("fx-gate");
    let count = frames(5.0);
    let mut burst = tone(1000.0, count, -20.0);
    for (n, s) in burst.iter_mut().enumerate() {
        if !span(1.0, 2.0).contains(&n) {
            *s = 0.0;
        }
    }
    let input = sum(&[&burst, &hiss(10, count, -60.0)]);
    let (mut project, track) = project_of(&dir, "a.wav", &input);
    let bank = bank(&project);
    add_effect(&mut project, track, EffectKind::Gate(Gate::default()));
    let out = left(&mix(&project, &bank, RATE, 0, count));
    let change = |range: std::ops::Range<usize>| rms_db(&out[range.clone()]) - rms_db(&input[range]);
    // до звука гейт закрыт на всю глубину, 40 дБ
    assert!(
        (change(span(0.1, 0.9)) + 40.0).abs() < 0.01,
        "{:.2}",
        change(span(0.1, 0.9))
    );
    // звук громче порога проходит как есть
    assert!(
        change(span(1.01, 2.0)).abs() < 0.01,
        "{:.3}",
        change(span(1.01, 2.0))
    );
    // после звука гейт держится открытым и плавно закрывается
    assert!(
        change(span(2.0, 2.05)).abs() < 0.5,
        "{:.2}",
        change(span(2.0, 2.05))
    );
    let closing = change(span(2.3, 2.6));
    assert!((-35.0..-5.0).contains(&closing), "{closing:.1}");
    assert!(
        (change(span(3.8, 5.0)) + 40.0).abs() < 1.0,
        "{:.1}",
        change(span(3.8, 5.0))
    );

    // глубина 20 дБ: закрытый гейт только приглушает
    let effect = project.tracks[0].fx[0].id;
    run(
        &mut project,
        Action::SetGate {
            track,
            effect,
            gate: Gate {
                range_db: 20.0,
                ..Gate::default()
            },
        },
    );
    let out = left(&mix(&project, &bank, RATE, 0, count));
    let before = rms_db(&out[span(0.1, 0.9)]) - rms_db(&input[span(0.1, 0.9)]);
    assert!((before + 20.0).abs() < 0.01, "{before:.2}");
}

#[test]
fn playing_from_any_place_sounds_like_playing_through() {
    let dir = scratch("fx-start");
    let count = frames(4.0);
    let input = sum(&[&voice(11, count, 0.5, 3.6, -18.0), &hiss(12, count, -55.0)]);
    let (mut project, track) = project_of(&dir, "a.wav", &input);
    let bank = bank(&project);
    add_effect(
        &mut project,
        track,
        equalizer(&[
            Band::new(BandKind::HighPass, 80.0),
            Band::new(BandKind::Notch, 2870.0),
            band(BandKind::Peak, 2500.0, 3.0),
        ]),
    );
    let denoise = add_effect(&mut project, track, EffectKind::Denoise(Denoise::default()));
    learn(&mut project, &bank, track, denoise, &[(0.0, 0.45)]);
    add_effect(&mut project, track, EffectKind::Gate(Gate::default()));
    let through = mix(&project, &bank, RATE, 0, count);
    for start in [frames(1.3), frames(2.37) + 11] {
        let len = frames(1.0);
        let from_here = mix(&project, &bank, RATE, start as i64, len);
        let diff = max_difference(&from_here, &through[start * 2..(start + len) * 2]);
        assert!(diff < 1e-3, "с кадра {start}: расхождение {diff}");
    }
}

#[test]
fn a_copy_of_the_mixer_goes_on_with_the_same_memory() {
    let dir = scratch("fx-copy");
    let count = frames(2.0);
    let input = sum(&[&voice(13, count, 0.2, 1.8, -18.0), &hiss(14, count, -50.0)]);
    let (mut project, track) = project_of(&dir, "a.wav", &input);
    let bank = bank(&project);
    let denoise = add_effect(&mut project, track, EffectKind::Denoise(Denoise::default()));
    learn(&mut project, &bank, track, denoise, &[(0.0, 0.2)]);
    add_effect(
        &mut project,
        track,
        equalizer(&[Band::new(BandKind::HighPass, 120.0)]),
    );
    let through = mix(&project, &bank, RATE, 0, count);

    let mut mixer = Mixer::new(RATE);
    let mut first = vec![0.0; frames(1.0) * 2];
    mixer.render(&project, &bank, 0, &mut first);
    let mut copy = mixer.clone();
    let (mut a, mut b) = (vec![0.0; frames(1.0) * 2], vec![0.0; frames(1.0) * 2]);
    mixer.render(&project, &bank, frames(1.0) as i64, &mut a);
    copy.render(&project, &bank, frames(1.0) as i64, &mut b);
    assert_eq!(a, b);
    assert_eq!([first, a].concat(), through);

    // правка полосы не начинает цепочку заново: звук идёт дальше без разгона и без скачка
    let eq = project.tracks[0].fx[1].id;
    let mut edited = project.clone();
    run(
        &mut edited,
        Action::SetEqualizer {
            track,
            effect: eq,
            bands: vec![Band::new(BandKind::HighPass, 125.0)],
        },
    );
    let mut next = vec![0.0; 512 * 2];
    copy.render(&edited, &bank, frames(2.0) as i64, &mut next);
    let mut fresh = vec![0.0; 512 * 2];
    Mixer::new(RATE).render(&edited, &bank, frames(2.0) as i64, &mut fresh);
    // свежая цепочка разгоняется по-своему; продолженная помнит звук и отличается от неё
    assert_ne!(next, fresh);
}

#[test]
fn the_print_is_taken_from_what_reaches_the_denoiser() {
    let dir = scratch("fx-learn");
    let count = frames(3.0);
    let input = hiss(15, count, -40.0);
    let (mut project, track) = project_of(&dir, "a.wav", &input);
    let bank = bank(&project);
    let eq = add_effect(
        &mut project,
        track,
        equalizer(&[Band::new(BandKind::LowPass, 1000.0)]),
    );
    let denoise = add_effect(&mut project, track, EffectKind::Denoise(Denoise::default()));
    // средний уровень полос отпечатка около частоты `hz`: треть октавы вокруг неё
    let level = |bins: &[f32], hz: f64| {
        let bin = |hz: f64| (hz / (f64::from(RATE) / noise_window(RATE) as f64)).round() as usize;
        let near = &bins[bin(hz / 1.12)..=bin(hz * 1.12)];
        near.iter().map(|&db| f64::from(db)).sum::<f64>() / near.len() as f64
    };

    // отрезки, которые заходят друг на друга, считаются один раз
    let profile = learn_noise(
        &project,
        &bank,
        track,
        denoise,
        &[(secs(0.5), secs(1.0)), (secs(0.2), secs(0.7))],
    )
    .unwrap();
    assert_eq!(
        (profile.rate, profile.from, profile.len),
        (RATE, secs(0.2), secs(0.8))
    );
    assert_eq!(profile.bins.len(), noise_window(RATE) / 2 + 1);
    // эквалайзер выше шумоподавления срезает верх: в отпечатке его нет (три октавы над срезом
    // в 12 дБ на октаву)
    let (low, high) = (level(&profile.bins, 300.0), level(&profile.bins, 8000.0));
    assert!(low - high > 34.0, "300 Гц {low:.1} дБ, 8 кГц {high:.1} дБ");

    // эквалайзер ниже шумоподавления в отпечаток не попадает: белый шум ровный
    run(
        &mut project,
        Action::MoveEffect {
            track,
            effect: eq,
            index: 1,
        },
    );
    let flat = learn_noise(&project, &bank, track, denoise, &[(secs(0.2), secs(1.0))]).unwrap();
    let (low, high) = (level(&flat.bins, 300.0), level(&flat.bins, 8000.0));
    assert!((low - high).abs() < 1.0, "300 Гц {low:.1} дБ, 8 кГц {high:.1} дБ");
    // Окно белого шума: мощность полосы — дисперсия на сумму квадратов окна, n/2. Средний
    // логарифм случайной мощности ниже логарифма средней, но отпечаток — логарифм средней.
    let expected = -40.0 + 10.0 * (noise_window(RATE) as f64 / 2.0).log10();
    assert!((high - expected).abs() < 1.0, "{high:.1} дБ, ждали {expected:.1}");

    // за краем записи тишина: она в отпечаток не идёт
    let beyond = learn_noise(&project, &bank, track, denoise, &[(secs(2.0), secs(9.0))]).unwrap();
    assert!((level(&beyond.bins, 8000.0) - high).abs() < 1.0);
    assert_eq!(beyond.len, secs(7.0));

    let err = |ranges: &[(f64, f64)], effect: EffectId| {
        let ranges: Vec<(Time, Time)> = ranges.iter().map(|&(a, b)| (secs(a), secs(b))).collect();
        learn_noise(&project, &bank, track, effect, &ranges).unwrap_err()
    };
    assert!(err(&[], denoise).contains("нет отрезка"));
    assert!(err(&[(1.0, 1.02), (1.5, 1.52)], denoise).contains("хотя бы 43 мс"));
    assert!(err(&[(5.0, 6.0)], denoise).contains("тишина"));
    assert!(err(&[(0.2, 1.0)], eq).contains("шумоподавление"));
    assert!(learn_noise(&project, &bank, TrackId(999), denoise, &[(secs(0.2), secs(1.0))]).is_err());
}

#[test]
fn the_ready_file_carries_the_effects() {
    let dir = scratch("fx-render");
    let count = frames(2.0);
    let input = sum(&[&voice(16, count, 0.3, 1.7, -18.0), &hiss(17, count, -50.0)]);
    let (mut project, track) = project_of(&dir, "a.wav", &input);
    let bank = bank(&project);
    let denoise = add_effect(&mut project, track, EffectKind::Denoise(Denoise::default()));
    learn(&mut project, &bank, track, denoise, &[(0.0, 0.3)]);
    add_effect(
        &mut project,
        track,
        equalizer(&[band(BandKind::Peak, 2000.0, 6.0)]),
    );
    let spec = RenderSpec {
        format: SampleFormat::Float32,
        ..RenderSpec::whole_project(&project, dir.join("out.wav"))
    };
    let report = render_to_file(
        &project,
        &bank,
        &spec,
        &AtomicU32::new(0),
        &AtomicBool::new(false),
    )
    .unwrap()
    .unwrap();
    assert_eq!(report.frames, count as u64);
    let file = WavFile::open(&dir.join("out.wav")).unwrap();
    let mut written = vec![0.0f32; count * 2];
    assert_eq!(file.read(0, &mut written, &mut Vec::new()).unwrap(), count);
    assert_eq!(written, mix(&project, &bank, RATE, 0, count));
    assert_ne!(left(&written), input);
}
