//! Измерение звука: пики, перегруз, громкость, тишина по краям, фон, щелчки, каналы, гул,
//! звон, полоса речи.
//!
//! Опорные значения громкости взяты из EBU Tech 3341 и 3342: стереосинус 1 кГц с пиком −23 дБFS
//! звучит на −23,0 LUFS, тот же синус в одном канале — на −26,0, а тихие куски вокруг громкого
//! (−40, −23, −40 по двадцать секунд) интегральную громкость не опускают.
//!
//! Числа сверены с измерением приложения MixPilot (`analyzeWav`) на 51 записи: тоны, шум,
//! «речь», перегруз, стыки у границ блоков, шесть каналов, частоты от 22 до 96 кГц, гул 50 и
//! 60 Гц, свисты звона, нота с гармониками. Наибольшее расхождение — в пятнадцатом знаке.

mod common;

use common::{scratch, write_wav};
use mixpilot_editor_audio::{measure_file, Measure, Meter, SampleFormat, WavFile};
use std::f64::consts::PI;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

const RATE: u32 = 48_000;

/// Синус с пиком `peak_db` дБFS.
fn tone(rate: u32, seconds: f64, freq: f64, peak_db: f64, phase: f64) -> Vec<f32> {
    let amp = 10f64.powf(peak_db / 20.0);
    (0..(seconds * rate as f64).round() as usize)
        .map(|n| (amp * (2.0 * PI * freq * n as f64 / rate as f64 + phase).sin()) as f32)
        .collect()
}

fn silence(rate: u32, seconds: f64) -> Vec<f32> {
    vec![0.0; (seconds * rate as f64).round() as usize]
}

/// Белый шум с уровнем `rms_db` дБFS. Зерно постоянное: шум каждый раз один и тот же.
fn noise(seed: u32, rate: u32, seconds: f64, rms_db: f64) -> Vec<f32> {
    let amp = 10f64.powf(rms_db / 20.0);
    let mut state = seed.max(1);
    let mut uniform = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        (state as f64 + 1.0) / (u32::MAX as f64 + 2.0)
    };
    (0..(seconds * rate as f64).round() as usize)
        .map(|_| {
            let (u1, u2) = (uniform(), uniform());
            (amp * (-2.0 * u1.ln()).sqrt() * (2.0 * PI * u2).cos()) as f32
        })
        .collect()
}

fn join(parts: &[&[f32]]) -> Vec<f32> {
    parts.concat()
}

/// Каналы в один поток: кадры подряд, по сэмплу на канал.
fn interleave(channels: &[&[f32]]) -> Vec<f32> {
    let frames = channels[0].len();
    let mut out = Vec::with_capacity(frames * channels.len());
    for frame in 0..frames {
        for channel in channels {
            out.push(channel[frame]);
        }
    }
    out
}

fn measure(rate: u32, channels: &[&[f32]]) -> Measure {
    let mut meter = Meter::new(rate, channels.len() as u16);
    meter.push(&interleave(channels));
    meter.finish()
}

#[track_caller]
fn assert_near(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual} вместо {expected} (допуск {tolerance})"
    );
}

#[test]
fn a_stereo_tone_at_minus_23_dbfs_is_minus_23_lufs() {
    let s = tone(RATE, 10.0, 1000.0, -23.0, 0.0);
    let m = measure(RATE, &[&s, &s]);
    assert_eq!((m.sample_rate, m.channels, m.frames), (RATE, 2, 480_000));
    assert_near(m.duration(), 10.0, 1e-9);
    assert_near(m.lufs_integrated, -23.0, 0.1);
    assert_near(m.lufs_momentary_max, -23.0, 0.15);
    assert_near(m.lufs_short_term_max, -23.0, 0.15);
    assert_near(m.sample_peak_db, -23.0, 0.05);
    // у тона 1 кГц между сэмплами выше, чем на сэмплах, не бывает
    assert_near(m.true_peak_db, -23.0, 0.1);
    assert!(m.true_peak_db >= m.sample_peak_db);
    assert_eq!((m.clipped_samples, m.clip_runs, m.clicks), (0, 0, 0));
    assert_eq!((m.leading_silence, m.trailing_silence), (0.0, 0.0));
    assert!(m.loudness_range < 0.1, "LRA {}", m.loudness_range);
    // уровень синуса на 3,01 дБ ниже его пика
    assert_eq!(m.segment_rms_db.len(), 10);
    for level in &m.segment_rms_db {
        assert_near(*level, -26.01, 0.05);
    }
    assert_near(m.noise_floor_db, -26.01, 0.1);
    assert_near(m.rms_spread(), 0.0, 0.01);
    // то же число, что даёт MixPilot на такой же записи: −22,9933
    assert_near(m.lufs_integrated, -22.9933, 1e-3);
}

#[test]
fn one_channel_of_the_same_tone_is_three_lu_quieter() {
    let m = measure(RATE, &[&tone(RATE, 5.0, 1000.0, -23.0, 0.0)]);
    assert_near(m.lufs_integrated, -26.01, 0.1);
    assert_near(m.sample_peak_db, -23.0, 0.05);
    assert_eq!(m.correlation, 1.0, "у одного канала похожесть единица");
    assert_eq!(m.channel_rms_db.len(), 1);
}

#[test]
fn other_sample_rates_read_the_same_loudness() {
    // коэффициенты взвешивания считаются под частоту записи
    for rate in [22_050, 44_100, 96_000] {
        let s = tone(rate, 4.0, 1000.0, -23.0, 0.0);
        let m = measure(rate, &[&s, &s]);
        assert_near(m.lufs_integrated, -23.0, 0.1);
        assert_near(m.sample_peak_db, -23.0, 0.05);
        assert_eq!(m.clicks, 0, "{rate} Гц");
    }
}

#[test]
fn quiet_parts_around_a_loud_one_do_not_pull_the_loudness_down() {
    // относительный гейт: блоки на 10 LU тише среднего в интегральную громкость не идут
    for quiet in [-40.0, -45.0] {
        let s = join(&[
            &tone(RATE, 20.0, 1000.0, quiet, 0.0),
            &tone(RATE, 20.0, 1000.0, -23.0, 0.0),
            &tone(RATE, 20.0, 1000.0, quiet, 0.0),
        ]);
        let m = measure(RATE, &[&s, &s]);
        assert_near(m.lufs_integrated, -23.0, 0.1);
        // диапазон громкости — разница между тихим и громким
        assert_near(m.loudness_range, -23.0 - quiet, 1.5);
        assert_near(m.lufs_short_term_max, -23.0, 0.15);
    }
}

#[test]
fn the_gate_sits_ten_units_below_the_average() {
    let loud = tone(RATE, 10.0, 1000.0, -20.0, 0.0);
    let alone = measure(RATE, &[&loud]).lufs_integrated;
    let followed_by = |quiet: f64| {
        let s = join(&[&loud, &tone(RATE, 10.0, 1000.0, quiet, 0.0)]);
        measure(RATE, &[&s]).lufs_integrated
    };
    // половина записи на 12 дБ тише: это 9,3 LU ниже среднего, кусок идёт в громкость и
    // опускает её на 2,74
    assert_near(followed_by(-32.0), alone - 2.74, 0.1);
    // на 14 дБ тише: это 11,2 LU ниже среднего, кусок отброшен
    assert_near(followed_by(-34.0), alone, 0.1);
}

#[test]
fn a_long_pause_does_not_lower_the_gate() {
    // абсолютный гейт: что тише −70 LUFS, не участвует и в самом пороге. Иначе долгая пауза
    // опустила бы порог, и тихое место (на 15 LU тише громкого) вошло бы в громкость
    let loud = tone(RATE, 5.0, 1000.0, -20.0, 0.0);
    let s = join(&[
        &loud,
        &tone(RATE, 5.0, 1000.0, -35.0, 0.0),
        &noise(13, RATE, 40.0, -90.0),
    ]);
    let alone = measure(RATE, &[&loud]).lufs_integrated;
    assert_near(measure(RATE, &[&s]).lufs_integrated, alone, 0.3);
}

#[test]
fn the_loudness_range_follows_ebu_tech_3342() {
    let range = |seconds: f64, levels: &[f64]| {
        let parts: Vec<Vec<f32>> = levels
            .iter()
            .map(|level| tone(RATE, seconds, 1000.0, *level, 0.0))
            .collect();
        let parts: Vec<&[f32]> = parts.iter().map(Vec::as_slice).collect();
        measure(RATE, &[&join(&parts)]).loudness_range
    };
    // опорные сигналы из EBU Tech 3342: по двадцать секунд на каждом уровне, допуск ±1 LU
    assert_near(range(20.0, &[-20.0, -30.0]), 10.0, 1.0);
    assert_near(range(20.0, &[-20.0, -15.0]), 5.0, 1.0);
    assert_near(range(20.0, &[-40.0, -20.0]), 20.0, 1.0);
    // места на 20 LU тише среднего в диапазон не идут: остаётся разница между −35 и −20
    assert_near(range(20.0, &[-50.0, -35.0, -20.0, -35.0, -50.0]), 15.0, 1.0);
    // верх диапазона — 95-я доля: громкое место в десятую часть записи (10 с из 100) в него
    // попадает, это 20 LU от −36 до −16, а не 10 от −36 до −26
    let mostly_quiet = [
        -36.0, -36.0, -36.0, -36.0, -36.0, -26.0, -26.0, -26.0, -26.0, -16.0,
    ];
    assert_near(range(10.0, &mostly_quiet), 20.0, 1.0);
}

#[test]
fn a_short_phrase_is_seen_whole_by_the_momentary_loudness_only() {
    // секунда на −20 среди тихого: окно 400 мс помещается в неё целиком, а окно 3 с захватывает
    // и тихое вокруг
    let s = join(&[
        &tone(RATE, 4.0, 1000.0, -60.0, 0.0),
        &tone(RATE, 1.0, 1000.0, -20.0, 0.0),
        &tone(RATE, 4.0, 1000.0, -60.0, 0.0),
    ]);
    let m = measure(RATE, &[&s, &s]);
    assert_near(m.lufs_momentary_max, -20.0, 0.15);
    // треть окна на −20, остальное почти тишина: 10·lg(1/3) = −4,77
    assert_near(m.lufs_short_term_max, -24.77, 0.15);
}

#[test]
fn surround_channels_weigh_more_and_the_low_frequency_one_is_left_out() {
    let s = tone(RATE, 3.0, 1000.0, -23.0, 0.0);
    let zero = silence(RATE, 3.0);
    // запись 5.1, звук только в одном канале
    let only = |channel: usize| {
        let channels: Vec<&[f32]> = (0..6)
            .map(|c| if c == channel { &s[..] } else { &zero[..] })
            .collect();
        measure(RATE, &channels).lufs_integrated
    };
    let front = only(0);
    assert_near(front, -26.01, 0.1);
    assert_near(only(2), front, 1e-9);
    // тыловые идут с весом 1,41 (+1,49 дБ), низкочастотный в громкость не идёт
    assert_near(only(4), front + 1.49, 0.01);
    assert_near(only(5), front + 1.49, 0.01);
    assert_eq!(only(3), f64::NEG_INFINITY);
}

#[test]
fn silence_has_no_level_and_is_silent_from_end_to_end() {
    let zero = silence(RATE, 3.0);
    let m = measure(RATE, &[&zero, &zero]);
    for level in [
        m.lufs_integrated,
        m.lufs_momentary_max,
        m.lufs_short_term_max,
        m.sample_peak_db,
        m.true_peak_db,
        m.noise_floor_db,
    ] {
        assert_eq!(level, f64::NEG_INFINITY);
    }
    assert_near(m.leading_silence, 3.0, 1e-9);
    assert_near(m.trailing_silence, 3.0, 1e-9);
    assert_eq!((m.clicks, m.clipped_samples, m.loudness_range), (0, 0, 0.0));
    assert_eq!(m.channel_rms_db, [f64::NEG_INFINITY; 2]);
}

#[test]
fn silence_at_the_edges_and_the_floor_in_a_pause() {
    let s = join(&[
        &silence(RATE, 2.0),
        &tone(RATE, 3.0, 1000.0, -20.0, 0.0),
        &noise(7, RATE, 2.0, -60.0),
        &tone(RATE, 3.0, 1000.0, -20.0, 0.0),
        &silence(RATE, 1.0),
    ]);
    let m = measure(RATE, &[&s]);
    assert_near(m.leading_silence, 2.0, 0.02);
    assert_near(m.trailing_silence, 1.0, 0.02);
    // фон — то, что слышно в паузе между фразами, а не тишина по краям
    assert_near(m.noise_floor_db, -60.0, 1.5);
    assert_eq!(m.segment_rms_db.len(), 11);
    assert!(m.segment_rms_db[6] < m.segment_rms_db[3] - 30.0);
    assert_eq!(m.clicks, 0, "{:?}", m.click_times);

    // в живой записи по краям не нули, а шум комнаты: что тише −60 дБFS — тишина, и в фон она
    // не идёт; а тихий хвост на −50 — ещё звук
    let s = join(&[
        &noise(1, RATE, 2.0, -75.0),
        &tone(RATE, 3.0, 1000.0, -20.0, 0.0),
        &noise(7, RATE, 2.0, -55.0),
        &tone(RATE, 3.0, 1000.0, -20.0, 0.0),
        &tone(RATE, 1.0, 1000.0, -50.0, 0.0),
        &noise(2, RATE, 2.0, -75.0),
    ]);
    let m = measure(RATE, &[&s]);
    assert_near(m.leading_silence, 2.0, 0.02);
    assert_near(m.trailing_silence, 2.0, 0.02);
    assert_near(m.noise_floor_db, -55.0, 1.5);
}

#[test]
fn clipping_is_counted_in_samples_and_in_runs() {
    // синус на 3 дБ громче полной шкалы, срезанный по ней
    let s: Vec<f32> = tone(RATE, 2.0, 1000.0, 3.0, 0.0)
        .into_iter()
        .map(|v| v.clamp(-1.0, 1.0))
        .collect();
    let m = measure(RATE, &[&s, &s]);
    assert_near(m.sample_peak_db, 0.0, 0.01);
    // каждая полуволна каждого канала — один перегруз: 2 с × 1000 Гц × 2 полуволны × 2 канала
    assert_eq!(m.clip_runs, 8000);
    assert_eq!(m.clipped_samples, 88_000);

    // один сэмпл на полной шкале перегрузом не считается, а пробег через границу блока — один
    let mut s = tone(RATE, 3.0, 100.0, -30.0, 0.0);
    let second = RATE as usize;
    for (at, value) in [
        (second - 1, 1.0),
        (second, 1.0),
        (second + 5000, 1.0),
        (second + 5002, -1.0),
    ] {
        s[at] = value;
    }
    let m = measure(RATE, &[&s]);
    assert_eq!((m.clipped_samples, m.clip_runs), (4, 1));
}

#[test]
fn the_true_peak_is_found_between_samples() {
    // 12 кГц со сдвигом фазы 45°: сэмплы попадают на −3 дБ, а сама волна доходит до полной шкалы
    let m = measure(RATE, &[&tone(RATE, 2.0, 12_000.0, 0.0, PI / 4.0)]);
    assert_near(m.sample_peak_db, -3.01, 0.05);
    assert_near(m.true_peak_db, 0.0, 0.3);
    assert_eq!(m.clip_runs, 0);

    // одиночный всплеск (полоса до 18 кГц) с вершиной посередине между двумя сэмплами: соседние
    // сэмплы стоят на 0,78 её высоты (−2,1 дБ), а вокруг почти тишина
    let centre = 100.5;
    let s: Vec<f32> = (0..2000)
        .map(|n| {
            let x = 0.75 * PI * (n as f64 - centre);
            // затухание к краям, чтобы всплеск был коротким
            let taper = (-(x / PI / 18.0).powi(2)).exp();
            (taper * x.sin() / x) as f32
        })
        .collect();
    let m = measure(RATE, &[&s]);
    assert_near(m.sample_peak_db, -2.11, 0.05);
    assert_near(m.true_peak_db, 0.0, 0.5);
}

#[test]
fn a_constant_offset_is_reported() {
    // волна сдвинута вниз и ходит от 0 до −0,2
    let s: Vec<f32> = tone(RATE, 1.0, 1000.0, -20.0, 0.0)
        .into_iter()
        .map(|v| v - 0.1)
        .collect();
    let m = measure(RATE, &[&s]);
    assert_near(m.dc_offset[0], -0.1, 0.002);
    // пик — наибольшее отклонение от нуля, в какую бы сторону оно ни было
    assert_near(m.sample_peak_db, -13.98, 0.05);
}

#[test]
fn a_hard_joint_clicks_and_a_soft_one_does_not() {
    let n = 2 * RATE as usize;
    let w = 2.0 * PI * 1000.0 / RATE as f64;
    // первый кусок кончается на пике (+0,1), второй начинается с минимума (−0,1): скачок 0,2
    let first = tone(RATE, 2.0, 1000.0, -20.0, PI / 2.0 - w * (n - 1) as f64);
    let second = tone(RATE, 2.0, 700.0, -20.0, -PI / 2.0);
    let hard = join(&[&first, &second]);
    let m = measure(RATE, &[&hard]);
    assert_eq!(m.clicks, 1, "{:?}", m.click_times);
    assert_near(m.click_times[0], 2.0, 0.002);

    // тот же стык в обоих каналах — один щелчок, а не два
    assert_eq!(measure(RATE, &[&hard, &hard]).clicks, 1);

    // с кроссфейдом 10 мс щелчка нет
    let fade = RATE as usize / 100;
    let mut soft = first[..n - fade].to_vec();
    for i in 0..fade {
        let k = i as f32 / fade as f32;
        soft.push(first[n - fade + i] * (1.0 - k) + second[i] * k);
    }
    soft.extend_from_slice(&second[fade..]);
    assert_eq!(measure(RATE, &[&soft]).clicks, 0);

    // звук начинается с пика сразу после тишины: щелчок; с фейдом 50 мс его нет
    let abrupt = join(&[&silence(RATE, 2.0), &tone(RATE, 2.0, 1000.0, -20.0, PI / 2.0)]);
    let m = measure(RATE, &[&abrupt]);
    assert_eq!(m.clicks, 1, "{:?}", m.click_times);
    assert_near(m.click_times[0], 2.0, 0.002);
    let mut faded = abrupt.clone();
    let fade = RATE as usize / 20;
    for i in 0..fade {
        faded[n + i] *= i as f32 / fade as f32;
    }
    assert_eq!(measure(RATE, &[&faded]).clicks, 0);
}

#[test]
fn sharp_sounds_of_the_recording_itself_are_not_clicks() {
    // всплеск шума на 6 мс внутри тона (удар, взрывная согласная): разрыва волны в нём нет
    let mut s = tone(RATE, 3.0, 1000.0, -20.0, 0.0);
    for (i, v) in noise(3, RATE, 0.006, -12.0).into_iter().enumerate() {
        s[RATE as usize + i] += v;
    }
    let m = measure(RATE, &[&s]);
    assert_eq!(m.clicks, 0, "{:?}", m.click_times);
    // совсем короткий резкий звук, в миллисекунду (взрывная согласная, удар палочки): волна в
    // нём гладкая, скачок не сидит между двумя соседними сэмплами
    let mut s = tone(RATE, 3.0, 200.0, -20.0, 0.0);
    let centre = 2 * RATE as i64;
    for k in -40i64..=40 {
        let t = k as f64 / RATE as f64;
        let envelope = (-(t / 0.00025).powi(2) / 2.0).exp();
        s[(centre + k) as usize] += (0.3 * envelope * (2.0 * PI * 6000.0 * t).sin()) as f32;
    }
    let m = measure(RATE, &[&s]);
    assert_eq!(m.clicks, 0, "{:?}", m.click_times);
    // и сам шум щелчками не считается
    let m = measure(RATE, &[&noise(11, RATE, 4.0, -20.0)]);
    assert_eq!(m.clicks, 0, "{:?}", m.click_times);
}

/// Тон, у которого в названных кадрах волна рвётся: с этого места она сдвинута на `step`, а со
/// следующего разрыва снова стоит на месте.
fn broken_tone(seconds: f64, freq: f64, peak_db: f64, step: f32, breaks: &[usize]) -> Vec<f32> {
    let mut shift = 0.0;
    tone(RATE, seconds, freq, peak_db, 0.0)
        .into_iter()
        .enumerate()
        .map(|(n, v)| {
            if breaks.contains(&n) {
                shift = if shift == 0.0 { step } else { 0.0 };
            }
            v + shift
        })
        .collect()
}

#[test]
fn clicks_are_found_wherever_they_fall_and_merged_across_channels() {
    let frames = |m: &Measure| -> Vec<u64> {
        m.click_times
            .iter()
            .map(|t| (t * RATE as f64).round() as u64)
            .collect()
    };
    // разрывы посреди блока, на самой его границе и рядом с ней: каждый найден на своём месте
    let breaks = [47_000, 48_000, 96_001, 143_999, 150_000];
    let m = measure(RATE, &[&broken_tone(4.0, 210.0, -14.0, 0.15, &breaks)]);
    assert_eq!(frames(&m), [47_000, 48_000, 96_001, 143_999, 150_000]);
    assert_eq!(m.clicks, 5);
    // в первых и последних 10 мс записи окна вокруг разрыва нет: там его не ищут
    let m = measure(RATE, &[&broken_tone(4.0, 210.0, -14.0, 0.15, &[5, 191_990])]);
    assert_eq!(m.clicks, 0, "{:?}", m.click_times);

    // в каналах стыки в одном месте, в 3 мс друг от друга (это один щелчок) и в 8 мс (два)
    let left = broken_tone(6.0, 180.0, -16.0, 0.15, &[48_000, 96_000, 144_000]);
    let right = broken_tone(6.0, 230.0, -16.0, 0.15, &[48_000, 96_144, 144_384]);
    let m = measure(RATE, &[&left, &right]);
    assert_eq!(frames(&m), [48_000, 96_000, 144_000, 144_384]);

    // много щелчков: считаются все, а мест запоминается пятьдесят
    let many: Vec<usize> = (0..60).map(|k| 9_000 + k * 15_731).collect();
    let m = measure(RATE, &[&broken_tone(20.0, 170.0, -18.0, 0.15, &many)]);
    assert_eq!((m.clicks, m.click_times.len()), (60, 50));
}

#[test]
fn a_break_counts_only_where_it_can_be_heard() {
    // один и тот же разрыв слышен в тихой записи и тонет в громкой: порог идёт за уровнем
    let quiet = broken_tone(4.0, 50.0, -20.0, 0.05, &[96_000]);
    let loud = broken_tone(4.0, 50.0, -6.0, 0.05, &[96_000]);
    assert_eq!(measure(RATE, &[&quiet]).clicks, 1);
    assert_eq!(measure(RATE, &[&loud]).clicks, 0);
    // общее усиление счёт не меняет
    let halved: Vec<f32> = quiet.iter().map(|v| v * 0.5).collect();
    assert_eq!(measure(RATE, &[&halved]).clicks, 1);
    // а совсем малый скачок не считается нигде: он не отличим от шума
    let faint = broken_tone(4.0, 50.0, -50.0, 0.0015, &[96_000]);
    assert_eq!(measure(RATE, &[&faint]).clicks, 0);
}

#[test]
fn channels_are_compared() {
    let left = tone(RATE, 2.0, 1000.0, -20.0, 0.0);
    // «мёртвый» правый канал: в нём только шум
    let m = measure(RATE, &[&left, &noise(5, RATE, 2.0, -80.0)]);
    assert_near(m.channel_rms_db[0], -23.01, 0.1);
    assert_near(m.channel_rms_db[1], -80.0, 1.0);
    assert!(m.correlation.abs() < 0.05, "{}", m.correlation);

    // моно в оба канала
    let m = measure(RATE, &[&left, &left]);
    assert_eq!(m.channel_rms_db[0], m.channel_rms_db[1]);
    assert_near(m.correlation, 1.0, 1e-9);

    // тот же звук, но в одном канале вчетверо тише: похожесть от уровня не зависит
    let quieter: Vec<f32> = left.iter().map(|v| v * 0.25).collect();
    assert_near(measure(RATE, &[&left, &quieter]).correlation, 1.0, 1e-9);

    // каналы со сдвигом фазы 60°: похожесть — косинус сдвига
    let m = measure(RATE, &[&left, &tone(RATE, 2.0, 1000.0, -20.0, PI / 3.0)]);
    assert_near(m.correlation, 0.5, 0.01);

    // противофаза
    let inverted: Vec<f32> = left.iter().map(|v| -v).collect();
    assert_near(measure(RATE, &[&left, &inverted]).correlation, -1.0, 1e-9);
}

#[test]
fn the_spread_of_levels_tells_loud_seconds_from_quiet_ones() {
    let s = join(&[
        &tone(RATE, 5.0, 1000.0, -20.0, 0.0),
        &tone(RATE, 5.0, 1000.0, -32.0, 0.0),
        // секунды без сигнала (тише −50 дБFS) в разброс не идут
        &noise(4, RATE, 3.0, -60.0),
    ]);
    let m = measure(RATE, &[&s]);
    assert_eq!(m.segment_rms_db.len(), 13);
    assert_near(m.rms_spread(), 12.0, 0.1);
}

#[test]
fn very_short_sound_is_measured_as_far_as_it_goes() {
    // короче блока громкости (400 мс): громкости нет, остальное есть
    let s = tone(RATE, 0.3, 1000.0, -6.0, 0.0);
    let m = measure(RATE, &[&s, &s]);
    assert_eq!(m.lufs_integrated, f64::NEG_INFINITY);
    assert_near(m.sample_peak_db, -6.0, 0.05);
    assert_near(m.duration(), 0.3, 1e-9);

    // длина не кратна окну, по которому ищется тишина (10 мс): звук идёт до самого конца
    let m = measure(RATE, &[&tone(RATE, 0.505, 1000.0, -6.0, 0.0)]);
    assert_eq!((m.leading_silence, m.trailing_silence), (0.0, 0.0));

    // ничего
    let m = Meter::new(RATE, 2).finish();
    assert_eq!((m.frames, m.clicks, m.clipped_samples), (0, 0, 0));
    assert_eq!(m.sample_peak_db, f64::NEG_INFINITY);
    assert_eq!((m.leading_silence, m.trailing_silence), (0.0, 0.0));
    assert_eq!(m.dc_offset, [0.0, 0.0]);
    assert!(m.segment_rms_db.is_empty() && m.click_times.is_empty());
}

/// «Речь»: шум, сглаженный до голосовой окраски, громкость ходит слогами, между фразами паузы.
fn speech(seed: u32, seconds: f64, db: f64) -> Vec<f32> {
    let mut x = noise(seed, RATE, seconds, db);
    let mut y = 0.0f32;
    for v in x.iter_mut() {
        y += 0.15 * (*v - y);
        *v = y * 3.0;
    }
    for (n, v) in x.iter_mut().enumerate() {
        let t = n as f64 / RATE as f64;
        let syllable = 0.5 + 0.5 * (2.0 * PI * 3.1 * t).sin();
        let phrase = if (2.0 * PI * 0.23 * t).sin() > -0.3 {
            1.0
        } else {
            0.003
        };
        *v *= (syllable * phrase) as f32;
    }
    x
}

/// Гул сети с призвуками: шесть гармоник, каждая тише предыдущей, общий уровень `db` дБFS.
fn hum(seconds: f64, base: f64, db: f64) -> Vec<f32> {
    let relative = [1.0, 0.5, 0.316, 0.2, 0.126, 0.079];
    let scale = 10f64.powf(db / 20.0) / relative.iter().map(|r| r * r / 2.0).sum::<f64>().sqrt();
    (0..(seconds * RATE as f64).round() as usize)
        .map(|n| {
            let t = n as f64 / RATE as f64;
            let wave: f64 = (0..6)
                .map(|k| relative[k] * (2.0 * PI * base * (k + 1) as f64 * t).sin())
                .sum();
            (scale * wave) as f32
        })
        .collect()
}

/// Свист: синус `freq`, который с `at` нарастает и через `len` секунд обрывается.
fn whistle(seconds: f64, at: f64, len: f64, freq: f64, peak_db: f64) -> Vec<f32> {
    let amp = 10f64.powf(peak_db / 20.0);
    let mut out = silence(RATE, seconds);
    let from = (at * RATE as f64).round() as usize;
    let count = (len * RATE as f64).round() as usize;
    for i in 0..count.min(out.len().saturating_sub(from)) {
        let swell = (i as f64 / (0.6 * count as f64)).min(1.0);
        out[from + i] = (amp * swell * (2.0 * PI * freq * i as f64 / RATE as f64).sin()) as f32;
    }
    out
}

/// Сумма звуков одинаковой длины.
fn mix(parts: &[&[f32]]) -> Vec<f32> {
    (0..parts[0].len())
        .map(|n| parts.iter().map(|p| p[n]).sum())
        .collect()
}

#[test]
fn the_hum_of_the_mains_is_heard_in_the_pauses() {
    let talk = speech(31, 20.0, -20.0);
    let floor = noise(32, RATE, 20.0, -62.0);
    let fifty = measure(RATE, &[&mix(&[&talk, &hum(20.0, 50.0, -45.0), &floor])]);
    // в паузах звучит только гул: его уровень там и есть уровень гула
    assert_eq!(fifty.hum_hz, 50);
    assert_near(fifty.hum_db, -45.0, 1.0);
    let sixty = measure(RATE, &[&mix(&[&talk, &hum(20.0, 60.0, -38.0), &floor])]);
    assert_eq!(sixty.hum_hz, 60);
    assert_near(sixty.hum_db, -38.0, 1.0);
    // без гула в паузах один шум: на частотах гула его почти нет
    let clean = measure(RATE, &[&mix(&[&talk, &floor])]);
    assert!(clean.hum_db < -80.0, "{}", clean.hum_db);
    // в тишине гула нет совсем
    assert_eq!(measure(RATE, &[&silence(RATE, 3.0)]).hum_db, f64::NEG_INFINITY);
}

#[test]
fn a_whistle_standing_on_one_frequency_is_a_ring() {
    let music = mix(&[&speech(41, 12.0, -24.0), &noise(42, RATE, 12.0, -55.0)]);
    let first = whistle(12.0, 4.2, 0.7, 2870.0, -28.0);
    let second = whistle(12.0, 5.1, 0.9, 4130.0, -30.0);
    let m = measure(RATE, &[&mix(&[&music, &first, &second])]);
    assert_eq!(m.ring_count, 2, "{:?}", m.rings);
    let [a, b] = [m.rings[0], m.rings[1]];
    assert_near(a.hz, 2870.0, 2.0);
    assert_near(b.hz, 4130.0, 2.0);
    // звон замечен вскоре после начала свиста и тянется почти всю его длину
    assert_near(a.at, 4.3, 0.15);
    assert_near(b.at, 5.3, 0.15);
    assert!(a.dur > 0.5 && b.dur > 0.6, "{a:?} {b:?}");
    // уровень звона — по самому громкому окну; громче тот, что громче свистит
    assert!(a.db > b.db && a.db > -34.0 && a.db < -28.0, "{a:?} {b:?}");
    assert_eq!(m.ring_db, a.db);

    // короткий свист звоном не считается, нота с гармониками тоже, а без свиста звона нет
    let short = measure(RATE, &[&mix(&[&music, &whistle(12.0, 4.2, 0.1, 2870.0, -28.0)])]);
    let note = mix(&[
        &whistle(12.0, 3.0, 2.0, 440.0, -24.0),
        &whistle(12.0, 3.0, 2.0, 880.0, -30.0),
        &whistle(12.0, 3.0, 2.0, 1320.0, -34.0),
    ]);
    let played = measure(RATE, &[&mix(&[&music, &note])]);
    let plain = measure(RATE, &[&music]);
    for m in [&short, &played, &plain] {
        assert_eq!((m.ring_count, m.ring_db), (0, f64::NEG_INFINITY), "{:?}", m.rings);
        assert!(m.rings.is_empty());
    }
}

/// Тон, который с `at` секунды `len` секунд плавно идёт от `from` до `to` Гц, сразу на полной
/// громкости. При `from == to` — ровный свист.
fn glide(seconds: f64, at: f64, len: f64, from: f64, to: f64, peak_db: f64) -> Vec<f32> {
    let amp = 10f64.powf(peak_db / 20.0);
    let mut out = silence(RATE, seconds);
    let first = (at * RATE as f64).round() as usize;
    let count = (len * RATE as f64).round() as usize;
    let mut phase = 0.0;
    for i in 0..count.min(out.len().saturating_sub(first)) {
        phase += 2.0 * PI * (from + (to - from) * i as f64 / count as f64) / RATE as f64;
        out[first + i] = (amp * phase.sin()) as f32;
    }
    out
}

#[test]
fn a_ring_starts_with_its_whistle_and_a_gliding_tone_is_no_ring() {
    let bed = noise(51, RATE, 8.0, -60.0);
    // свист сразу на полную громкость: звон начинается с первого окна, целиком лежащего в свисте
    let abrupt = measure(
        RATE,
        &[&mix(&[&bed, &glide(8.0, 3.0, 1.0, 2500.0, 2500.0, -20.0)])],
    );
    assert_eq!(abrupt.ring_count, 1, "{:?}", abrupt.rings);
    assert_near(abrupt.rings[0].at, 3.0, 0.03);
    assert_near(abrupt.rings[0].hz, 2500.0, 1.0);

    // второй свист громче первого: уровень звона в файле — по самому громкому
    let two = measure(
        RATE,
        &[&mix(&[
            &bed,
            &glide(8.0, 1.0, 1.0, 1500.0, 1500.0, -30.0),
            &glide(8.0, 4.0, 1.0, 2500.0, 2500.0, -20.0),
        ])],
    );
    assert_eq!(two.ring_count, 2, "{:?}", two.rings);
    assert!(two.rings[1].db > two.rings[0].db + 5.0, "{:?}", two.rings);
    assert_eq!(two.ring_db, two.rings[1].db);

    // тон, который плывёт по частоте (голос, сирена), не звон, даже если плывёт ровно
    for speed in [50.0, 100.0, 200.0, 300.0] {
        let sliding = glide(8.0, 3.0, 1.5, 2000.0, 2000.0 + speed * 1.5, -28.0);
        let m = measure(RATE, &[&mix(&[&bed, &sliding])]);
        assert_eq!(m.ring_count, 0, "{speed} Гц в секунду: {:?}", m.rings);
    }
}

#[test]
fn the_speech_band_is_the_share_of_one_to_four_kilohertz() {
    // тон посреди полосы почти весь в ней; на краях фильтры полосы срезают по 3 дБ
    let inside = measure(RATE, &[&tone(RATE, 3.0, 2000.0, -20.0, 0.0)]);
    assert_near(inside.speech_band_db, -1.0, 0.1);
    let edge = measure(RATE, &[&tone(RATE, 3.0, 1000.0, -20.0, 0.0)]);
    assert_near(edge.speech_band_db, -6.0, 0.3);
    // низ и самый верх в полосу не попадают
    let outside = measure(
        RATE,
        &[
            &tone(RATE, 3.0, 200.0, -20.0, 0.0),
            &tone(RATE, 3.0, 8000.0, -20.0, 0.0),
        ],
    );
    assert!(outside.speech_band_db < -28.0, "{}", outside.speech_band_db);
    // доля не зависит от громкости
    let louder = measure(RATE, &[&tone(RATE, 3.0, 2000.0, -6.0, 0.0)]);
    assert_near(louder.speech_band_db, inside.speech_band_db, 1e-6);
    assert_eq!(
        measure(RATE, &[&silence(RATE, 1.0)]).speech_band_db,
        f64::NEG_INFINITY
    );
}

#[test]
fn the_result_does_not_depend_on_how_the_sound_is_fed() {
    let left = join(&[
        &silence(RATE, 0.4),
        &broken_tone(2.3, 190.0, -12.0, 0.15, &[40_000, 96_000]),
        &noise(9, RATE, 0.9, -30.0),
    ]);
    let right = noise(10, RATE, 3.6, -24.0);
    let whole = measure(RATE, &[&left, &right]);
    assert!(whole.clicks > 0 && whole.leading_silence == 0.0);

    let stream = interleave(&[&left, &right]);
    for sizes in [[2usize, 14, 9602], [96_002, 2, 2], [33_334, 20_000, 2]] {
        let mut meter = Meter::new(RATE, 2);
        let mut rest = &stream[..];
        let mut turn = 0;
        while !rest.is_empty() {
            let take = sizes[turn % sizes.len()].min(rest.len());
            meter.push(&rest[..take]);
            rest = &rest[take..];
            turn += 1;
        }
        assert_eq!(meter.finish(), whole, "куски {sizes:?}");
    }
}

#[test]
fn a_file_measures_the_same_as_its_samples() {
    let dir = scratch("measure");
    let left = join(&[
        &silence(RATE, 0.5),
        &tone(RATE, 2.0, 440.0, -12.0, 0.0),
        &silence(RATE, 0.25),
    ]);
    let right = noise(21, RATE, 2.75, -26.0);
    let stream = interleave(&[&left, &right]);
    let (progress, cancel) = (AtomicU32::new(0), AtomicBool::new(false));

    // 32 бита с плавающей точкой хранят сэмплы как есть: измерение файла и сэмплов совпадает
    let path = dir.join("float.wav");
    write_wav(&path, RATE, 2, SampleFormat::Float32, &stream);
    let file = WavFile::open(&path).unwrap();
    let from_file = measure_file(&file, &progress, &cancel).unwrap().unwrap();
    assert_eq!(from_file, measure(RATE, &[&left, &right]));
    assert_eq!(progress.load(Relaxed), 1000);
    assert_near(from_file.leading_silence, 0.0, 1e-9);
    // 2,75 секунды: последняя секунда неполная, но посчитана
    assert_eq!(from_file.segment_rms_db.len(), 3);

    // 24 и 16 бит округляют сэмплы: измеряется то, что на самом деле лежит в файле
    for (name, format, tolerance) in [
        ("pcm24.wav", SampleFormat::Pcm24, 1e-4),
        ("pcm16.wav", SampleFormat::Pcm16, 0.02),
    ] {
        let path = dir.join(name);
        write_wav(&path, RATE, 2, format, &stream);
        let file = WavFile::open(&path).unwrap();
        let mut stored = vec![0.0f32; stream.len()];
        file.read(0, &mut stored, &mut Vec::new()).unwrap();
        let mut meter = Meter::new(RATE, 2);
        meter.push(&stored);
        let m = measure_file(&file, &progress, &cancel).unwrap().unwrap();
        assert_eq!(m, meter.finish(), "{name}");
        assert_near(m.lufs_integrated, from_file.lufs_integrated, tolerance);
        assert_near(m.true_peak_db, from_file.true_peak_db, tolerance);
    }

    // измерение можно прервать
    cancel.store(true, Relaxed);
    assert_eq!(measure_file(&file, &progress, &cancel).unwrap(), None);
}
