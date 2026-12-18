//! Динамическая обработка дорожки: компрессор, де-эссер и лимитер.
//!
//! Все три меряют уровень звука и по нему меняют громкость. Пока эффекту нечего делать (звук
//! тише порога, пики ниже потолка), сэмплы проходят через него без изменений, бит в бит.
//!
//! Компрессор и де-эссер меряют среднюю мощность за несколько миллисекунд и ведут ослабление в
//! децибелах: к нужному значению оно идёт со скоростью атаки, обратно — со скоростью
//! восстановления. Поэтому на ровном звуке ослабление точно то, что обещает кривая, какими бы ни
//! были атака и восстановление. Каналы связаны: оба убавляются одинаково, по более громкому.
//!
//! Де-эссер слушает только верх (выше 0,7 своей частоты) и убавляет не весь звук, а широкую
//! полосу вокруг своей частоты: из звука вычитается доля этой полосы. На самой частоте
//! ослабление ровно то, что показывает индикатор, голос ниже полосы остаётся как был.
//!
//! Лимитер видит звук на 5 мс вперёд и убавляет громкость заранее, плавно, так что пик проходит
//! под потолком без искажений. Звук из него выходит на эти 5 мс позже; сведение читает дорожку
//! на эту задержку вперёд, и звук остаётся на своём месте ленты. Потолок он держит по сэмплам:
//! пики между сэмплами, которые появляются при пересчёте частоты или сжатии в MP3, могут выйти
//! чуть выше, поэтому потолок обычно ставят на −1 дБ.

use crate::fx::Coefficients;
use mixpilot_editor_core::{Band, BandKind, Compressor, DeEsser, Limiter};
use std::collections::VecDeque;

/// Уровень тишины на индикаторе эффекта, дБFS.
pub const METER_SILENT_DB: f32 = -150.0;

/// Что эффект показывает своим индикатором за отрезок звука.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FxMeter {
    /// Наибольший уровень, по которому эффект работал, дБFS: у компрессора и де-эссера —
    /// средний, как они его меряют, у гейта и лимитера — пик.
    pub level_db: f32,
    /// Наибольшее ослабление, дБ: на сколько эффект убавил звук. Ноль — не трогал.
    pub reduction_db: f32,
}

impl Default for FxMeter {
    fn default() -> Self {
        FxMeter {
            level_db: METER_SILENT_DB,
            reduction_db: 0.0,
        }
    }
}

impl FxMeter {
    /// Показания за оба отрезка: наибольший уровень и наибольшее ослабление.
    pub fn merge(&mut self, other: &FxMeter) {
        self.level_db = self.level_db.max(other.level_db);
        self.reduction_db = self.reduction_db.max(other.reduction_db);
    }
}

/// Множитель по децибелам.
fn gain_of(db: f64) -> f64 {
    (db * (std::f64::consts::LN_10 / 20.0)).exp()
}

/// Уровень по средней мощности, дБFS. Ровный тон с пиками на полной шкале — 0 дБ: средняя
/// мощность синуса вдвое меньше квадрата его пика.
fn level_of(power: f64) -> f64 {
    if power > 1e-15 {
        10.0 * (2.0 * power).log10()
    } else {
        f64::from(METER_SILENT_DB)
    }
}

/// Уровень по пику, дБFS.
pub(crate) fn peak_db(peak: f64) -> f32 {
    if peak > 1e-7 {
        (20.0 * peak.log10()) as f32
    } else {
        METER_SILENT_DB
    }
}

/// Доля пути за один сэмпл при времени `ms`: за это время проходится 63 % пути.
fn per_sample(ms: f64, rate: f64) -> f64 {
    1.0 - (-1000.0 / (ms.max(0.01) * rate)).exp()
}

/// Мощность меньше этой считается нулём: иначе затухающая память эффекта доходит до чисел,
/// которые процессор считает в сотню раз медленнее.
const TINY: f64 = 1e-30;

// ---------------------------------------------------------------- компрессор

/// За сколько миллисекунд компрессор усредняет мощность.
const COMP_DETECT_MS: f64 = 5.0;

#[derive(Clone)]
pub(crate) struct CompressorStage {
    rate: f64,
    pub(crate) settings: Compressor,
    detect: f64,
    attack: f64,
    release: f64,
    /// Средняя мощность каждого канала.
    power: [f64; 2],
    /// Ослабление сейчас, дБ: ноль или меньше.
    reduction: f64,
    /// Для индикатора: наибольшая мощность и наибольшее ослабление с прошлого раза.
    seen_power: f64,
    seen_reduction: f64,
}

impl CompressorStage {
    pub(crate) fn new(settings: &Compressor, rate: f64) -> CompressorStage {
        let mut stage = CompressorStage {
            rate,
            settings: *settings,
            detect: per_sample(COMP_DETECT_MS, rate),
            attack: 0.0,
            release: 0.0,
            power: [0.0; 2],
            reduction: 0.0,
            seen_power: 0.0,
            seen_reduction: 0.0,
        };
        stage.configure();
        stage
    }

    fn configure(&mut self) {
        self.attack = per_sample(f64::from(self.settings.attack_ms), self.rate);
        self.release = per_sample(f64::from(self.settings.release_ms), self.rate);
    }

    pub(crate) fn update(&mut self, settings: &Compressor) {
        if *settings != self.settings {
            self.settings = *settings;
            self.configure();
        }
    }

    pub(crate) fn process(&mut self, io: &mut [f32]) {
        let makeup = f64::from(self.settings.makeup_db);
        for frame in io.chunks_exact_mut(2) {
            let mut power = 0.0f64;
            for (mean, sample) in self.power.iter_mut().zip(frame.iter()) {
                let x = f64::from(*sample);
                *mean += (x * x - *mean) * self.detect;
                if *mean < TINY {
                    *mean = 0.0;
                }
                power = power.max(*mean);
            }
            let target = f64::from(self.settings.reduction_db(level_of(power) as f32));
            let speed = if target < self.reduction {
                self.attack
            } else {
                self.release
            };
            self.reduction += (target - self.reduction) * speed;
            if target == 0.0 && self.reduction > -1e-6 {
                self.reduction = 0.0;
            }
            self.seen_power = self.seen_power.max(power);
            self.seen_reduction = self.seen_reduction.min(self.reduction);
            let total = self.reduction + makeup;
            if total != 0.0 {
                let gain = gain_of(total);
                for sample in frame.iter_mut() {
                    *sample = (f64::from(*sample) * gain) as f32;
                }
            }
        }
    }

    pub(crate) fn take_meter(&mut self) -> FxMeter {
        let meter = FxMeter {
            level_db: level_of(self.seen_power) as f32,
            reduction_db: -self.seen_reduction as f32,
        };
        self.seen_power = 0.0;
        self.seen_reduction = 0.0;
        meter
    }
}

// ---------------------------------------------------------------- де-эссер

/// Де-эссер усредняет мощность верха за 2 мс, убавляет за 1 мс и отпускает за 60 мс: свистящая
/// длится десятки миллисекунд, и он успевает и поймать её, и отпустить к следующему слогу.
const DEESS_DETECT_MS: f64 = 2.0;
const DEESS_ATTACK_MS: f64 = 1.0;
const DEESS_RELEASE_MS: f64 = 60.0;
/// Наклон кривой де-эссера: свистящая, которая громче порога на 4 дБ, убавляется на 3.
const DEESS_SLOPE: f64 = 0.75;
/// Колено кривой, дБ.
const DEESS_KNEE_DB: f64 = 6.0;
/// Добротность полосы, которую де-эссер убавляет: полоса широкая, в полторы октавы, чтобы под
/// неё попадали и «с», и «ш».
const DEESS_Q: f64 = 0.5;
/// Де-эссер слушает звук выше этой доли своей частоты: вся полоса свистящих слышна ему
/// целиком, а голос ниже неё — нет.
const DEESS_LISTEN: f64 = 0.7;

/// С какой частоты де-эссер с такими настройками слушает звук, Гц.
pub fn deesser_listen_hz(settings: &DeEsser) -> f32 {
    settings.freq * DEESS_LISTEN as f32
}

/// На сколько де-эссер с такими настройками убавляет свою полосу при уровне верха `level_db`,
/// дБ: ноль или меньше. Это его кривая, по ней же рисуется график в окне.
pub fn deesser_reduction_db(settings: &DeEsser, level_db: f32) -> f32 {
    let over = f64::from(level_db) - f64::from(settings.threshold_db);
    let knee = DEESS_KNEE_DB;
    let bent = if 2.0 * over <= -knee {
        0.0
    } else if 2.0 * over < knee {
        DEESS_SLOPE * (over + knee / 2.0).powi(2) / (2.0 * knee)
    } else {
        DEESS_SLOPE * over
    };
    -(bent.min(f64::from(settings.range_db))) as f32
}

/// Полосовой фильтр на частоте `freq`: на ней он пропускает звук как есть, по сторонам — тише.
fn band_pass(freq: f64, rate: f64) -> Coefficients {
    let w0 = 2.0 * std::f64::consts::PI * freq.min(0.45 * rate) / rate;
    let (sin, cos) = w0.sin_cos();
    let alpha = sin / (2.0 * DEESS_Q);
    let a0 = 1.0 + alpha;
    Coefficients {
        b0: alpha / a0,
        b1: 0.0,
        b2: -alpha / a0,
        a1: -2.0 * cos / a0,
        a2: (1.0 - alpha) / a0,
    }
}

/// Усиление де-эссера на частоте `freq`, когда он убавил свою полосу на `reduction_db` (ноль
/// или меньше), дБ: провал вокруг частоты де-эссера, на ней самой — ровно `reduction_db`. Для
/// графика в окне.
pub fn deesser_response_db(settings: &DeEsser, reduction_db: f32, freq: f64, rate: f64) -> f64 {
    let c = band_pass(f64::from(settings.freq), rate);
    let cut = 1.0 - gain_of(f64::from(reduction_db));
    let w = 2.0 * std::f64::consts::PI * freq / rate;
    let (s1, c1) = w.sin_cos();
    let (s2, c2) = (2.0 * w).sin_cos();
    // полоса в точке e^{jw}
    let (nr, ni) = (c.b0 + c.b2 * c2, -c.b2 * s2);
    let (dr, di) = (1.0 + c.a1 * c1 + c.a2 * c2, -(c.a1 * s1 + c.a2 * s2));
    let den = dr * dr + di * di;
    let (br, bi) = ((nr * dr + ni * di) / den, (ni * dr - nr * di) / den);
    // на выходе звук без доли своей полосы
    let (hr, hi) = (1.0 - cut * br, -cut * bi);
    10.0 * (hr * hr + hi * hi).max(1e-30).log10()
}

#[derive(Clone)]
pub(crate) struct DeEsserStage {
    rate: f64,
    pub(crate) settings: DeEsser,
    /// Боковая цепь: фильтр, через который де-эссер слушает только верх.
    side: Coefficients,
    side_state: [[f64; 2]; 2],
    /// Полоса свистящих каждого канала: её де-эссер и убавляет.
    band: Coefficients,
    band_state: [[f64; 2]; 2],
    detect: f64,
    attack: f64,
    release: f64,
    power: [f64; 2],
    reduction: f64,
    seen_power: f64,
    seen_reduction: f64,
}

/// Шаг фильтра второго порядка с памятью `z`. Память, которая затухла до ничтожной, становится
/// нулём.
#[inline]
fn biquad(c: &Coefficients, z: &mut [f64; 2], x: f64) -> f64 {
    let y = c.b0 * x + z[0];
    z[0] = c.b1 * x - c.a1 * y + z[1];
    z[1] = c.b2 * x - c.a2 * y;
    if z[0].abs() < TINY && z[1].abs() < TINY {
        *z = [0.0; 2];
    }
    y
}

impl DeEsserStage {
    pub(crate) fn new(settings: &DeEsser, rate: f64) -> DeEsserStage {
        let mut stage = DeEsserStage {
            rate,
            settings: *settings,
            side: Coefficients::IDENTITY,
            side_state: [[0.0; 2]; 2],
            band: Coefficients::IDENTITY,
            band_state: [[0.0; 2]; 2],
            detect: per_sample(DEESS_DETECT_MS, rate),
            attack: per_sample(DEESS_ATTACK_MS, rate),
            release: per_sample(DEESS_RELEASE_MS, rate),
            power: [0.0; 2],
            reduction: 0.0,
            seen_power: 0.0,
            seen_reduction: 0.0,
        };
        stage.configure();
        stage
    }

    fn configure(&mut self) {
        self.side = Coefficients::band(
            &Band::new(BandKind::HighPass, deesser_listen_hz(&self.settings)),
            self.rate,
        );
        self.band = band_pass(f64::from(self.settings.freq), self.rate);
    }

    pub(crate) fn update(&mut self, settings: &DeEsser) {
        if *settings != self.settings {
            self.settings = *settings;
            self.configure();
        }
    }

    pub(crate) fn process(&mut self, io: &mut [f32]) {
        for frame in io.chunks_exact_mut(2) {
            let mut power = 0.0f64;
            let mut band = [0.0f64; 2];
            for (ch, sample) in frame.iter().enumerate() {
                let x = f64::from(*sample);
                let heard = biquad(&self.side, &mut self.side_state[ch], x);
                let mean = &mut self.power[ch];
                *mean += (heard * heard - *mean) * self.detect;
                if *mean < TINY {
                    *mean = 0.0;
                }
                power = power.max(*mean);
                band[ch] = biquad(&self.band, &mut self.band_state[ch], x);
            }
            let target = f64::from(deesser_reduction_db(&self.settings, level_of(power) as f32));
            let speed = if target < self.reduction {
                self.attack
            } else {
                self.release
            };
            self.reduction += (target - self.reduction) * speed;
            if target == 0.0 && self.reduction > -1e-6 {
                self.reduction = 0.0;
            }
            self.seen_power = self.seen_power.max(power);
            self.seen_reduction = self.seen_reduction.min(self.reduction);
            if self.reduction != 0.0 {
                let cut = 1.0 - gain_of(self.reduction);
                for (sample, band) in frame.iter_mut().zip(band) {
                    *sample = (f64::from(*sample) - cut * band) as f32;
                }
            }
        }
    }

    pub(crate) fn take_meter(&mut self) -> FxMeter {
        let meter = FxMeter {
            level_db: level_of(self.seen_power) as f32,
            reduction_db: -self.seen_reduction as f32,
        };
        self.seen_power = 0.0;
        self.seen_reduction = 0.0;
        meter
    }
}

// ---------------------------------------------------------------- лимитер

/// На сколько миллисекунд лимитер видит звук вперёд.
pub const LIMITER_AHEAD_MS: f64 = 5.0;

/// Сколько кадров лимитер видит вперёд на частоте `rate`: это и его задержка.
pub fn limiter_ahead(rate: u32) -> usize {
    ((LIMITER_AHEAD_MS / 1000.0 * f64::from(rate)).round() as usize).max(1)
}

#[derive(Clone)]
pub(crate) struct LimiterStage {
    rate: f64,
    pub(crate) settings: Limiter,
    gain: f64,
    ceiling: f64,
    release: f64,
    ahead: usize,
    /// Звук, который ждёт выхода: `ahead` кадров после усиления на входе.
    delay: Vec<[f64; 2]>,
    at: usize,
    /// Наименьший нужный множитель за последние `ahead + 1` кадров: очередь пар «номер кадра,
    /// множитель», множители в ней растут от головы к хвосту, и в голове — наименьший.
    window: VecDeque<(u64, f64)>,
    count: u64,
    /// Множитель с восстановлением: вниз идёт сразу, вверх — плавно.
    env: f64,
    /// Последние `ahead` значений множителя, их сумма и сколько из них меньше единицы. Среднее
    /// по ним и есть громкость: перед пиком она опускается ровно, за `ahead` кадров.
    smooth: Vec<f64>,
    smooth_at: usize,
    sum: f64,
    below: usize,
    seen_peak: f64,
    seen_gain: f64,
}

impl LimiterStage {
    pub(crate) fn new(settings: &Limiter, rate: f64) -> LimiterStage {
        let ahead = limiter_ahead(rate as u32);
        let mut stage = LimiterStage {
            rate,
            settings: *settings,
            gain: 1.0,
            ceiling: 1.0,
            release: 0.0,
            ahead,
            delay: vec![[0.0; 2]; ahead],
            at: 0,
            window: VecDeque::with_capacity(ahead + 2),
            count: 0,
            env: 1.0,
            smooth: vec![1.0; ahead],
            smooth_at: 0,
            sum: ahead as f64,
            below: 0,
            seen_peak: 0.0,
            seen_gain: 1.0,
        };
        stage.configure();
        stage
    }

    fn configure(&mut self) {
        // 0 дБ — ровно единица: звук, которому лимитер не нужен, проходит бит в бит
        self.gain = if self.settings.gain_db == 0.0 {
            1.0
        } else {
            gain_of(f64::from(self.settings.gain_db))
        };
        self.ceiling = gain_of(f64::from(self.settings.ceiling_db)).min(1.0);
        self.release = per_sample(f64::from(self.settings.release_ms), self.rate);
    }

    pub(crate) fn update(&mut self, settings: &Limiter) {
        if *settings != self.settings {
            self.settings = *settings;
            self.configure();
        }
    }

    pub(crate) fn latency(&self) -> usize {
        self.ahead
    }

    pub(crate) fn process(&mut self, io: &mut [f32]) {
        let ahead = self.ahead as u64;
        for frame in io.chunks_exact_mut(2) {
            let now = [f64::from(frame[0]) * self.gain, f64::from(frame[1]) * self.gain];
            let peak = now[0].abs().max(now[1].abs());
            self.seen_peak = self.seen_peak.max(peak);
            let needed = if peak > self.ceiling {
                self.ceiling / peak
            } else {
                1.0
            };
            while self.window.back().is_some_and(|(_, held)| *held >= needed) {
                self.window.pop_back();
            }
            self.window.push_back((self.count, needed));
            while self
                .window
                .front()
                .is_some_and(|(index, _)| index + ahead < self.count)
            {
                self.window.pop_front();
            }
            self.count += 1;
            let lowest = self.window.front().map_or(1.0, |(_, held)| *held);
            self.env = lowest.min(self.env + (1.0 - self.env) * self.release);
            if self.env > 1.0 - 1e-9 {
                self.env = 1.0;
            }
            // среднее последних `ahead` значений: каждое из них не больше множителя, который
            // нужен сэмплу на выходе, значит и среднее не больше
            let slot = &mut self.smooth[self.smooth_at];
            self.below -= usize::from(*slot < 1.0);
            self.below += usize::from(self.env < 1.0);
            self.sum += self.env - *slot;
            *slot = self.env;
            self.smooth_at += 1;
            if self.smooth_at == self.smooth.len() {
                self.smooth_at = 0;
                // сумма, которую вели прибавлением и вычитанием, копит ошибку округления
                self.sum = self.smooth.iter().sum();
            }
            let out = std::mem::replace(&mut self.delay[self.at], now);
            self.at += 1;
            if self.at == self.delay.len() {
                self.at = 0;
            }
            if self.below == 0 {
                frame[0] = out[0] as f32;
                frame[1] = out[1] as f32;
            } else {
                let gain = (self.sum / self.smooth.len() as f64).min(1.0);
                self.seen_gain = self.seen_gain.min(gain);
                frame[0] = (out[0] * gain).clamp(-self.ceiling, self.ceiling) as f32;
                frame[1] = (out[1] * gain).clamp(-self.ceiling, self.ceiling) as f32;
            }
        }
    }

    pub(crate) fn take_meter(&mut self) -> FxMeter {
        let meter = FxMeter {
            level_db: peak_db(self.seen_peak),
            reduction_db: -peak_db(self.seen_gain.max(1e-6)).min(0.0),
        };
        self.seen_peak = 0.0;
        self.seen_gain = 1.0;
        meter
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_deesser_curve_bends_at_the_threshold_and_stops_at_its_depth() {
        let settings = DeEsser {
            freq: 6000.0,
            threshold_db: -30.0,
            range_db: 10.0,
        };
        // ниже колена не трогает
        assert_eq!(deesser_reduction_db(&settings, -40.0), 0.0);
        // выше колена: три четверти превышения
        assert!((deesser_reduction_db(&settings, -22.0) + 6.0).abs() < 1e-5);
        // и не глубже своей глубины
        assert_eq!(deesser_reduction_db(&settings, 0.0), -10.0);
        // по дороге только убывает
        let mut last = 0.0;
        for step in 0..=600 {
            let now = deesser_reduction_db(&settings, -60.0 + step as f32 * 0.1);
            assert!(now <= last + 1e-6);
            last = now;
        }
    }

    #[test]
    fn the_deesser_dips_around_its_frequency_and_leaves_the_rest() {
        let settings = DeEsser::default();
        let rate = 48_000.0;
        // без ослабления звук ровный
        for freq in [100.0, 6000.0, 15_000.0] {
            assert!(deesser_response_db(&settings, 0.0, freq, rate).abs() < 1e-9);
        }
        // с ослаблением: на своей частоте ровно оно, голос на месте, по сторонам провал мельче
        assert!((deesser_response_db(&settings, -10.0, 6000.0, rate) + 10.0).abs() < 1e-6);
        assert!(deesser_response_db(&settings, -10.0, 300.0, rate).abs() < 0.3);
        for freq in [3000.0, 12_000.0] {
            let side = deesser_response_db(&settings, -10.0, freq, rate);
            assert!((-6.0..-2.0).contains(&side), "{freq} Гц: {side}");
        }
        // выше нуля провал звук нигде не поднимает
        for step in 1..230 {
            assert!(deesser_response_db(&settings, -10.0, step as f64 * 100.0, rate) <= 1e-9);
        }
        assert_eq!(deesser_listen_hz(&settings), 4200.0);
    }

    #[test]
    fn the_limiter_sees_five_milliseconds_ahead() {
        assert_eq!(limiter_ahead(48_000), 240);
        assert_eq!(limiter_ahead(44_100), 221);
        assert_eq!(limiter_ahead(8_000), 40);
    }
}
