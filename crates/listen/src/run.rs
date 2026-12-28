//! Вся запись от начала до конца.
//!
//! Сначала читается громкость и выбираются места, по которым запись режется на куски для слов.
//! Потом запись делится на отрезки по минуте, и свободные потоки разбирают их по очереди: отрезок
//! читается с диска один раз, по нему считаются вид звука, голоса и слова. В памяти держатся только
//! те минуты, которые слушают сейчас.

use crate::ears::Listen;
use crate::levels::Levels;
use crate::sound::{Sound, RATE};
use mixpilot_assistant::hearing::{
    Hearing, Sounds, Voice, Word, SOUND_STEP, SOUND_WINDOW, VOICE_STEP, VOICE_WINDOW,
};
use std::io;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::channel;

/// Длина отрезка, который один поток слушает за раз, с.
const BLOCK: f64 = 60.0;
/// Короче этого остаток в конце записи уже не окно, с.
const LEAST_WINDOW: f64 = 1.0;
/// Перед моделями тихий звук поднимается до такой громкости (среднеквадратичной)…
const LOUDNESS: f32 = 0.1;
/// …но не больше чем во столько раз: тишина не должна становиться шумом.
const GAIN_MAX: f32 = 30.0;
/// Тише этого (среднеквадратично) голоса не разобрать.
const VOICE_LEAST: f32 = 2e-3;

/// Ход работы.
#[derive(Debug, Clone, PartialEq)]
pub enum Progress {
    /// Читается громкость: доля прочитанного от 0 до 1.
    Levels(f64),
    /// Столько секунд записи послушано всего, и слова, которые стали известны: всё, что идёт
    /// подряд с начала записи и ещё не показано.
    Heard { seconds: f64, words: Vec<Word> },
}

/// Что услышано в одном отрезке.
struct Block {
    sounds: Vec<Sounds>,
    voices: Vec<Option<Voice>>,
    words: Vec<Word>,
}

/// Послушать запись. Работа делится на `workers` потоков. `tell` получает ход.
pub fn listen(
    sound: &Sound,
    ears: &dyn Listen,
    workers: usize,
    mut tell: impl FnMut(Progress),
) -> io::Result<Hearing> {
    let seconds = sound.seconds();
    let levels = Levels::read(sound, |done| tell(Progress::Levels(done)))?;
    let cuts = levels.cuts();
    let count = (seconds / BLOCK).ceil() as usize;
    let mut blocks: Vec<Option<Block>> = (0..count).map(|_| None).collect();
    let next = AtomicUsize::new(0);
    let (sender, done) = channel();
    std::thread::scope(|scope| {
        for _ in 0..workers.clamp(1, count.max(1)) {
            let (sender, next, cuts) = (sender.clone(), &next, &cuts);
            scope.spawn(move || loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                if index >= count {
                    return;
                }
                let block = listen_block(sound, ears, cuts, seconds, index);
                let failed = block.is_err();
                if sender.send((index, block)).is_err() || failed {
                    // остальным слушать тоже незачем
                    next.store(count, Ordering::Relaxed);
                    return;
                }
            });
        }
        drop(sender);
        let (mut heard, mut shown) = (0.0, 0);
        for (index, block) in done {
            blocks[index] = Some(block?);
            heard += BLOCK.min(seconds - index as f64 * BLOCK);
            let mut words = Vec::new();
            while let Some(Some(block)) = blocks.get(shown) {
                words.extend(block.words.iter().cloned());
                shown += 1;
            }
            tell(Progress::Heard {
                seconds: heard,
                words,
            });
        }
        Ok::<_, io::Error>(())
    })?;
    let mut hearing = Hearing {
        seconds,
        levels: levels.decibels(),
        ..Hearing::default()
    };
    for block in blocks.into_iter().flatten() {
        hearing.sounds.extend(block.sounds);
        hearing.voices.extend(block.voices);
        hearing.words.extend(block.words);
    }
    Ok(hearing)
}

/// Начала окон с шагом `step`, которые приходятся на отрезок от `from` до `to`.
fn starts(from: f64, to: f64, step: f64, seconds: f64) -> impl Iterator<Item = f64> {
    let first = (from / step).ceil() as u64;
    (first..)
        .map(move |n| n as f64 * step)
        .take_while(move |&at| at < to && (at == 0.0 || at + LEAST_WINDOW <= seconds))
}

fn listen_block(
    sound: &Sound,
    ears: &dyn Listen,
    cuts: &[(f64, f64)],
    seconds: f64,
    index: usize,
) -> io::Result<Block> {
    let from = index as f64 * BLOCK;
    let to = (from + BLOCK).min(seconds);
    let pieces: Vec<(f64, f64)> = cuts
        .iter()
        .copied()
        .filter(|(start, _)| (from..to).contains(start))
        .collect();
    // последние окна и кусок отрезка заходят за его конец
    let end = pieces
        .iter()
        .map(|(_, end)| *end)
        .fold(to + SOUND_WINDOW.max(VOICE_WINDOW), f64::max)
        .min(seconds);
    let data = sound.listen(from, end)?;
    let part = |a: f64, b: f64| {
        let at = |t: f64| (((t - from) * f64::from(RATE)).round() as usize).min(data.len());
        &data[at(a)..at(b)]
    };
    let sounds: Vec<Sounds> = starts(from, to, SOUND_STEP, seconds)
        .map(|at| ears.sounds(&louder(part(at, at + SOUND_WINDOW))))
        .collect();
    let voices = starts(from, to, VOICE_STEP, seconds)
        .map(|at| {
            let piece = part(at, at + VOICE_WINDOW);
            // окно вида звука, середина которого ближе всего к середине окна голоса
            let middle = at + VOICE_WINDOW / 2.0 - from;
            let near = ((middle - SOUND_WINDOW / 2.0) / SOUND_STEP).round().max(0.0) as usize;
            let spoken = sounds
                .get(near.min(sounds.len().saturating_sub(1)))
                .is_some_and(|heard| heard.speech > heard.music);
            (spoken && loudness(piece) >= VOICE_LEAST)
                .then(|| ears.voice(&louder(piece)))
                .flatten()
        })
        .collect();
    let mut words = Vec::new();
    for (start, end) in pieces {
        for mut word in ears.words(&louder(part(start, end))) {
            word.from = (word.from + start).min(end);
            word.to = (word.to + start).min(end);
            words.push(word);
        }
    }
    Ok(Block {
        sounds,
        voices,
        words,
    })
}

fn loudness(sound: &[f32]) -> f32 {
    let sum: f64 = sound.iter().map(|x| f64::from(*x) * f64::from(*x)).sum();
    (sum / sound.len().max(1) as f64).sqrt() as f32
}

/// Привести кусок к одной громкости: модели учились на обычной речи, а не на тихой записи зала.
fn louder(sound: &[f32]) -> Vec<f32> {
    let gain = (LOUDNESS / loudness(sound).max(1e-4)).min(GAIN_MAX);
    sound.iter().map(|x| x * gain).collect()
}
