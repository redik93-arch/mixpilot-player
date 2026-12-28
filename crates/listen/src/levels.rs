//! Громкость всей записи и тихие места в ней.
//!
//! Слова распознаются кусками по 10–20 секунд. Резать посреди слова нельзя, поэтому граница куска
//! ставится в самое тихое место: сначала программа один раз читает запись целиком и считает
//! громкость каждых 10 миллисекунд.

use crate::sound::Sound;
use mixpilot_assistant::hearing::LEVEL_FLOOR;
use std::io;

/// Шаг, с которым считается громкость, с.
pub const STEP: f64 = 0.01;
/// Шагов в одном значении громкости услышанного: 0,1 с.
const STEPS_IN_LEVEL: usize = 10;
/// Кусок для распознавания: не короче и не длиннее, с.
const CUT_MIN: f64 = 10.0;
const CUT_MAX: f64 = 20.0;
/// Тихое место ищется по громкости, сглаженной на столько шагов: 0,1 с.
const SMOOTH: usize = 10;

/// Громкость записи каждые [`STEP`] секунд: средний квадрат.
pub struct Levels {
    power: Vec<f32>,
}

impl Levels {
    /// Прочитать запись целиком. `progress` получает долю прочитанного от 0 до 1.
    pub fn read(sound: &Sound, mut progress: impl FnMut(f64)) -> io::Result<Levels> {
        let rate = u64::from(sound.rate());
        // десять секунд записи за раз
        let steps_at_once = 1000u64;
        let total = (sound.frames() * 100).div_ceil(rate);
        let mut power = Vec::with_capacity(total as usize);
        let mut step = 0;
        while step < total {
            let until = (step + steps_at_once).min(total);
            let from = step * rate / 100;
            let to = until * rate / 100;
            let data = sound.mono(from, (to - from) as usize)?;
            for n in step..until {
                let a = (n * rate / 100 - from) as usize;
                let b = ((n + 1) * rate / 100 - from) as usize;
                let part = &data[a..b.min(data.len())];
                let sum: f64 = part.iter().map(|x| f64::from(*x) * f64::from(*x)).sum();
                power.push((sum / part.len().max(1) as f64) as f32);
            }
            step = until;
            progress(step as f64 / total as f64);
        }
        Ok(Levels { power })
    }

    #[cfg(test)]
    fn of(power: Vec<f32>) -> Levels {
        Levels { power }
    }

    /// Громкость каждые 0,1 с, дБFS.
    pub fn decibels(&self) -> Vec<f32> {
        self.power
            .chunks(STEPS_IN_LEVEL)
            .map(|part| {
                let mean = part.iter().sum::<f32>() / part.len() as f32;
                (10.0 * mean.max(1e-12).log10()).max(LEVEL_FLOOR)
            })
            .collect()
    }

    /// Куски, на которые запись режется для распознавания: от и до, с. Стоят подряд, без пропусков.
    pub fn cuts(&self) -> Vec<(f64, f64)> {
        let smooth = self.smoothed();
        let total = self.power.len();
        let (min, max) = ((CUT_MIN / STEP) as usize, (CUT_MAX / STEP) as usize);
        let mut cuts = Vec::new();
        let mut from = 0;
        while from < total {
            let to = if total - from <= max {
                total
            } else {
                let window = &smooth[from + min..from + max];
                let quietest = window
                    .iter()
                    .enumerate()
                    .fold((0, f32::INFINITY), |best, (at, &level)| {
                        if level < best.1 {
                            (at, level)
                        } else {
                            best
                        }
                    });
                from + min + quietest.0
            };
            cuts.push((from as f64 * STEP, to as f64 * STEP));
            from = to;
        }
        cuts
    }

    fn smoothed(&self) -> Vec<f32> {
        let mut sums = Vec::with_capacity(self.power.len() + 1);
        let mut sum = 0.0f64;
        sums.push(0.0);
        for power in &self.power {
            sum += f64::from(*power);
            sums.push(sum);
        }
        (0..self.power.len())
            .map(|n| {
                let from = n.saturating_sub(SMOOTH / 2);
                let to = (n + SMOOTH / 2).min(self.power.len());
                ((sums[to] - sums[from]) / (to - from) as f64) as f32
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_record_is_cut_where_it_is_quiet() {
        // минута громкого звука, на 13-й и 30-й секунде пауза в полсекунды
        let mut power = vec![0.1f32; 6000];
        power[1300..1350].fill(1e-6);
        power[3000..3050].fill(1e-6);
        let cuts = Levels::of(power).cuts();
        assert!(
            cuts.windows(2).all(|pair| pair[0].1 == pair[1].0),
            "куски стоят подряд: {cuts:?}"
        );
        assert_eq!((cuts[0].0, cuts.last().map(|c| c.1)), (0.0, Some(60.0)));
        assert!((13.0..13.5).contains(&cuts[0].1), "{cuts:?}");
        assert!((30.0..30.5).contains(&cuts[1].1), "{cuts:?}");
        for (from, to) in &cuts {
            assert!(to - from <= CUT_MAX, "{cuts:?}");
        }
    }

    #[test]
    fn a_short_record_is_one_piece() {
        assert_eq!(Levels::of(vec![0.1; 700]).cuts(), [(0.0, 7.0)]);
        assert!(Levels::of(Vec::new()).cuts().is_empty());
    }

    #[test]
    fn levels_are_in_decibels() {
        let mut power = vec![1.0f32; 10];
        power.extend([0.0f32; 10]);
        power.extend([0.01f32; 5]);
        assert_eq!(Levels::of(power).decibels(), [0.0, LEVEL_FLOOR, -20.0]);
    }
}
