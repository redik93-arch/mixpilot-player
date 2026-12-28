//! Карта записи: что звучит в каждый момент и строки, которые читает ИИ.
//!
//! Услышанное лежит по файлам записи, а работать надо с лентой: запись могла прийти несколькими
//! файлами рекордера, её могли подвинуть или уже немного порезать. Поэтому карта составляется из
//! кусков ленты, и всё время в ней — время ленты.

use crate::hearing::{
    Hearing, Sounds, Voice, Word, LEVEL_FLOOR, LEVEL_STEP, SOUND_STEP, SOUND_WINDOW, VOICE_STEP, VOICE_WINDOW,
};
use crate::voices;
use std::fmt::Write as _;
use std::ops::Range;

/// Вид звука определяется на каждые полсекунды.
pub const STEP: f64 = 0.5;
/// Значений громкости в одном шаге.
const LEVELS_IN_STEP: usize = 5;
/// Настолько громче самых тихих мест записи ещё тишина, дБ.
const SILENCE_ABOVE_FLOOR: f32 = 4.0;
/// Самые тихие места: столько процентов записи.
const FLOOR_PERCENT: f64 = 3.0;
/// Цифровая тишина: запись не шла или вырезана. По ней не судят, где у зала шум.
const DIGITAL_SILENCE: f32 = -95.0;
/// С такой уверенностью слуха музыка считается пением.
const SUNG: f32 = 0.12;
/// Пауза между словами, на которой строка кончается, с.
const LINE_GAP: f64 = 1.6;
/// Строка не длиннее, с.
const LINE_MAX: f64 = 28.0;
/// После стольких секунд строка кончается вместе с предложением.
const LINE_SENTENCE: f64 = 12.0;
/// Меньше слов в музыке — это послышалось.
const LEAST_WORDS: usize = 3;
/// Слово, вокруг которого столько секунд нет других, в музыке тоже послышалось.
const ALONE: f64 = 2.0;

/// Что звучит.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sound {
    Silence,
    Speech,
    Singing,
    Music,
}

impl Sound {
    pub fn name(self) -> &'static str {
        match self {
            Sound::Silence => "тишина",
            Sound::Speech => "речь",
            Sound::Singing => "пение",
            Sound::Music => "музыка",
        }
    }

    /// Поют или играют.
    pub fn is_music(self) -> bool {
        matches!(self, Sound::Singing | Sound::Music)
    }

    /// Участок короче стольких шагов достаётся соседу: слух на границах дрожит.
    fn least(self) -> usize {
        match self {
            Sound::Silence => 4,
            Sound::Speech | Sound::Music => 10,
            Sound::Singing => 16,
        }
    }
}

/// Кусок записи на ленте.
#[derive(Debug, Clone, Copy)]
pub struct Part<'a> {
    pub hearing: &'a Hearing,
    /// Где кусок начинается на ленте, с.
    pub at: f64,
    /// С какого места записи он взят, с.
    pub offset: f64,
    /// Длина, с.
    pub len: f64,
}

impl Part<'_> {
    fn end(&self) -> f64 {
        self.at + self.len
    }
}

/// Участок одного вида звука.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Run {
    pub from: f64,
    pub to: f64,
    pub sound: Sound,
}

/// Строка, которую читает ИИ.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub from: f64,
    pub to: f64,
    pub sound: Sound,
    /// Обычная громкость участка, дБFS.
    pub level: f32,
    /// Чей голос, если говорят: голоса пронумерованы с единицы по порядку появления.
    pub voice: Option<usize>,
    /// Слова строки: места в [`Map::words`].
    pub words: Range<usize>,
}

/// Окно голоса на ленте.
#[derive(Debug, Clone)]
pub(crate) struct Heard<'a> {
    /// Середина окна, с.
    pub at: f64,
    pub voice: &'a Voice,
}

/// Карта записи.
#[derive(Debug, Clone, Default)]
pub struct Map {
    /// Громкость каждые [`LEVEL_STEP`] секунд, дБFS.
    levels: Vec<f32>,
    /// Уверенность слуха на каждый шаг.
    speech: Vec<f32>,
    music: Vec<f32>,
    singing: Vec<f32>,
    words: Vec<Word>,
    runs: Vec<Run>,
    lines: Vec<Line>,
}

impl Map {
    /// Составить карту из кусков ленты. Куски могут идти в любом порядке; где кусков нет, тишина.
    pub fn new(parts: &[Part]) -> Map {
        let end = parts.iter().map(Part::end).fold(0.0, f64::max);
        let steps = (end / STEP).ceil() as usize;
        let mut map = Map {
            levels: vec![LEVEL_FLOOR; steps * LEVELS_IN_STEP],
            speech: vec![0.0; steps],
            music: vec![0.0; steps],
            singing: vec![0.0; steps],
            ..Map::default()
        };
        let mut heard = Vec::new();
        for part in parts {
            map.add(part);
            heard.extend(voices_of(part));
        }
        map.words.sort_by(|a, b| a.from.total_cmp(&b.from));
        map.words = map.sure_words();
        heard.sort_by(|a, b| a.at.total_cmp(&b.at));
        map.runs = map.find_runs();
        map.lines = map.find_lines();
        voices::name(&mut map.lines, &heard);
        map
    }

    fn add(&mut self, part: &Part) {
        let hearing = part.hearing;
        for (n, level) in self.levels.iter_mut().enumerate() {
            let at = (n as f64 + 0.5) * LEVEL_STEP - part.at;
            if (0.0..part.len).contains(&at) {
                let place = ((at + part.offset) / LEVEL_STEP) as usize;
                *level = hearing.levels.get(place).copied().unwrap_or(LEVEL_FLOOR);
            }
        }
        let steady = steady(hearing);
        for n in 0..self.speech.len() {
            let at = (n as f64 + 0.5) * STEP - part.at;
            if (0.0..part.len).contains(&at) {
                let sounds = steady.get(((at + part.offset) / STEP) as usize);
                let sounds = sounds.copied().unwrap_or_default();
                self.speech[n] = sounds.speech;
                self.music[n] = sounds.music;
                self.singing[n] = sounds.singing;
            }
        }
        let shift = part.at - part.offset;
        self.words.extend(
            hearing
                .words
                .iter()
                .filter(|word| (part.offset..part.offset + part.len).contains(&word.from))
                .map(|word| Word {
                    from: word.from + shift,
                    to: (end_of(word) + shift).min(part.end()),
                    text: word.text.clone(),
                }),
        );
    }

    /// Слова без тех, что послышались в музыке: одинокое «угу» посреди вступления.
    fn sure_words(&self) -> Vec<Word> {
        let words = &self.words;
        let near = |a: &Word, b: &Word| (a.from - b.from).abs() < ALONE;
        let sure = words.iter().enumerate().filter(|(n, word)| {
            let (speech, music) = self.speech_and_music(word.from);
            let before = n.checked_sub(1).is_some_and(|before| near(&words[before], word));
            let after = words.get(n + 1).is_some_and(|after| near(after, word));
            before || after || music <= speech * 0.8
        });
        sure.map(|(_, word)| word.clone()).collect()
    }

    /// Сколько секунд записи на карте.
    pub fn seconds(&self) -> f64 {
        self.levels.len() as f64 * LEVEL_STEP
    }

    pub fn words(&self) -> &[Word] {
        &self.words
    }

    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    pub fn runs(&self) -> &[Run] {
        &self.runs
    }

    pub fn levels(&self) -> &[f32] {
        &self.levels
    }

    /// Уверенность слуха в этот момент: речь и музыка.
    pub fn speech_and_music(&self, at: f64) -> (f32, f32) {
        let last = self.speech.len().saturating_sub(1);
        let n = ((at / STEP).max(0.0) as usize).min(last);
        (
            self.speech.get(n).copied().unwrap_or(0.0),
            self.music.get(n).copied().unwrap_or(0.0),
        )
    }

    fn step_level(&self, step: usize) -> f32 {
        let from = step * LEVELS_IN_STEP;
        let part = &self.levels[from..(from + LEVELS_IN_STEP).min(self.levels.len())];
        part.iter().sum::<f32>() / part.len().max(1) as f32
    }

    fn find_runs(&self) -> Vec<Run> {
        let sounding: Vec<f32> = self
            .levels
            .iter()
            .copied()
            .filter(|level| *level > DIGITAL_SILENCE)
            .collect();
        let floor = percentile(&sounding, FLOOR_PERCENT).unwrap_or(LEVEL_FLOOR);
        let sounds: Vec<Sound> = (0..self.speech.len())
            .map(|n| {
                if self.step_level(n) < floor + SILENCE_ABOVE_FLOOR {
                    Sound::Silence
                } else if self.music[n] <= self.speech[n] {
                    Sound::Speech
                } else if self.singing[n] > SUNG {
                    Sound::Singing
                } else {
                    Sound::Music
                }
            })
            .collect();
        smooth(&sounds)
            .into_iter()
            .map(|(steps, sound)| Run {
                from: steps.start as f64 * STEP,
                to: steps.end as f64 * STEP,
                sound,
            })
            .collect()
    }

    fn find_lines(&self) -> Vec<Line> {
        let mut lines = Vec::new();
        for run in &self.runs {
            let first = self.words.partition_point(|word| word.from < run.from);
            let last = self.words.partition_point(|word| word.from < run.to);
            let steps = (run.from / STEP) as usize..(run.to / STEP) as usize;
            let mut levels: Vec<f32> = steps.map(|n| self.step_level(n)).collect();
            levels.sort_by(f32::total_cmp);
            let line = |from: f64, to: f64, words: Range<usize>| Line {
                from,
                to,
                sound: run.sound,
                level: levels.get(levels.len() / 2).copied().unwrap_or(LEVEL_FLOOR),
                voice: None,
                words,
            };
            let few = last - first < LEAST_WORDS && run.sound != Sound::Speech;
            if first == last || few {
                lines.push(line(run.from, run.to, first..first));
                continue;
            }
            let (mut from, mut start) = (run.from, first);
            for n in first + 1..last {
                let (word, before) = (&self.words[n], &self.words[n - 1]);
                let lasts = word.from - self.words[start].from;
                if word.from - before.to > LINE_GAP
                    || lasts > LINE_MAX
                    || lasts > LINE_SENTENCE && before.text.ends_with(['.', '?', '!'])
                {
                    lines.push(line(from, before.to, start..n));
                    (from, start) = (word.from, n);
                }
            }
            lines.push(line(from, run.to, start..last));
        }
        lines
    }

    /// Слова строки одной строкой.
    pub fn text(&self, line: &Line) -> String {
        let words: Vec<&str> = self.words[line.words.clone()]
            .iter()
            .map(|word| word.text.as_str())
            .collect();
        words.join(" ")
    }

    /// Строки, которые читает ИИ: номер, время, что звучит, громкость, чей голос, слова.
    pub fn read(&self, lines: Range<usize>) -> String {
        let mut text = String::new();
        let last = self.lines.len();
        for n in lines.start.min(last)..lines.end.min(last) {
            let line = &self.lines[n];
            let _ = write!(
                text,
                "{} {} {} {:.0}",
                n + 1,
                clock(line.from),
                line.sound.name(),
                line.level
            );
            if let Some(voice) = line.voice {
                let _ = write!(text, " г{voice}");
            }
            if !line.words.is_empty() {
                let _ = write!(text, ": {}", self.text(line));
            }
            text.push('\n');
        }
        text
    }
}

/// Часы записи: `мм:сс`, после первого часа — `ч:мм:сс`.
pub fn clock(seconds: f64) -> String {
    let seconds = seconds.max(0.0).round() as u64;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

/// Конец слова. Последнюю букву слух иногда ставит заметно позже, чем её сказали: дольше, чем
/// столько букв говорят, слово не тянется.
fn end_of(word: &Word) -> f64 {
    let letters = word.text.chars().count() as f64;
    if word.to - word.from > 0.12 * letters + 0.5 {
        word.from + 0.09 * letters + 0.1
    } else {
        word.to
    }
}

/// Уверенность слуха на каждые полсекунды записи: среднее по окнам, в которые этот шаг попал.
fn steady(hearing: &Hearing) -> Vec<Sounds> {
    let steps = (hearing.seconds / STEP).ceil() as usize;
    let mut sums = vec![(Sounds::default(), 0u32); steps];
    for (n, window) in hearing.sounds.iter().enumerate() {
        let from = (n as f64 * SOUND_STEP / STEP).round() as usize;
        let to = from + (SOUND_WINDOW / STEP) as usize;
        for (sum, count) in sums.iter_mut().take(to).skip(from) {
            sum.speech += window.speech;
            sum.music += window.music;
            sum.singing += window.singing;
            sum.clapping += window.clapping;
            *count += 1;
        }
    }
    sums.into_iter()
        .map(|(sum, count)| {
            let count = count.max(1) as f32;
            Sounds {
                speech: sum.speech / count,
                music: sum.music / count,
                singing: sum.singing / count,
                clapping: sum.clapping / count,
            }
        })
        .collect()
}

/// Окна голоса, которые попали в кусок целиком.
fn voices_of<'a>(part: &Part<'a>) -> Vec<Heard<'a>> {
    let voices = part.hearing.voices.iter().enumerate();
    voices
        .filter_map(|(n, voice)| {
            let from = n as f64 * VOICE_STEP;
            let inside = from >= part.offset && from + VOICE_WINDOW <= part.offset + part.len;
            let voice = voice.as_ref().filter(|_| inside)?;
            Some(Heard {
                at: from + VOICE_WINDOW / 2.0 - part.offset + part.at,
                voice,
            })
        })
        .collect()
}

/// Соединить одинаковые шаги в участки и отдать слишком короткие более длинному соседу.
fn smooth(sounds: &[Sound]) -> Vec<(Range<usize>, Sound)> {
    let mut runs: Vec<(Range<usize>, Sound)> = Vec::new();
    for (n, &sound) in sounds.iter().enumerate() {
        match runs.last_mut() {
            Some((steps, last)) if *last == sound => steps.end = n + 1,
            _ => runs.push((n..n + 1, sound)),
        }
    }
    while runs.len() > 1 {
        let Some(short) = runs.iter().position(|(steps, sound)| steps.len() < sound.least()) else {
            break;
        };
        let length = |n: Option<usize>| n.and_then(|n| runs.get(n)).map(|(steps, _)| steps.len());
        let left = length(short.checked_sub(1));
        let right = length(Some(short + 1));
        let into_left = match (left, right) {
            (Some(left), Some(right)) => left >= right,
            (left, _) => left.is_some(),
        };
        runs[short].1 = runs[if into_left { short - 1 } else { short + 1 }].1;
        // одинаковые соседи снова срослись
        let mut merged: Vec<(Range<usize>, Sound)> = Vec::with_capacity(runs.len());
        for (steps, sound) in runs.drain(..) {
            match merged.last_mut() {
                Some((last, same)) if *same == sound => last.end = steps.end,
                _ => merged.push((steps, sound)),
            }
        }
        runs = merged;
    }
    runs
}

/// Значение, ниже которого лежит столько процентов чисел.
pub(crate) fn percentile(values: &[f32], percent: f64) -> Option<f32> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f32::total_cmp);
    let place = (sorted.len() - 1) as f64 * percent / 100.0;
    let (low, share) = (place.floor() as usize, (place - place.floor()) as f32);
    let high = (low + 1).min(sorted.len() - 1);
    Some(sorted[low] + (sorted[high] - sorted[low]) * share)
}
