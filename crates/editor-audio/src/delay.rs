//! Задержка записи: на сколько звук приходит со входа позже, чем об этом сообщает система.
//!
//! Место записи на ленте считается по двум моментам: когда стало слышно место проекта и когда
//! записан первый кадр файла. Оба называет система. Но часть пути — запасы драйвера, USB, сами
//! преобразователи — она часто не видит, и тогда запись ложится позже музыки, на каждой карте на
//! своё. Узнать эту часть можно одним способом: проиграть известный звук и найти в записи, когда он
//! вернулся на самом деле.
//!
//! Сигнал — [`CLICKS`] коротких щелчков. Каждый — быстрый подъём тона: ухо слышит его щелчком, а
//! найти его можно и в шуме, и в гулкой комнате, с точностью до сотых долей миллисекунды. Ищется он
//! сравнением записи с самим щелчком: сходство равно единице, когда в записи только он, и около
//! нуля там, где его нет. Прямой звук приходит раньше отражений от стен, поэтому из нескольких
//! похожих мест берётся первое.

use crate::fft::{fft, inverse_fft};
use std::f64::consts::PI;

/// Сколько щелчков в сигнале.
pub const CLICKS: usize = 6;
/// Когда начинается каждый щелчок, секунд от начала сигнала. Промежутки разные: чужой щелчок на
/// месте соседнего не сойдётся с остальными, и долгую задержку с короткой не спутать.
const STARTS: [f64; CLICKS] = [0.30, 0.80, 1.35, 1.95, 2.48, 3.07];
/// Сколько длится щелчок, секунд, и сколько из них он нарастает и затихает.
const CLICK: f64 = 0.06;
const EDGE: f64 = 0.012;
/// Тон щелчка поднимается от и до, Гц: эту полосу слышит любой микрофон и играет любая колонка.
const LOW: f64 = 500.0;
const HIGH: f64 = 8_000.0;
/// Громкость щелчка, пик: −12 дБFS, как у обычной музыки.
const LEVEL: f64 = 0.25;
/// Где щелчок ищут, секунд от ожидаемого места: у наушников Bluetooth задержка доходит до трети
/// секунды, а раньше срока звук приходит, только если система ошиблась в другую сторону.
const EARLIEST: f64 = -0.1;
const LATEST: f64 = 0.8;
/// Сколько нужно записывать от начала сигнала, секунд.
pub const LISTEN: f64 = STARTS[CLICKS - 1] + CLICK + LATEST;

/// Сходство, с которого щелчки считаются услышанными. У шума и речи оно не доходит до 0,1.
const HEARD: f64 = 0.15;
/// Прямой звук не слабее этой доли самого громкого отражения и опережает его не больше, чем на
/// столько секунд.
const DIRECT: f64 = 0.6;
const REFLECTED: f64 = 0.004;
/// Насколько щелчок может отойти от места, общего для всех, секунд, и сколько их должно сойтись.
const APART: f64 = 0.00025;
const AGREED: usize = 4;
/// Каналов входа, в которых ищут сигнал: у пульта их десятки, а микрофон у колонки один.
const CHANNELS: usize = 8;

/// Найденная задержка.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Delay {
    /// На сколько секунд звук пришёл позже ожидаемого.
    pub secs: f64,
    /// Насколько разошлись щелчки, которые сошлись: от самого раннего до самого позднего, секунд.
    pub spread: f64,
    /// Насколько запись похожа на сигнал: 1 — в ней только он.
    pub likeness: f64,
    /// В каком канале входа он слышен лучше всего, с нуля.
    pub channel: usize,
}

/// Почему задержка не нашлась.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unfound {
    /// Щелчков в записи не слышно.
    Quiet,
    /// Щелчки слышны, но каждый пришёл в своё время: звук прерывался.
    Uneven,
}

/// Щелчок на частоте `rate`: сам звук и он же, сдвинутый на четверть оборота. По паре видно
/// сходство без оглядки на фазу: колонка и микрофон её меняют.
fn click(rate: u32) -> (Vec<f64>, Vec<f64>) {
    let rate = f64::from(rate);
    let frames = (CLICK * rate).round() as usize;
    let rise = (HIGH - LOW) / CLICK;
    (0..frames)
        .map(|frame| {
            let t = frame as f64 / rate;
            // тон выше половины частоты записать нельзя: у такого входа щелчок короче
            if LOW + rise * t > rate * 0.46 {
                return (0.0, 0.0);
            }
            let edge = (t.min(CLICK - t) / EDGE).clamp(0.0, 1.0);
            let gain = 0.5 - 0.5 * (PI * edge).cos();
            let phase = 2.0 * PI * (LOW * t + rise * t * t / 2.0);
            (gain * phase.cos(), gain * phase.sin())
        })
        .unzip()
}

/// Сигнал для измерения: моно на частоте `rate`.
pub fn signal(rate: u32) -> Vec<f32> {
    let frames = |secs: f64| (secs * f64::from(rate)).round() as usize;
    let mut samples = vec![0.0f32; frames(STARTS[CLICKS - 1] + 2.0 * CLICK)];
    let (click, _) = click(rate);
    for start in STARTS {
        for (sample, value) in samples[frames(start)..].iter_mut().zip(&click) {
            *sample = (value * LEVEL) as f32;
        }
    }
    samples
}

/// Найти сигнал в записи. `samples` — кадры подряд по `channels` сэмплов на частоте `rate`,
/// `origin` — в каком месте записи, секунд от её начала, по часам системы стало слышно начало
/// сигнала.
pub fn find(samples: &[f32], channels: usize, rate: u32, origin: f64) -> Result<Delay, Unfound> {
    let channels = channels.max(1);
    let frames = samples.len() / channels;
    // самые громкие каналы: в остальных щелчка точно нет
    let mut loudest: Vec<(usize, f64)> = (0..channels)
        .map(|channel| {
            let sum = samples[..frames * channels]
                .iter()
                .skip(channel)
                .step_by(channels)
                .map(|&sample| f64::from(sample).powi(2))
                .filter(|square| square.is_finite())
                .sum();
            (channel, sum)
        })
        .filter(|&(_, sum)| sum > 0.0)
        .collect();
    loudest.sort_by(|a, b| b.1.total_cmp(&a.1));
    loudest.truncate(CHANNELS);
    let search = Search::new(rate, frames);
    loudest
        .into_iter()
        .map(|(channel, _)| {
            let sound = samples.iter().skip(channel).step_by(channels).take(frames);
            search.run(sound.copied(), origin, channel)
        })
        // щелчки, которые не сошлись, важнее канала, где их нет совсем
        .max_by(|a, b| merit(a).total_cmp(&merit(b)))
        .unwrap_or(Err(Unfound::Quiet))
}

/// Насколько хорош ответ: по нему выбирают канал.
fn merit(answer: &Result<Delay, Unfound>) -> f64 {
    match answer {
        Ok(delay) => delay.likeness,
        Err(Unfound::Uneven) => 0.0,
        Err(Unfound::Quiet) => -1.0,
    }
}

/// Поиск щелчка в записях одной длины и частоты.
struct Search {
    rate: f64,
    frames: usize,
    /// Длина щелчка в кадрах.
    click: usize,
    /// Энергия щелчка.
    energy: f64,
    /// Спектр щелчка на длине `size`.
    re: Vec<f64>,
    im: Vec<f64>,
    /// Длина преобразований: степень двойки, в которую щелчок и запись входят целиком.
    size: usize,
}

impl Search {
    fn new(rate: u32, frames: usize) -> Search {
        let (mut re, mut im) = click(rate);
        let click = re.len();
        let energy = re.iter().map(|value| value * value).sum();
        let size = (frames + click).next_power_of_two();
        re.resize(size, 0.0);
        im.resize(size, 0.0);
        fft(&mut re, &mut im);
        Search {
            rate: f64::from(rate),
            frames,
            click,
            energy,
            re,
            im,
            size,
        }
    }

    fn run(&self, sound: impl Iterator<Item = f32>, origin: f64, channel: usize) -> Result<Delay, Unfound> {
        let likeness = self.likeness(sound);
        let place = |secs: f64| (secs * self.rate).round() as isize;
        let at = |frame: isize| usize::try_from(frame).ok().and_then(|f| likeness.get(f));
        let look = |frame: isize| at(frame).copied().unwrap_or(0.0);

        // насколько все щелчки вместе похожи на записанное, если опоздали на столько кадров
        let (first, last) = (place(EARLIEST), place(LATEST));
        let starts = STARTS.map(|start| (origin + start) * self.rate);
        let together: Vec<f64> = (first..=last)
            .map(|late| {
                let sum: f64 = starts
                    .iter()
                    .map(|start| look(start.round() as isize + late))
                    .sum();
                sum / CLICKS as f64
            })
            .collect();
        let (mut best, top) =
            together.iter().enumerate().fold(
                (0, 0.0),
                |best, (k, &value)| if value > best.1 { (k, value) } else { best },
            );
        if top < HEARD {
            return Err(Unfound::Quiet);
        }
        // звук прямо из колонки раньше отражений, хотя бывает и тише них
        let from = best.saturating_sub(place(REFLECTED) as usize).max(1);
        let direct = (from..best).find(|&k| {
            together[k] >= DIRECT * top && together[k] >= together[k - 1] && together[k] >= together[k + 1]
        });
        best = direct.unwrap_or(best);
        let late = first + best as isize;

        // каждый щелчок отдельно, точнее одного кадра
        let near = place(APART);
        let found: Vec<f64> = starts
            .iter()
            .filter_map(|start| {
                let common = start.round() as isize + late;
                let peak = (common - near..=common + near).max_by(|&a, &b| look(a).total_cmp(&look(b)))?;
                let (left, middle, right) = (look(peak - 1), look(peak), look(peak + 1));
                let bend = left - 2.0 * middle + right;
                let shift = if bend < 0.0 {
                    0.5 * (left - right) / bend
                } else {
                    0.0
                };
                (middle >= HEARD.max(0.5 * top)).then_some((peak as f64 + shift - start) / self.rate)
            })
            .collect();
        if found.len() < AGREED {
            return Err(Unfound::Uneven);
        }
        let (early, late) = found.iter().fold((f64::MAX, f64::MIN), |(early, late), &secs| {
            (early.min(secs), late.max(secs))
        });
        Ok(Delay {
            secs: found.iter().sum::<f64>() / found.len() as f64,
            spread: late - early,
            likeness: top,
            channel,
        })
    }

    /// Насколько звук с каждого кадра похож на щелчок, от нуля до единицы.
    fn likeness(&self, sound: impl Iterator<Item = f32>) -> Vec<f64> {
        let finite = |sample: f32| {
            if sample.is_finite() {
                f64::from(sample)
            } else {
                0.0
            }
        };
        let mut re: Vec<f64> = sound.take(self.frames).map(finite).collect();
        re.resize(self.size, 0.0);
        let mut im = vec![0.0; self.size];
        fft(&mut re, &mut im);
        // гул и шипение вне полосы щелчка сходство только портят
        let hz = self.rate / self.size as f64;
        for bin in 0..self.size {
            let freq = bin.min(self.size - bin) as f64 * hz;
            if !(0.7 * LOW..=1.1 * HIGH).contains(&freq) {
                (re[bin], im[bin]) = (0.0, 0.0);
            }
        }
        let (mut across_re, mut across_im): (Vec<f64>, Vec<f64>) = (0..self.size)
            .map(|k| {
                let (a, b, c, d) = (re[k], im[k], self.re[k], self.im[k]);
                (a * c + b * d, b * c - a * d)
            })
            .unzip();
        inverse_fft(&mut across_re, &mut across_im);
        inverse_fft(&mut re, &mut im);
        // энергия записи до каждого кадра: по разности видно, сколько её под щелчком
        let mut before = Vec::with_capacity(self.frames + 1);
        let mut sum = 0.0;
        before.push(0.0);
        for value in &re[..self.frames] {
            sum += value * value;
            before.push(sum);
        }
        let floor = 1.0e-12 * self.click as f64;
        (0..(self.frames + 1).saturating_sub(self.click))
            .map(|k| {
                let under = (before[k + self.click] - before[k]).max(floor);
                across_re[k].hypot(across_im[k]) / (under * self.energy).sqrt()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ровный шум: у него на каждом прогоне одни и те же сэмплы.
    fn noise(frames: usize, level: f64, seed: u64) -> Vec<f64> {
        let mut state = seed;
        (0..frames)
            .map(|_| {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                ((state >> 33) as f64 / f64::from(1u32 << 30) - 1.0) * level
            })
            .collect()
    }

    /// Что услышит вход: сигнал через `late` секунд после начала записи, а следом его отражения —
    /// через сколько секунд и какой силы.
    fn heard(rate: u32, late: f64, echoes: &[(f64, f64)], level: f64) -> Vec<f32> {
        let rate = f64::from(rate);
        let (re, _) = click(rate as u32);
        let mut out = noise(((LISTEN + late.max(0.0) + 0.1) * rate) as usize, level, 7);
        for start in STARTS {
            for &(after, gain) in [(0.0, 1.0)].iter().chain(echoes) {
                let at = ((start + late + after) * rate).round() as usize;
                for (sample, value) in out[at..].iter_mut().zip(&re) {
                    *sample += 0.1 * gain * value;
                }
            }
        }
        out.into_iter().map(|sample| sample as f32).collect()
    }

    fn close(found: Result<Delay, Unfound>, ms: f64, within: f64) {
        let delay = found.unwrap_or_else(|why| panic!("{ms} мс: {why:?}"));
        assert!((delay.secs * 1000.0 - ms).abs() <= within, "{ms} мс: {delay:?}");
        assert!(delay.spread <= 0.0002, "{delay:?}");
    }

    #[test]
    fn the_signal_is_six_clicks_of_modest_level() {
        for rate in [44_100, 48_000, 96_000] {
            let sound = signal(rate);
            let secs = sound.len() as f64 / f64::from(rate);
            assert!(
                secs < LISTEN && secs > STARTS[CLICKS - 1] + CLICK,
                "{rate}: {secs}"
            );
            let peak = sound.iter().fold(0.0f32, |peak, sample| peak.max(sample.abs()));
            assert!((0.24..=0.25).contains(&peak), "{rate}: {peak}");
            // между щелчками тишина, и края щелчка в неё переходят плавно
            assert!(sound[..(0.29 * f64::from(rate)) as usize]
                .iter()
                .all(|s| *s == 0.0));
            let jump = sound.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
            assert!(jump < 0.3, "{rate}: {jump}");
        }
        // промежутки разные: иначе соседний щелчок выдал бы себя за опоздавший
        let gaps: Vec<f64> = STARTS.windows(2).map(|w| w[1] - w[0]).collect();
        for (k, gap) in gaps.iter().enumerate() {
            assert!(
                gaps[..k].iter().all(|other| (other - gap).abs() > 0.005),
                "{gaps:?}"
            );
        }
    }

    #[test]
    fn the_delay_is_found_at_any_rate() {
        for rate in [16_000, 44_100, 48_000, 96_000] {
            let sound = heard(rate, 0.0608 + 0.042, &[], 0.001);
            let frame = 1000.0 / f64::from(rate);
            close(find(&sound, 1, rate, 0.0608), 42.0, 0.6 * frame);
        }
    }

    #[test]
    fn early_and_very_late_sound_is_found_too() {
        for ms in [-60.0, 0.0, 3.0, 480.0, 550.0, 790.0] {
            let sound = heard(48_000, 0.1 + ms / 1000.0, &[], 0.001);
            close(find(&sound, 1, 48_000, 0.1), ms, 0.02);
        }
    }

    #[test]
    fn a_reflection_does_not_pass_for_the_sound_itself() {
        // стол отражает не тише самой колонки, а комната гудит и шумит
        let room = [(0.0012, 1.2), (0.0029, 0.7), (0.0071, -0.6), (0.0165, 0.5)];
        let sound = heard(48_000, 0.142, &room, 0.02);
        close(find(&sound, 1, 48_000, 0.1), 42.0, 0.05);
    }

    #[test]
    fn the_microphone_is_found_among_the_channels() {
        let sound = heard(48_000, 0.142, &[], 0.001);
        let hum = noise(sound.len(), 0.4, 3);
        let mut mixed = Vec::new();
        for (sample, hum) in sound.iter().zip(&hum) {
            // в первом канале громкий шум, во втором ничего, в третьем микрофон у колонки
            mixed.extend([*hum as f32, 0.0, -*sample]);
        }
        let found = find(&mixed, 3, 48_000, 0.1);
        assert_eq!(found.map(|delay| delay.channel), Ok(2));
        close(found, 42.0, 0.02);
    }

    #[test]
    fn noise_and_silence_are_not_a_signal() {
        let long = (LISTEN * 48_000.0) as usize;
        let loud: Vec<f32> = noise(long, 0.5, 11).into_iter().map(|s| s as f32).collect();
        assert_eq!(find(&loud, 1, 48_000, 0.0), Err(Unfound::Quiet));
        assert_eq!(find(&vec![0.0; long], 1, 48_000, 0.0), Err(Unfound::Quiet));
        assert_eq!(find(&[], 1, 48_000, 0.0), Err(Unfound::Quiet));
        assert_eq!(find(&[f32::NAN; 64], 2, 48_000, 0.0), Err(Unfound::Quiet));
        // запись оборвалась на первых щелчках
        let sound = heard(48_000, 0.142, &[], 0.001);
        assert_eq!(find(&sound[..48_000], 1, 48_000, 0.1), Err(Unfound::Uneven));
    }

    #[test]
    fn clicks_that_disagree_give_no_number() {
        // звук прерывался: каждый следующий щелчок позже ещё на три миллисекунды
        let (re, _) = click(48_000);
        let mut sound = vec![0.0f32; (LISTEN * 48_000.0) as usize];
        for (k, start) in STARTS.iter().enumerate() {
            let at = ((start + 0.042 + 0.0012 * k as f64) * 48_000.0) as usize;
            for (sample, value) in sound[at..].iter_mut().zip(&re) {
                *sample += (0.1 * value) as f32;
            }
        }
        let found = find(&sound, 1, 48_000, 0.0);
        assert!(found.is_err(), "{found:?}");
    }
}
