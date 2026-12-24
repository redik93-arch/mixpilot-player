//! Компрессор, де-эссер и лимитер в звуке: кривые, времена, потолок, место на ленте и
//! индикаторы.

mod common;

use common::{bank, import, left, mix, noise, peak, right, run, scratch, sine, write_wav};
use mixpilot_editor_audio::fft::fft;
use mixpilot_editor_audio::{
    deesser_listen_hz, deesser_reduction_db, deesser_response_db, limiter_ahead, Chain, Coefficients, Mixer,
    SampleFormat,
};
use mixpilot_editor_core::{
    Action, Band, BandKind, Compressor, DeEsser, Effect, EffectId, EffectKind, Limiter, Project, Time,
    TrackId,
};
use std::f64::consts::PI;
use std::path::Path;

const RATE: u32 = 48_000;

fn frames(seconds: f64) -> usize {
    (seconds * f64::from(RATE)).round() as usize
}

fn amp(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

fn stereo(mono: &[f32]) -> Vec<f32> {
    mono.iter().flat_map(|v| [*v, *v]).collect()
}

/// Пропустить стерео через один эффект.
fn through(kind: EffectKind, io: &[f32]) -> Vec<f32> {
    let effect = Effect {
        id: EffectId(1),
        enabled: true,
        kind,
    };
    let mut chain = Chain::new([&effect], RATE);
    let mut out = io.to_vec();
    for block in out.chunks_mut(4096) {
        chain.process(block);
    }
    out
}

/// Уровень ровного тона по его мощности, дБFS: у синуса с пиком на полной шкале — 0 дБ.
fn tone_db(samples: &[f32]) -> f64 {
    let power = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum::<f64>() / samples.len() as f64;
    10.0 * (2.0 * power).log10()
}

/// Звук через фильтр второго порядка.
fn filtered(samples: &[f32], kind: BandKind, freq: f32) -> Vec<f32> {
    let c = Coefficients::band(&Band::new(kind, freq), f64::from(RATE));
    let mut z = [0.0f64; 2];
    samples
        .iter()
        .map(|s| {
            let x = f64::from(*s);
            let y = c.b0 * x + z[0];
            z[0] = c.b1 * x - c.a1 * y + z[1];
            z[1] = c.b2 * x - c.a2 * y;
            y as f32
        })
        .collect()
}

/// Доля гармоник в тоне частоты `freq`: корень из мощности гармоник со второй по десятую к
/// мощности основного тона. Берётся 32 768 сэмплов с окном Ханна.
fn harmonics(samples: &[f32], freq: f64) -> f64 {
    let n = 1 << 15;
    assert!(samples.len() >= n);
    let mut re: Vec<f64> = (0..n)
        .map(|i| f64::from(samples[i]) * (0.5 - 0.5 * (2.0 * PI * i as f64 / n as f64).cos()))
        .collect();
    let mut im = vec![0.0; n];
    fft(&mut re, &mut im);
    let power_at = |f: f64| -> f64 {
        let bin = (f / f64::from(RATE) * n as f64).round() as usize;
        (bin - 3..=bin + 3).map(|k| re[k] * re[k] + im[k] * im[k]).sum()
    };
    let rest: f64 = (2..=10).map(|k| power_at(freq * k as f64)).sum();
    (rest / power_at(freq)).sqrt()
}

/// Проект из одной записи `samples` (каналов `channels`) с начала ленты.
fn project_of(dir: &Path, samples: &[f32], channels: u16) -> (Project, TrackId) {
    let path = dir.join("a.wav");
    write_wav(&path, RATE, channels, SampleFormat::Float32, samples);
    let mut project = Project::new(RATE);
    let (_, track) = import(&mut project, &path, Time::ZERO, None);
    (project, track)
}

fn add_effect(project: &mut Project, track: TrackId, effect: EffectKind) -> EffectId {
    run(
        project,
        Action::AddEffect {
            chain: track.into(),
            effect,
            index: None,
        },
    )
    .effect
    .unwrap()
}

// ---------------------------------------------------------------- компрессор

#[test]
fn the_compressor_follows_its_curve_whatever_the_attack_and_release() {
    for (attack_ms, release_ms) in [
        (0.1, 10.0),
        (10.0, 120.0),
        (200.0, 2000.0),
        (0.1, 2000.0),
        (200.0, 10.0),
    ] {
        for knee_db in [0.0, 6.0] {
            let settings = Compressor {
                threshold_db: -18.0,
                ratio: 4.0,
                attack_ms,
                release_ms,
                knee_db,
                makeup_db: 0.0,
            };
            for level in [-36.0f32, -18.0, -12.0, 0.0] {
                // ослабление идёт к своему значению со скоростью атаки: ждём двадцать таких времён
                let seconds = (f64::from(attack_ms) * 20.0 / 1000.0).max(1.0) + 0.5;
                let input = sine(RATE, 1000.0, frames(seconds), amp(f64::from(level)));
                let out = left(&through(EffectKind::Compressor(settings), &stereo(&input)));
                let got = tone_db(&out[out.len() - frames(0.25)..]);
                let want = f64::from(level + settings.reduction_db(level));
                assert!(
                    (got - want).abs() < 0.12,
                    "атака {attack_ms}, восстановление {release_ms}, колено {knee_db}, вход {level}: вышло {got:.2}, по кривой {want:.2}"
                );
            }
        }
    }
}

#[test]
fn sound_under_the_threshold_passes_the_compressor_bit_for_bit() {
    // тихий шум (пики −40 дБFS), посередине полсекунды громкого тона
    let count = frames(5.0);
    let mut input: Vec<f32> = noise(7, count, 24).iter().map(|v| v * 0.02).collect();
    let loud = sine(RATE, 440.0, frames(0.5), amp(-3.0));
    let from = frames(0.5);
    for (sample, tone) in input[from..].iter_mut().zip(&loud) {
        *sample += tone;
    }
    let io = stereo(&input);
    let out = through(EffectKind::Compressor(Compressor::default()), &io);
    // до громкого тона компрессор звук не трогал совсем
    assert_eq!(out[..from * 2], io[..from * 2]);
    // на тоне убавил
    let during = from + frames(0.3)..from + frames(0.5);
    assert!(peak(&left(&out)[during.clone()]) < peak(&input[during]) * 0.6);
    // а отпустив, снова не трогает: ослабление дошло ровно до нуля
    let after = frames(3.5) * 2;
    assert_eq!(out[after..], io[after..]);
}

/// Ослабление по времени, дБ: уровень выхода к уровню входа в окнах по 2 мс.
fn gain_trace(input: &[f32], out: &[f32]) -> Vec<f64> {
    let win = frames(0.002);
    input
        .chunks_exact(win)
        .zip(out.chunks_exact(win))
        .map(|(a, b)| tone_db(b) - tone_db(a))
        .collect()
}

#[test]
fn the_attack_and_the_release_take_their_time() {
    let settings = Compressor {
        threshold_db: -24.0,
        ratio: 4.0,
        attack_ms: 50.0,
        release_ms: 300.0,
        knee_db: 0.0,
        makeup_db: 0.0,
    };
    // тихий тон, секунда громкого, снова тихий
    let count = frames(3.0);
    let input: Vec<f32> = sine(RATE, 2000.0, count, 1.0)
        .iter()
        .enumerate()
        .map(|(n, v)| {
            let loud = (frames(1.0)..frames(2.0)).contains(&n);
            v * amp(if loud { -4.0 } else { -30.0 }) as f32
        })
        .collect();
    let out = left(&through(EffectKind::Compressor(settings), &stereo(&input)));
    let trace = gain_trace(&input, &out);
    let at = |seconds: f64| trace[(seconds / 0.002).round() as usize];
    let full = f64::from(settings.reduction_db(-4.0));
    assert!((full + 15.0).abs() < 1e-3);
    // до громкого тона — ничего
    assert_eq!(at(0.9), 0.0);
    // через время атаки пройдено около 63 % пути, через пять — весь
    let share = at(1.05) / full;
    assert!((0.5..0.75).contains(&share), "за время атаки пройдено {share:.2}");
    assert!((at(1.9) - full).abs() < 0.1);
    // после тона через время восстановления осталось около 37 %, потом — ничего
    let left_over = at(2.3) / full;
    assert!(
        (0.28..0.47).contains(&left_over),
        "за время восстановления осталось {left_over:.2}"
    );
    assert!(at(2.03) / full > 0.8);
}

#[test]
fn both_channels_are_turned_down_together_by_the_louder_one() {
    let count = frames(1.5);
    let loud = sine(RATE, 1000.0, count, amp(-6.0));
    let quiet = sine(RATE, 330.0, count, amp(-30.0));
    let io: Vec<f32> = loud.iter().zip(&quiet).flat_map(|(l, r)| [*l, *r]).collect();
    let settings = Compressor {
        knee_db: 0.0,
        ..Compressor::default()
    };
    let out = through(EffectKind::Compressor(settings), &io);
    let tail = count - frames(0.25)..count;
    let turned = |channel: &[f32], dry: &[f32]| tone_db(&channel[tail.clone()]) - tone_db(&dry[tail.clone()]);
    let (l, r) = (turned(&left(&out), &loud), turned(&right(&out), &quiet));
    let want = f64::from(settings.reduction_db(-6.0));
    assert!(
        (l - want).abs() < 0.1,
        "громкий канал: {l:.2}, по кривой {want:.2}"
    );
    assert!(
        (l - r).abs() < 0.02,
        "каналы убавлены по-разному: {l:.3} и {r:.3}"
    );
}

#[test]
fn the_makeup_gain_lifts_everything_after_the_compression() {
    let settings = Compressor {
        makeup_db: 6.0,
        ..Compressor::default()
    };
    let input = sine(RATE, 1000.0, frames(1.0), amp(-40.0));
    let out = left(&through(EffectKind::Compressor(settings), &stereo(&input)));
    assert!((tone_db(&out[frames(0.5)..]) + 34.0).abs() < 0.01);
}

#[test]
fn a_low_tone_stays_clean_under_compression() {
    // 50 Гц под сжатием на 9 дБ: громкость не должна дрожать вслед за волной
    let settings = Compressor {
        threshold_db: -18.0,
        ratio: 4.0,
        attack_ms: 10.0,
        release_ms: 120.0,
        knee_db: 6.0,
        makeup_db: 0.0,
    };
    let input = sine(RATE, 50.0, frames(3.0), amp(-6.0));
    let out = left(&through(EffectKind::Compressor(settings), &stereo(&input)));
    let share = harmonics(&out[frames(1.5)..], 50.0);
    assert!(share < 0.02, "гармоники 50 Гц: {:.2} %", share * 100.0);
    // а на 1 кГц их почти нет
    let input = sine(RATE, 1000.0, frames(3.0), amp(-6.0));
    let out = left(&through(EffectKind::Compressor(settings), &stereo(&input)));
    let share = harmonics(&out[frames(1.5)..], 1000.0);
    assert!(share < 0.001, "гармоники 1 кГц: {:.3} %", share * 100.0);
}

// ---------------------------------------------------------------- де-эссер

#[test]
fn the_deesser_follows_its_curve_and_never_goes_deeper_than_its_depth() {
    let rate = f64::from(RATE);
    for (settings, freq) in [
        (DeEsser::default(), 8000.0),
        (
            DeEsser {
                freq: 4000.0,
                threshold_db: -40.0,
                range_db: 6.0,
            },
            9000.0,
        ),
        (
            DeEsser {
                freq: 9000.0,
                threshold_db: -20.0,
                range_db: 24.0,
            },
            12_000.0,
        ),
    ] {
        // боковая цепь слушает звук через фильтр высоких частот чуть ниже частоты де-эссера
        let side = Coefficients::band(&Band::new(BandKind::HighPass, deesser_listen_hz(&settings)), rate);
        for level in [-60.0f64, -30.0, -18.0, -6.0, 0.0] {
            let input = sine(RATE, freq, frames(1.0), amp(level));
            let out = left(&through(EffectKind::DeEsser(settings), &stereo(&input)));
            let got = tone_db(&out[frames(0.75)..]) - level;
            let heard = level + side.response_db(freq, rate);
            let reduction = deesser_reduction_db(&settings, heard as f32);
            let want = deesser_response_db(&settings, reduction, freq, rate);
            assert!(
                (got - want).abs() < 0.3,
                "{settings:?}, тон {freq} Гц на {level} дБ: вышло {got:.2}, по кривой {want:.2}"
            );
            assert!(
                got > -f64::from(settings.range_db) - 0.05,
                "глубже глубины: {got:.2}"
            );
            assert!(got < 0.01);
        }
    }
}

#[test]
fn only_the_hiss_is_turned_down_and_only_while_it_sounds() {
    // «голос» — тон 300 Гц; с 1,0 до 1,3 с на нём резкая «с»: шум от 4,5 до 9 кГц
    let count = frames(3.0);
    let voice = sine(RATE, 300.0, count, amp(-12.0));
    let band = filtered(
        &filtered(&noise(21, count, 24), BandKind::HighPass, 4500.0),
        BandKind::LowPass,
        9000.0,
    );
    let hiss: Vec<f32> = band
        .iter()
        .enumerate()
        .map(|(n, v)| {
            if (frames(1.0)..frames(1.3)).contains(&n) {
                *v
            } else {
                0.0
            }
        })
        .collect();
    let input: Vec<f32> = voice.iter().zip(&hiss).map(|(a, b)| a + b).collect();
    let io = stereo(&input);
    let out = through(EffectKind::DeEsser(DeEsser::default()), &io);
    // до «с» звук не тронут совсем: голос де-эссер не слышит
    assert_eq!(out[..frames(0.99) * 2], io[..frames(0.99) * 2]);
    // на «с» её полоса тише почти на всю глубину, а голос остался как был
    let during = frames(1.1)..frames(1.28);
    let around = |x: &[f32]| {
        let band = filtered(
            &filtered(x, BandKind::HighPass, 5000.0),
            BandKind::LowPass,
            7500.0,
        );
        tone_db(&band[during.clone()])
    };
    let bottom = |x: &[f32]| tone_db(&filtered(x, BandKind::LowPass, 1000.0)[during.clone()]);
    let out_left = left(&out);
    let cut = around(&out_left) - around(&input);
    assert!((-10.5..-6.0).contains(&cut), "полоса «с»: {cut:.1} дБ");
    let kept = bottom(&out_left) - bottom(&input);
    assert!(kept.abs() < 0.2, "голос под «с»: {kept:.2} дБ");
    // через секунду после «с» де-эссер снова не трогает звук
    let after = frames(2.3) * 2;
    assert_eq!(out[after..], io[after..]);
}

// ---------------------------------------------------------------- лимитер

/// «Речь» с острыми пиками: шум, громкость которого ходит слогами, с отдельными выбросами.
fn spiky(count: usize) -> Vec<f32> {
    noise(33, count, 24)
        .iter()
        .enumerate()
        .map(|(n, v)| {
            let t = n as f64 / f64::from(RATE);
            let syllable = 0.5 + 0.5 * (2.0 * PI * 3.3 * t).sin();
            let spike = if n % 7919 == 0 { 3.0 } else { 1.0 };
            (f64::from(*v) * 1.6 * syllable * spike) as f32
        })
        .collect()
}

#[test]
fn nothing_leaves_the_limiter_above_its_ceiling() {
    let input = spiky(frames(4.0));
    assert!(peak(&input) > 1.5, "в звуке есть пики выше полной шкалы");
    let io = stereo(&input);
    for (gain_db, ceiling_db) in [
        (0.0f32, -1.0f32),
        (12.0, -1.0),
        (0.0, 0.0),
        (6.0, -12.0),
        (24.0, -24.0),
    ] {
        for release_ms in [10.0, 100.0, 1000.0] {
            let settings = Limiter {
                gain_db,
                ceiling_db,
                release_ms,
            };
            let out = through(EffectKind::Limiter(settings), &io);
            let ceiling = amp(f64::from(ceiling_db)) as f32;
            let top = peak(&out);
            assert!(top <= ceiling, "{settings:?}: пик {top} выше потолка {ceiling}");
            // и до потолка звук доходит: лимитер не убавляет с запасом
            assert!(
                top > ceiling * 0.97,
                "{settings:?}: пик {top} далеко от потолка {ceiling}"
            );
        }
    }
}

#[test]
fn the_limiter_keeps_the_sound_on_its_place_and_leaves_what_is_under_the_ceiling() {
    let dir = scratch("limiter-place");
    // тихая запись (пики −12 дБFS) с одиночным щелчком
    let count = frames(2.0);
    let mut input: Vec<f32> = noise(5, count, 24).iter().map(|v| v * 0.5).collect();
    let click = frames(1.234);
    input[click] = 0.8;
    let (mut project, track) = project_of(&dir, &input, 1);
    let bank = bank(&project);
    let dry = mix(&project, &bank, RATE, 0, count);
    add_effect(&mut project, track, EffectKind::Limiter(Limiter::default()));
    // лимитеру здесь нечего делать: сведение возвращает его задержку, и звук выходит бит в бит
    let wet = mix(&project, &bank, RATE, 0, count);
    assert_eq!(wet, dry);

    // а теперь щелчок выше потолка: он остаётся на своём кадре и становится ровно потолком
    input[click] = 1.5;
    let (mut project, track) = project_of(&dir, &input, 1);
    let loud_bank = common::bank(&project);
    add_effect(&mut project, track, EffectKind::Limiter(Limiter::default()));
    let wet = left(&mix(&project, &loud_bank, RATE, 0, count));
    let ceiling = amp(-1.0) as f32;
    assert!((wet[click] - ceiling).abs() < 1e-6, "щелчок: {}", wet[click]);
    assert!(wet.iter().all(|v| v.abs() <= ceiling));
    // громкость опускается заранее, за 5 мс до щелчка, и до этого звук не тронут
    let ahead = limiter_ahead(RATE);
    assert_eq!(ahead, 240);
    let before = click - ahead - 1;
    assert_eq!(wet[..before], input[..before]);
    let just_before = wet[click - 10] / input[click - 10];
    assert!(
        (0.55..0.7).contains(&just_before),
        "перед щелчком множитель {just_before}"
    );
}

#[test]
fn the_input_gain_brings_the_sound_up_to_the_ceiling() {
    // тихий тон лимитер только усиливает
    let input = sine(RATE, 1000.0, frames(1.0), amp(-30.0));
    let settings = Limiter {
        gain_db: 12.0,
        ..Limiter::default()
    };
    let out = left(&through(EffectKind::Limiter(settings), &stereo(&input)));
    assert!((tone_db(&out[frames(0.5)..]) + 18.0).abs() < 0.01);
    // громкий тон упирается в потолок и остаётся чистым тоном: громкость стоит на месте
    let input = sine(RATE, 1000.0, frames(2.0), amp(-3.0));
    let out = left(&through(EffectKind::Limiter(settings), &stereo(&input)));
    let tail = &out[frames(1.0)..];
    assert!((tone_db(tail) + 1.0).abs() < 0.05, "уровень {:.2}", tone_db(tail));
    assert!(peak(tail) <= amp(-1.0) as f32);
    let share = harmonics(tail, 1000.0);
    assert!(share < 0.001, "гармоники: {:.3} %", share * 100.0);
}

#[test]
fn the_limiter_lets_the_volume_back_in_its_release_time() {
    let settings = Limiter {
        gain_db: 0.0,
        ceiling_db: -12.0,
        release_ms: 200.0,
    };
    // секунда громкого тона (на 12 дБ выше потолка), потом тихий
    let count = frames(3.0);
    let input: Vec<f32> = sine(RATE, 2000.0, count, 1.0)
        .iter()
        .enumerate()
        .map(|(n, v)| v * amp(if n < frames(1.0) { 0.0 } else { -30.0 }) as f32)
        .collect();
    let out = left(&through(EffectKind::Limiter(settings), &stereo(&input)));
    // звук из лимитера выходит на 5 мс позже
    let ahead = limiter_ahead(RATE);
    let trace = gain_trace(&input[..count - ahead], &out[ahead..]);
    let at = |seconds: f64| trace[(seconds / 0.002).round() as usize];
    assert!((at(0.9) + 12.0).abs() < 0.05);
    // через время восстановления множитель прошёл около 63 % пути от 0,25 до 1
    let gain = amp(at(1.2));
    let share = (gain - 0.25) / 0.75;
    assert!(
        (0.55..0.72).contains(&share),
        "за время восстановления пройдено {share:.2}"
    );
    assert!(at(2.9).abs() < 0.01);
}

#[test]
fn a_low_tone_is_limited_without_a_buzz() {
    // 50 Гц на 6 дБ выше потолка: волна длиннее 5 мс, и лимитер отпускает громкость между
    // пиками; с восстановлением 100 мс дрожание должно оставаться малым
    let settings = Limiter {
        gain_db: 6.0,
        ..Limiter::default()
    };
    let input = sine(RATE, 50.0, frames(3.0), amp(-1.0));
    let out = left(&through(EffectKind::Limiter(settings), &stereo(&input)));
    let tail = &out[frames(1.5)..];
    assert!(peak(tail) <= amp(-1.0) as f32);
    let share = harmonics(tail, 50.0);
    assert!(share < 0.02, "гармоники 50 Гц: {:.2} %", share * 100.0);
}

// ---------------------------------------------------------------- индикаторы

#[test]
fn the_meters_tell_how_much_each_effect_turns_the_sound_down() {
    let dir = scratch("fx-meters");
    let count = frames(2.0);
    let input = sine(RATE, 1000.0, count, amp(-6.0));
    let (mut project, track) = project_of(&dir, &input, 1);
    let bank = bank(&project);
    let settings = Compressor {
        knee_db: 0.0,
        ..Compressor::default()
    };
    let comp = add_effect(&mut project, track, EffectKind::Compressor(settings));
    let limiter = add_effect(
        &mut project,
        track,
        EffectKind::Limiter(Limiter {
            gain_db: 0.0,
            ceiling_db: -20.0,
            release_ms: 100.0,
        }),
    );
    let mut mixer = Mixer::new(RATE);
    let mut out = vec![0.0f32; count * 2];
    // без индикаторов показаний нет
    mixer.render(&project, &bank, 0, &mut out[..frames(0.5) * 2]);
    assert!(mixer.take_levels().effects().is_empty());
    mixer.set_metering(true);
    mixer.render(&project, &bank, frames(0.5) as i64, &mut out[..frames(1.0) * 2]);
    let levels = mixer.take_levels();
    let comp_meter = levels.effect(comp).expect("показания компрессора");
    // компрессор видит тон на −6 дБ и убавляет его по кривой
    assert!((comp_meter.level_db + 6.0).abs() < 0.2, "{comp_meter:?}");
    let want = -settings.reduction_db(-6.0);
    assert!(
        (comp_meter.reduction_db - want).abs() < 0.2,
        "{comp_meter:?}, по кривой {want}"
    );
    // лимитеру достаётся уже сжатый тон: он опускает его до потолка
    let limiter_meter = levels.effect(limiter).expect("показания лимитера");
    let after_comp = -6.0 - want;
    assert!(
        (limiter_meter.level_db - after_comp).abs() < 0.2,
        "{limiter_meter:?}"
    );
    assert!(
        (limiter_meter.reduction_db - (after_comp + 20.0)).abs() < 0.2,
        "{limiter_meter:?}"
    );
    // показания забраны: следующий раз — только новые
    assert!(mixer.take_levels().effects().is_empty());
}
