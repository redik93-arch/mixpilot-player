//! Общие заготовки тестов звука: папка на диске, записи с известным содержимым, проект из них.
#![allow(dead_code)]

use mixpilot_editor_audio::{Mixer, SampleFormat, SourceBank, WavFile, WavWriter};
use mixpilot_editor_core::{Action, ItemId, Outcome, Project, Time, TrackId};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Пустая папка для одного теста.
pub fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("editor-audio")
        .join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

pub fn secs(s: f64) -> Time {
    Time::from_secs_f64(s)
}

/// Синус: `frames` сэмплов одного канала.
pub fn sine(rate: u32, freq: f64, frames: usize, amp: f64) -> Vec<f32> {
    (0..frames)
        .map(|n| (amp * (2.0 * std::f64::consts::PI * freq * n as f64 / rate as f64).sin()) as f32)
        .collect()
}

/// Шум с постоянным зерном. Значения лежат на сетке 24 бит (а при `bits = 16` — на сетке 16
/// бит), поэтому файл такой разрядности хранит их без округления.
pub fn noise(seed: u32, count: usize, bits: u32) -> Vec<f32> {
    let mut state = seed.max(1);
    let scale = (1u32 << (bits - 1)) as f32;
    (0..count)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            // от −0,5 до 0,5: запас до полной шкалы, чтобы суммы двух записей не выходили за неё
            let step = (state >> (32 - bits)) as i32 - (1 << (bits - 1));
            step as f32 / scale * 0.5
        })
        .map(|v| (v * scale).round() / scale)
        .collect()
}

/// Записать файл WAV с сэмплами `interleaved` (кадры подряд, по сэмплу на канал).
pub fn write_wav(path: &Path, rate: u32, channels: u16, format: SampleFormat, interleaved: &[f32]) {
    let mut writer = WavWriter::create(path, rate, channels, format).unwrap();
    writer.write(interleaved).unwrap();
    assert_eq!(
        writer.finish().unwrap(),
        (interleaved.len() / channels as usize) as u64
    );
}

/// Применить правку к проекту.
pub fn run(project: &mut Project, action: Action) -> Outcome {
    let (next, outcome) = project.applied(&action).unwrap();
    *project = next;
    outcome
}

/// Положить запись с диска на ленту: на дорожку `track` или на новую.
pub fn import(project: &mut Project, path: &Path, pos: Time, track: Option<TrackId>) -> (ItemId, TrackId) {
    let info = WavFile::open(path).unwrap().info();
    let outcome = run(
        project,
        Action::ImportFile {
            path: path.to_string_lossy().into_owned(),
            sample_rate: info.sample_rate,
            channels: info.channels,
            frames: info.frames,
            track,
            pos,
        },
    );
    (outcome.items[0], outcome.track.unwrap())
}

/// Открыть все записи проекта.
pub fn bank(project: &Project) -> SourceBank {
    let mut bank = SourceBank::default();
    for source in &project.sources {
        bank.insert(
            source.id,
            Arc::new(WavFile::open(Path::new(&source.path)).unwrap()),
        );
    }
    bank
}

/// Свести `frames` кадров начиная с кадра `start` за один проход.
pub fn mix(project: &Project, bank: &SourceBank, rate: u32, start: i64, frames: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; frames * 2];
    Mixer::new(rate).render(project, bank, start, &mut out);
    out
}

/// Свести то же самое кусками заданных размеров (последний размер повторяется до конца).
pub fn mix_in_blocks(
    project: &Project,
    bank: &SourceBank,
    rate: u32,
    start: i64,
    frames: usize,
    sizes: &[usize],
) -> Vec<f32> {
    let mut mixer = Mixer::new(rate);
    let mut out = vec![0.0f32; frames * 2];
    let (mut done, mut turn) = (0usize, 0usize);
    while done < frames {
        let size = sizes[turn.min(sizes.len() - 1)].min(frames - done);
        mixer.render(
            project,
            bank,
            start + done as i64,
            &mut out[done * 2..(done + size) * 2],
        );
        done += size;
        turn += 1;
    }
    out
}

/// Левый канал стерео.
pub fn left(stereo: &[f32]) -> Vec<f32> {
    stereo.chunks_exact(2).map(|f| f[0]).collect()
}

/// Правый канал стерео.
pub fn right(stereo: &[f32]) -> Vec<f32> {
    stereo.chunks_exact(2).map(|f| f[1]).collect()
}

/// Наибольший по модулю сэмпл.
pub fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0f32, |m, s| m.max(s.abs()))
}
