//! Чей голос в каждой строке.
//!
//! Имён слух не знает: он отличает один голос от другого. Строки с похожими голосами получают один
//! номер, и в расшифровке видно, где говорящий сменился.

use crate::hearing::Voice;
use crate::map::{Heard, Line, Sound};
use std::ops::Range;

/// Голоса похожи не меньше чем настолько — говорит один человек.
const SAME: f32 = 0.55;
/// Голос, который звучит меньше стольких секунд, номера не получает: по обрывку не узнать.
const LEAST: f64 = 8.0;

/// Строки одного голоса.
struct Group {
    /// Сумма окон голоса: направление суммы и есть голос.
    sum: Voice,
    lines: Vec<usize>,
}

/// Подписать строки, где говорят, номерами голосов: с единицы, по порядку появления.
pub(crate) fn name(lines: &mut [Line], heard: &[Heard]) {
    let groups = join(groups_of(lines, heard));
    let mut groups: Vec<Group> = groups
        .into_iter()
        .filter(|group| {
            let lasts: f64 = group.lines.iter().map(|&n| lines[n].to - lines[n].from).sum();
            lasts >= LEAST
        })
        .collect();
    groups.sort_by_key(|group| group.lines.iter().min().copied());
    for (n, group) in groups.iter().enumerate() {
        for &line in &group.lines {
            lines[line].voice = Some(n + 1);
        }
    }
}

/// Каждая строка с речью — сначала сама по себе.
fn groups_of(lines: &[Line], heard: &[Heard]) -> Vec<Group> {
    let spoken = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.sound == Sound::Speech);
    spoken
        .filter_map(|(n, line)| {
            let windows = &heard[windows(heard, line.from, line.to)];
            let sum = sum(windows.iter().map(|window| window.voice))?;
            Some(Group { sum, lines: vec![n] })
        })
        .collect()
}

/// Окна, середина которых попала в отрезок.
fn windows(heard: &[Heard], from: f64, to: f64) -> Range<usize> {
    heard.partition_point(|window| window.at < from)..heard.partition_point(|window| window.at < to)
}

fn sum<'a>(mut voices: impl Iterator<Item = &'a Voice>) -> Option<Voice> {
    let mut sum = unit(voices.next()?);
    for voice in voices {
        for (a, b) in sum.iter_mut().zip(unit(voice)) {
            *a += b;
        }
    }
    Some(sum)
}

fn unit(voice: &Voice) -> Voice {
    let length = voice.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
    voice.iter().map(|x| x / length).collect()
}

/// Соединять самые похожие, пока похожи.
fn join(mut groups: Vec<Group>) -> Vec<Group> {
    let mut likeness: Vec<Vec<f32>> = (0..groups.len())
        .map(|a| (0..a).map(|b| cosine(&groups[a].sum, &groups[b].sum)).collect())
        .collect();
    loop {
        let mut best = (SAME, None);
        for (a, row) in likeness.iter().enumerate() {
            for (b, &alike) in row.iter().enumerate() {
                if alike >= best.0 {
                    best = (alike, Some((a, b)));
                }
            }
        }
        // `b` всегда раньше `a`
        let Some((a, b)) = best.1 else {
            return groups;
        };
        let joined = groups.swap_remove(a);
        let last = groups.len();
        for (x, y) in groups[b].sum.iter_mut().zip(&joined.sum) {
            *x += y;
        }
        groups[b].lines.extend(joined.lines);
        // последняя группа заняла место `a`
        likeness.truncate(last);
        for n in 0..last {
            for moved in [a, b] {
                if moved < last && n != moved {
                    let alike = cosine(&groups[n].sum, &groups[moved].sum);
                    likeness[n.max(moved)][n.min(moved)] = alike;
                }
            }
        }
    }
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let (mut both, mut left, mut right) = (0.0f32, 0.0f32, 0.0f32);
    for (x, y) in a.iter().zip(b) {
        both += x * y;
        left += x * x;
        right += y * y;
    }
    both / (left * right).sqrt().max(1e-9)
}
