//! Спектрограмма записи: свист — яркая черта на своей частоте и на своём месте, строки идут
//! от низких частот к высоким, файл даёт то же, что звук в памяти.

mod common;

use common::{noise, scratch, sine, write_wav};
use mixpilot_editor_audio::spectrogram::{byte_db, ROWS};
use mixpilot_editor_audio::{SampleFormat, Spectrogram, WavFile};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

const RATE: u32 = 48_000;

/// Стерео: тихий шум все `seconds` секунд и свист `hz` с `from` по `to` секунду, в обоих каналах.
fn whistle(seconds: f64, hz: f64, from: f64, to: f64) -> Vec<f32> {
    let frames = (seconds * f64::from(RATE)) as usize;
    let hiss = noise(7, frames, 24);
    let tone = sine(RATE, hz, frames, 0.04);
    let (a, b) = ((from * f64::from(RATE)) as usize, (to * f64::from(RATE)) as usize);
    (0..frames)
        .flat_map(|i| {
            // шум около −60 дБFS, свист −28 дБ
            let v = hiss[i] * 0.004 + if (a..b).contains(&i) { tone[i] } else { 0.0 };
            [v, v]
        })
        .collect()
}

/// Самая громкая строка столбца и её уровень.
fn loudest(spectrum: &Spectrogram, column: usize) -> (usize, f32) {
    (0..ROWS)
        .map(|row| (row, spectrum.level_db(column, row)))
        .fold(
            (0, f32::NEG_INFINITY),
            |best, now| if now.1 > best.1 { now } else { best },
        )
}

fn column_at(spectrum: &Spectrogram, seconds: f64) -> usize {
    spectrum.column_of((seconds * f64::from(RATE)) as u64)
}

#[test]
fn a_whistle_is_a_bright_line_on_its_frequency() {
    let spectrum = Spectrogram::from_samples(RATE, 2, &whistle(3.0, 2500.0, 1.0, 2.0));
    let row = spectrum.row_of(2500.0);
    for seconds in [1.1, 1.5, 1.9] {
        let (top, db) = loudest(&spectrum, column_at(&spectrum, seconds));
        assert_eq!(top, row, "на {seconds} с");
        // синус амплитуды 0,04 — это −28 дБ от полной шкалы
        assert!((db + 28.0).abs() < 1.6, "на {seconds} с: {db} дБ");
    }
    // до свиста и после него на этой частоте только шум
    for seconds in [0.5, 2.5] {
        let db = spectrum.level_db(column_at(&spectrum, seconds), row);
        assert!(db < -70.0, "на {seconds} с: {db} дБ");
    }
    // черта начинается там, где начался свист: окно в 43 мс захватывает его чуть раньше
    let start = (0..spectrum.columns())
        .find(|c| spectrum.level_db(*c, row) > -40.0)
        .unwrap();
    let at = start as f64 * spectrum.hop() as f64 / f64::from(RATE);
    assert!((0.97..=1.0).contains(&at), "черта с {at} с");
}

#[test]
fn rows_go_from_low_to_high_on_a_log_scale() {
    let spectrum = Spectrogram::from_samples(RATE, 1, &sine(RATE, 100.0, RATE as usize, 0.5));
    assert_eq!(spectrum.freq_at(0.0), 40.0);
    assert!((spectrum.freq_at(1.0) - 16_000.0).abs() < 1e-6);
    // октава занимает одну и ту же высоту
    let octave = |hz: f64| spectrum.share_of(hz * 2.0) - spectrum.share_of(hz);
    assert!((octave(100.0) - octave(4000.0)).abs() < 1e-9);
    assert!((spectrum.share_of(spectrum.freq_at(0.37)) - 0.37).abs() < 1e-9);
    // низкий тон — внизу. Внизу строки уже полос спектра (23 Гц на 48 кГц), и у 100 Гц соседние
    // строки так же ярки, как своя
    let column = column_at(&spectrum, 0.5);
    let (top, db) = loudest(&spectrum, column);
    assert!(top < ROWS / 4 && (db + 6.0).abs() < 1.6, "строка {top}, {db} дБ");
    assert_eq!(spectrum.level_db(column, spectrum.row_of(100.0)), db);

    // у записи на 22 050 Гц верх — половина частоты дискретизации
    let low = Spectrogram::from_samples(22_050, 1, &sine(22_050, 1000.0, 22_050, 0.5));
    assert_eq!(low.high(), 11_025.0);
}

#[test]
fn silence_is_the_bottom_of_the_scale() {
    let spectrum = Spectrogram::from_samples(RATE, 2, &vec![0.0; RATE as usize]);
    assert!((0..spectrum.columns()).all(|c| spectrum.column(c).iter().all(|level| *level == 0)));
    assert_eq!(byte_db(0), -127.5);
}

#[test]
fn the_file_gives_what_the_samples_give() {
    let dir = scratch("spectrogram-file");
    let path = dir.join("свист.wav");
    let samples = whistle(2.5, 2470.0, 0.8, 1.6);
    write_wav(&path, RATE, 2, SampleFormat::Float32, &samples);
    let file = WavFile::open(&path).unwrap();
    let (progress, cancel) = (AtomicU32::new(0), AtomicBool::new(false));
    let built = Spectrogram::build(&file, &progress, &cancel).unwrap().unwrap();
    assert_eq!(progress.load(Relaxed), 1000);
    let memory = Spectrogram::from_samples(RATE, 2, &samples);
    assert_eq!(built.columns(), memory.columns());
    assert!((0..built.columns()).all(|c| built.column(c) == memory.column(c)));

    // отменённая спектрограмма не строится
    cancel.store(true, Relaxed);
    assert!(Spectrogram::build(&file, &progress, &cancel).unwrap().is_none());
}

/// Запись, которая начинается и обрывается на громком звуке: у краёв столбцы те же, что в
/// середине, без всплеска всех частот от обрыва.
#[test]
fn the_edges_of_a_loud_recording_are_not_a_splash() {
    let frames = (0.3 * f64::from(RATE)) as usize;
    // четверть периода отрезана: звук начинается сразу с вершины волны
    let tone = &sine(RATE, 440.0, frames + 27, 0.5)[27..];
    let spectrum = Spectrogram::from_samples(RATE, 1, tone);
    let high = spectrum.row_of(8000.0);
    let last = spectrum.columns() - 1;
    for column in [0, last / 2, last] {
        assert!(
            spectrum.level_db(column, high) < -90.0,
            "столбец {column}: на 8 кГц {} дБ",
            spectrum.level_db(column, high)
        );
        let (row, db) = loudest(&spectrum, column);
        assert_eq!(row, spectrum.row_of(440.0), "столбец {column}");
        assert!((db + 6.0).abs() < 1.6, "столбец {column}: {db} дБ");
    }
}
