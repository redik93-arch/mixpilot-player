//! Волна записи: слои, отрезки и построение по файлу.

mod common;

use common::{noise, scratch, write_wav};
use mixpilot_editor_audio::peaks::BASE;
use mixpilot_editor_audio::{MinMax, Peaks, SampleFormat, WavFile};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

/// Наименьший и наибольший сэмпл канала на кадрах от `from` до `to`, посчитанные в лоб.
fn brute(samples: &[f32], channels: usize, channel: usize, from: usize, to: usize) -> MinMax {
    let mut result = MinMax::EMPTY;
    for frame in from..to.min(samples.len() / channels) {
        result.add(samples[frame * channels + channel]);
    }
    result
}

#[test]
fn a_range_covers_every_sample_in_it_and_nothing_far_away() {
    let frames = 300_000usize;
    let samples = noise(21, frames * 2, 24);
    let peaks = Peaks::from_samples(2, &samples);
    assert_eq!((peaks.channels(), peaks.frames()), (2, frames as u64));
    let base = BASE as usize;
    for (from, to) in [
        (0usize, 256usize),
        (0, 300_000),
        (1000, 1300),
        (255, 257),
        (65_536, 131_072),
        (100_000, 250_000),
        (299_990, 300_000),
        (123_456, 123_457),
    ] {
        for channel in 0..2 {
            let got = peaks.range(channel, from as u64, to as u64);
            let exact = brute(&samples, 2, channel, from, to);
            // всё, что есть на отрезке, в ответ попало
            assert!(
                got.min <= exact.min && got.max >= exact.max,
                "{from}..{to}: {got:?} и {exact:?}"
            );
            // а лишнего не больше, чем на две ячейки самого грубого подходящего слоя с каждой стороны
            let span = to - from;
            let mut bin = base;
            while bin * 4 * 2 <= span {
                bin *= 4;
            }
            let wide = brute(&samples, 2, channel, from.saturating_sub(bin), to + bin);
            assert!(
                got.min >= wide.min && got.max <= wide.max,
                "{from}..{to}: {got:?} шире {wide:?}"
            );
        }
    }
}

#[test]
fn a_range_aligned_to_cells_is_exact() {
    let samples = noise(8, 100_000, 24);
    let peaks = Peaks::from_samples(1, &samples);
    for (from, to) in [
        (0usize, 256usize),
        (256, 512),
        (1024, 4096),
        (0, 65_536),
        (25_600, 51_200),
    ] {
        assert_eq!(
            peaks.range(0, from as u64, to as u64),
            brute(&samples, 1, 0, from, to),
            "{from}..{to}"
        );
    }
}

#[test]
fn outside_the_recording_the_answer_is_empty() {
    let samples = noise(2, 1000, 24);
    let peaks = Peaks::from_samples(1, &samples);
    assert!(peaks.range(0, 1000, 2000).is_empty());
    assert!(peaks.range(0, 500, 500).is_empty());
    assert!(peaks.range(0, 600, 500).is_empty());
    assert!(peaks.range(1, 0, 500).is_empty());
    // отрезок, который вылезает за конец, обрезается по концу
    assert_eq!(peaks.range(0, 768, 5000), brute(&samples, 1, 0, 768, 1000));
    assert!(Peaks::from_samples(1, &[]).range(0, 0, 10).is_empty());
}

#[test]
fn channels_are_kept_apart() {
    let mut samples = Vec::new();
    for n in 0..5000 {
        samples.push(0.5 + (n % 7) as f32 * 0.01);
        samples.push(-0.25);
    }
    let peaks = Peaks::from_samples(2, &samples);
    let (l, r) = (peaks.range(0, 0, 5000), peaks.range(1, 0, 5000));
    assert_eq!((l.min, l.max), (0.5, 0.56));
    assert_eq!((r.min, r.max), (-0.25, -0.25));
}

#[test]
fn built_from_a_file_it_matches_the_samples() {
    let dir = scratch("peaks-file");
    // длина не кратна ни ячейке, ни куску чтения
    let frames = 150_001usize;
    let samples = noise(33, frames * 2, 24);
    let path = dir.join("a.wav");
    write_wav(&path, 48_000, 2, SampleFormat::Pcm24, &samples);
    let file = WavFile::open(&path).unwrap();
    let progress = AtomicU32::new(0);
    let peaks = Peaks::build(&file, &progress, &AtomicBool::new(false))
        .unwrap()
        .unwrap();
    assert_eq!(progress.load(Relaxed), 1000);
    assert_eq!(peaks.frames(), frames as u64);
    let memory = Peaks::from_samples(2, &samples);
    for (from, to) in [
        (0u64, 150_001u64),
        (0, 256),
        (149_760, 150_001),
        (70_000, 70_400),
        (10_000, 140_000),
    ] {
        for channel in 0..2 {
            assert_eq!(
                peaks.range(channel, from, to),
                memory.range(channel, from, to),
                "{from}..{to}"
            );
        }
    }
    // на час стерео волна занимает считаные мегабайты: здесь три секунды
    assert!(peaks.memory() < 20_000, "{} байт", peaks.memory());
}

#[test]
fn a_wave_grown_by_pieces_is_the_same_as_a_wave_built_at_once() {
    for channels in [1usize, 2, 3] {
        let frames = 90_001usize;
        let samples = noise(5, frames * channels, 24);
        let mut grown = Peaks::empty(channels);
        assert_eq!((grown.channels(), grown.frames()), (channels, 0));
        // куски, какими их присылает карта: ровно ячейка, меньше, больше, несколько ячеек сразу
        let (mut at, mut turn) = (0usize, 0usize);
        while at < frames {
            let piece = [480, 256, 1, 255, 0, 1024, 2000, 37][turn % 8].min(frames - at);
            grown.push(&samples[at * channels..(at + piece) * channels]);
            at += piece;
            turn += 1;
            if turn % 40 == 0 {
                // и по дороге волна всегда такая же, как у того, что уже пришло
                let now = Peaks::from_samples(channels, &samples[..at * channels]);
                assert_eq!(grown.memory(), now.memory(), "{at}");
                let last = channels - 1;
                assert_eq!(grown.range(last, 0, at as u64), now.range(last, 0, at as u64));
            }
        }
        let whole = Peaks::from_samples(channels, &samples);
        assert_eq!((grown.frames(), grown.memory()), (whole.frames(), whole.memory()));
        for (from, to) in [
            (0u64, 90_001u64),
            (0, 256),
            (89_600, 90_001),
            (89_999, 90_001),
            (10_000, 80_000),
            (4096, 8192),
        ] {
            for channel in 0..channels {
                assert_eq!(
                    grown.range(channel, from, to),
                    whole.range(channel, from, to),
                    "{from}..{to}"
                );
            }
        }
    }
}

#[test]
fn building_can_be_cancelled() {
    let dir = scratch("peaks-cancel");
    let path = dir.join("a.wav");
    write_wav(&path, 48_000, 1, SampleFormat::Pcm16, &noise(4, 200_000, 16));
    let file = WavFile::open(&path).unwrap();
    let built = Peaks::build(&file, &AtomicU32::new(0), &AtomicBool::new(true)).unwrap();
    assert!(built.is_none());
}
