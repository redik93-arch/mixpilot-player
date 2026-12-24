//! Эффекты дорожек и мастера в звуке: эквалайзер, шумоподавление и гейт здесь, компрессор,
//! де-эссер и лимитер — в `dynamics`, ревербератор — в `reverb`; здесь же цепочка, которая их
//! связывает.
//!
//! Эффект помнит звук между блоками (фильтры, огибающая гейта, окна спектра, отзвук), поэтому
//! цепочка живёт в сведении от блока к блоку. Если следующий блок начинается не там, где
//! кончился прежний (пуск с другого места, перемотка, повтор), цепочка начинается заново и
//! сначала прогоняет через себя звук перед этим местом: полсекунды, а с ревербератором ещё и
//! его хвост (не больше шести секунд). Так звук с любого места такой же, как при непрерывном
//! воспроизведении, с точностью до хвостов, которые за это время затихают. Звук, разрезанный на
//! блоки любой длины, выходит тем же до бита.
//!
//! Шумоподавление считает спектр окнами и отдаёт звук с задержкой в одно окно, лимитер — с
//! задержкой в 5 мс, на которые он видит звук вперёд. Сведение читает дорожку на задержку
//! цепочки вперёд, и звук остаётся на своём месте ленты.

use crate::dynamics::{peak_db, CompressorStage, DeEsserStage, FxMeter, LimiterStage};
use crate::fft::{fft, inverse_fft};
use crate::mix::{Mixer, SourceBank};
use crate::reverb::ReverbStage;
use mixpilot_editor_core::{
    Band, BandKind, ChainOf, Denoise, Effect, EffectId, EffectKind, Equalizer, Gate, NoiseProfile, Project,
    Time, TICKS_PER_SECOND,
};
use std::f64::consts::{LN_2, PI};

// ---------------------------------------------------------------- эквалайзер

/// Фильтр второго порядка, нормированный на a0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coefficients {
    pub b0: f64,
    pub b1: f64,
    pub b2: f64,
    pub a1: f64,
    pub a2: f64,
}

impl Coefficients {
    /// Ничего не меняет.
    pub const IDENTITY: Coefficients = Coefficients {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
    };

    /// Полоса эквалайзера на частоте дискретизации `rate`, по формулам RBJ (Audio EQ Cookbook).
    /// Фильтры высоких и низких частот — Баттерворта (12 дБ на октаву), полки — с наклоном 1,
    /// ширина полосы и выреза — в октавах.
    pub fn band(band: &Band, rate: f64) -> Coefficients {
        // выше 0,48 частоты дискретизации фильтр уже не держит форму
        let f0 = f64::from(band.freq).clamp(1.0, 0.48 * rate);
        let w0 = 2.0 * PI * f0 / rate;
        let (sin, cos) = w0.sin_cos();
        let a = 10f64.powf(f64::from(band.gain_db) / 40.0);
        let by_width = sin * (LN_2 / 2.0 * f64::from(band.width) * w0 / sin).sinh();
        let butterworth = sin * std::f64::consts::FRAC_1_SQRT_2;
        let shelf = sin / 2.0 * std::f64::consts::SQRT_2;
        let root = 2.0 * a.sqrt();
        let [b0, b1, b2, a0, a1, a2] = match band.kind {
            BandKind::HighPass => {
                let alpha = butterworth;
                [
                    (1.0 + cos) / 2.0,
                    -(1.0 + cos),
                    (1.0 + cos) / 2.0,
                    1.0 + alpha,
                    -2.0 * cos,
                    1.0 - alpha,
                ]
            }
            BandKind::LowPass => {
                let alpha = butterworth;
                [
                    (1.0 - cos) / 2.0,
                    1.0 - cos,
                    (1.0 - cos) / 2.0,
                    1.0 + alpha,
                    -2.0 * cos,
                    1.0 - alpha,
                ]
            }
            BandKind::Notch => {
                let alpha = by_width;
                [1.0, -2.0 * cos, 1.0, 1.0 + alpha, -2.0 * cos, 1.0 - alpha]
            }
            BandKind::Peak => {
                let alpha = by_width;
                [
                    1.0 + alpha * a,
                    -2.0 * cos,
                    1.0 - alpha * a,
                    1.0 + alpha / a,
                    -2.0 * cos,
                    1.0 - alpha / a,
                ]
            }
            BandKind::LowShelf => {
                let alpha = shelf * root;
                [
                    a * ((a + 1.0) - (a - 1.0) * cos + alpha),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
                    a * ((a + 1.0) - (a - 1.0) * cos - alpha),
                    (a + 1.0) + (a - 1.0) * cos + alpha,
                    -2.0 * ((a - 1.0) + (a + 1.0) * cos),
                    (a + 1.0) + (a - 1.0) * cos - alpha,
                ]
            }
            BandKind::HighShelf => {
                let alpha = shelf * root;
                [
                    a * ((a + 1.0) + (a - 1.0) * cos + alpha),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
                    a * ((a + 1.0) + (a - 1.0) * cos - alpha),
                    (a + 1.0) - (a - 1.0) * cos + alpha,
                    2.0 * ((a - 1.0) - (a + 1.0) * cos),
                    (a + 1.0) - (a - 1.0) * cos - alpha,
                ]
            }
        };
        Coefficients {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        }
    }

    /// Усиление на частоте `freq`, дБ.
    pub fn response_db(&self, freq: f64, rate: f64) -> f64 {
        let w = 2.0 * PI * freq / rate;
        let (s1, c1) = w.sin_cos();
        let (s2, c2) = (2.0 * w).sin_cos();
        // числитель и знаменатель в точке e^{jw}
        let (nr, ni) = (
            self.b0 + self.b1 * c1 + self.b2 * c2,
            -(self.b1 * s1 + self.b2 * s2),
        );
        let (dr, di) = (1.0 + self.a1 * c1 + self.a2 * c2, -(self.a1 * s1 + self.a2 * s2));
        let power = (nr * nr + ni * ni) / (dr * dr + di * di);
        10.0 * power.max(1e-30).log10()
    }
}

/// Усиление всего эквалайзера на каждой из частот `freqs`, дБ: для графика в окне.
pub fn equalizer_response(eq: &Equalizer, rate: u32, freqs: &[f64]) -> Vec<f64> {
    let rate = f64::from(rate.max(1));
    let bands: Vec<Coefficients> = eq
        .bands
        .iter()
        .filter(|b| b.enabled)
        .map(|b| Coefficients::band(b, rate))
        .collect();
    freqs
        .iter()
        .map(|f| bands.iter().map(|c| c.response_db(*f, rate)).sum())
        .collect()
}

#[derive(Clone)]
struct EqStage {
    rate: f64,
    bands: Vec<Band>,
    coefficients: Vec<Coefficients>,
    /// Память фильтров: у каждой полосы по два числа на канал.
    state: Vec<[[f64; 2]; 2]>,
}

impl EqStage {
    fn new(eq: &Equalizer, rate: f64) -> EqStage {
        let mut stage = EqStage {
            rate,
            bands: Vec::new(),
            coefficients: Vec::new(),
            state: Vec::new(),
        };
        stage.update(eq);
        stage
    }

    /// Новые полосы. Память фильтров остаётся: звук не прерывается, пока полосу тянут мышью.
    fn update(&mut self, eq: &Equalizer) {
        if eq.bands == self.bands {
            return;
        }
        self.bands = eq.bands.clone();
        self.coefficients = self
            .bands
            .iter()
            .map(|b| {
                if b.enabled {
                    Coefficients::band(b, self.rate)
                } else {
                    Coefficients::IDENTITY
                }
            })
            .collect();
        self.state.resize(self.bands.len(), [[0.0; 2]; 2]);
    }

    fn process(&mut self, io: &mut [f32]) {
        for ((band, c), state) in self.bands.iter().zip(&self.coefficients).zip(&mut self.state) {
            if !band.enabled {
                continue;
            }
            for frame in io.chunks_exact_mut(2) {
                for (sample, z) in frame.iter_mut().zip(state.iter_mut()) {
                    let x = f64::from(*sample);
                    let y = c.b0 * x + z[0];
                    z[0] = c.b1 * x - c.a1 * y + z[1];
                    z[1] = c.b2 * x - c.a2 * y;
                    *sample = y as f32;
                }
            }
        }
    }
}

// ---------------------------------------------------------------- гейт

#[derive(Clone)]
struct GateStage {
    rate: f64,
    settings: Gate,
    /// Порог открытия и закрытия (на 3 дБ ниже), доля полной шкалы.
    open_at: f64,
    close_at: f64,
    /// Множитель закрытого гейта.
    floor: f64,
    attack: f64,
    release: f64,
    /// Затухание пикового уровня за сэмпл: уровень держится между пиками волны.
    decay: f64,
    hold: usize,
    level: f64,
    gain: f64,
    open: bool,
    held: usize,
    /// Для индикатора: наибольший пик и наименьший множитель с прошлого раза.
    seen_peak: f64,
    seen_gain: f64,
}

impl GateStage {
    fn new(gate: &Gate, rate: f64) -> GateStage {
        let mut stage = GateStage {
            rate,
            settings: *gate,
            open_at: 0.0,
            close_at: 0.0,
            floor: 0.0,
            attack: 0.0,
            release: 0.0,
            decay: (-1.0 / (0.01 * rate)).exp(),
            hold: 0,
            level: 0.0,
            gain: 0.0,
            open: false,
            held: 0,
            seen_peak: 0.0,
            seen_gain: 1.0,
        };
        stage.configure();
        // гейт начинает закрытым: первый же звук громче порога его откроет
        stage.gain = stage.floor;
        stage
    }

    /// Показания индикатора с прошлого раза: пик на входе и на сколько гейт убавлял звук.
    fn take_meter(&mut self) -> FxMeter {
        let meter = FxMeter {
            level_db: peak_db(self.seen_peak),
            reduction_db: -peak_db(self.seen_gain.max(1e-6)).min(0.0),
        };
        self.seen_peak = 0.0;
        self.seen_gain = 1.0;
        meter
    }

    fn configure(&mut self) {
        let g = self.settings;
        let per_sample = |ms: f32| 1.0 - (-1000.0 / (f64::from(ms).max(0.01) * self.rate)).exp();
        self.open_at = 10f64.powf(f64::from(g.threshold_db) / 20.0);
        self.close_at = 10f64.powf(f64::from(g.threshold_db - 3.0) / 20.0);
        self.floor = 10f64.powf(-f64::from(g.range_db) / 20.0);
        self.attack = per_sample(g.attack_ms);
        self.release = per_sample(g.release_ms);
        self.hold = (f64::from(g.hold_ms) / 1000.0 * self.rate).round() as usize;
    }

    fn update(&mut self, gate: &Gate) {
        if *gate != self.settings {
            self.settings = *gate;
            self.configure();
        }
    }

    fn process(&mut self, io: &mut [f32]) {
        for frame in io.chunks_exact_mut(2) {
            let peak = f64::from(frame[0].abs().max(frame[1].abs()));
            self.level = peak.max(self.level * self.decay);
            if self.level >= self.open_at {
                self.open = true;
                self.held = self.hold;
            } else if self.level < self.close_at {
                if self.held > 0 {
                    self.held -= 1;
                } else {
                    self.open = false;
                }
            }
            let target = if self.open { 1.0 } else { self.floor };
            let speed = if target > self.gain {
                self.attack
            } else {
                self.release
            };
            self.gain += (target - self.gain) * speed;
            self.seen_peak = self.seen_peak.max(peak);
            self.seen_gain = self.seen_gain.min(self.gain);
            for sample in frame.iter_mut() {
                *sample = (f64::from(*sample) * self.gain) as f32;
            }
        }
    }
}

// ---------------------------------------------------------------- шумоподавление

/// Длина окна спектра шумоподавления на частоте `rate`: около 43 мс.
pub fn noise_window(rate: u32) -> usize {
    if rate > 64_000 {
        4096
    } else if rate > 32_000 {
        2048
    } else {
        1024
    }
}

/// Окно анализа и сборки: корень из окна Ханна. Произведение двух — само окно Ханна, а такие
/// окна с шагом в четверть длины в сумме дают ровно 2.
fn sqrt_hann(n: usize) -> Vec<f64> {
    (0..n).map(|i| (PI * i as f64 / n as f64).sin()).collect()
}

/// Мощность полос спектра двух каналов, упакованных в одно комплексное преобразование
/// (левый — вещественная часть, правый — мнимая): среднее по каналам.
fn packed_power(re: &[f64], im: &[f64], k: usize) -> f64 {
    let n = re.len();
    let mirror = (n - k) % n;
    (re[k] * re[k] + im[k] * im[k] + re[mirror] * re[mirror] + im[mirror] * im[mirror]) / 4.0
}

/// Мощность шума в полосах спектра длины `n` на частоте `rate` по отпечатку, с порогом.
/// Отпечаток, снятый на другой частоте или другим окном, пересчитывается по частоте.
fn noise_bins(profile: &NoiseProfile, threshold_db: f32, n: usize, rate: f64) -> Vec<f64> {
    let source_n = profile.window().max(2);
    let source_rate = f64::from(profile.rate.max(1));
    let source_bin = source_rate / source_n as f64;
    // У одного и того же шума мощность полосы растёт с длиной окна и с частотой дискретизации:
    // полоса собирает шум со всего окна, а сэмпл — со всей ширины звука до половины частоты.
    let scale = n as f64 / source_n as f64 * rate / source_rate * 10f64.powf(f64::from(threshold_db) / 10.0);
    let last = profile.bins.len() - 1;
    (0..=n / 2)
        .map(|k| {
            let at = (k as f64 * rate / n as f64 / source_bin).min(last as f64);
            let i = (at.floor() as usize).min(last);
            let next = (i + 1).min(last);
            let share = at - i as f64;
            let db = f64::from(profile.bins[i]) * (1.0 - share) + f64::from(profile.bins[next]) * share;
            10f64.powf(db / 10.0) * scale
        })
        .collect()
}

#[derive(Clone)]
struct DenoiseStage {
    rate: f64,
    n: usize,
    hop: usize,
    window: Vec<f64>,
    settings: Denoise,
    /// Последние `n` сэмплов каждого канала по кругу.
    input: [Vec<f64>; 2],
    write: usize,
    /// Сколько сэмплов пришло после последнего окна.
    count: usize,
    /// Сборка: окна, сложенные внахлёст.
    acc: [Vec<f64>; 2],
    /// Готовые сэмплы: их отдаёт следующий шаг окна.
    ready: [Vec<f64>; 2],
    re: Vec<f64>,
    im: Vec<f64>,
    gains: Vec<f64>,
    smooth: Vec<f64>,
    /// Мощность шума по полосам; без отпечатка звук идёт как есть.
    noise: Option<Vec<f64>>,
    floor: f64,
    /// На сколько за окно множитель полосы идёт вниз к новому значению: шум уходит не рывком,
    /// и речь не «булькает».
    release: f64,
}

impl DenoiseStage {
    fn new(settings: &Denoise, rate: f64) -> DenoiseStage {
        let n = noise_window(rate as u32);
        let hop = n / 4;
        let mut stage = DenoiseStage {
            rate,
            n,
            hop,
            window: sqrt_hann(n),
            settings: settings.clone(),
            input: [vec![0.0; n], vec![0.0; n]],
            write: 0,
            count: 0,
            acc: [vec![0.0; n], vec![0.0; n]],
            ready: [vec![0.0; hop], vec![0.0; hop]],
            re: vec![0.0; n],
            im: vec![0.0; n],
            gains: vec![1.0; n / 2 + 1],
            smooth: vec![1.0; n / 2 + 1],
            noise: None,
            floor: 1.0,
            release: 1.0 - (-(hop as f64) / (0.08 * rate)).exp(),
        };
        stage.configure();
        stage
    }

    fn configure(&mut self) {
        self.floor = 10f64.powf(-f64::from(self.settings.reduction_db) / 20.0);
        self.noise = self
            .settings
            .profile
            .as_ref()
            .map(|p| noise_bins(p, self.settings.threshold_db, self.n, self.rate));
    }

    fn update(&mut self, settings: &Denoise) {
        if *settings != self.settings {
            self.settings = settings.clone();
            self.configure();
        }
    }

    fn latency(&self) -> usize {
        self.n
    }

    fn process(&mut self, io: &mut [f32]) {
        let (n, hop) = (self.n, self.hop);
        for frame in io.chunks_exact_mut(2) {
            // готовый сэмпл того же места в шаге окна: звук выходит ровно на окно позже
            let at = self.count;
            for (c, sample) in frame.iter_mut().enumerate() {
                self.input[c][self.write] = f64::from(*sample);
                *sample = self.ready[c][at] as f32;
            }
            self.write = (self.write + 1) % n;
            self.count += 1;
            if self.count == hop {
                self.count = 0;
                self.spectrum_step();
            }
        }
    }

    /// Окно: спектр последних `n` сэмплов, множители полос, обратно в звук и в сборку.
    fn spectrum_step(&mut self) {
        let (n, hop) = (self.n, self.hop);
        for i in 0..n {
            let at = (self.write + i) % n;
            self.re[i] = self.input[0][at] * self.window[i];
            self.im[i] = self.input[1][at] * self.window[i];
        }
        let half = n / 2;
        // без отпечатка окно идёт обратно как есть: спектр не нужен
        if let Some(noise) = &self.noise {
            fft(&mut self.re, &mut self.im);
            for (k, (gain, noise)) in self.gains.iter_mut().zip(noise).enumerate() {
                let power = packed_power(&self.re, &self.im, k);
                let target = if power > 0.0 {
                    (1.0 - noise / power).max(0.0).sqrt().max(self.floor)
                } else {
                    self.floor
                };
                if target > *gain {
                    *gain = target;
                } else {
                    *gain += (target - *gain) * self.release;
                }
            }
            // и соседние полосы сглаживают друг друга: одиночные всплески шума не «звенят»
            for k in 0..=half {
                let left = self.gains[k.saturating_sub(1)];
                let right = self.gains[(k + 1).min(half)];
                self.smooth[k] = (left + 2.0 * self.gains[k] + right) / 4.0;
            }
            for k in 0..=half {
                let g = self.smooth[k];
                self.re[k] *= g;
                self.im[k] *= g;
                if k > 0 && k < half {
                    self.re[n - k] *= g;
                    self.im[n - k] *= g;
                }
            }
            inverse_fft(&mut self.re, &mut self.im);
        }
        for c in 0..2 {
            let part = if c == 0 { &self.re } else { &self.im };
            let acc = &mut self.acc[c];
            for i in 0..n {
                acc[i] += part[i] * self.window[i] * 0.5;
            }
            self.ready[c].copy_from_slice(&acc[..hop]);
            acc.copy_within(hop.., 0);
            acc[n - hop..].fill(0.0);
        }
    }
}

/// Сбор отпечатка шума: средняя мощность полос спектра по всем полным окнам звука, который ему
/// дали. Окна те же, что у шумоподавления. Куски звука считаются каждый сам по себе: окно не
/// ложится на стык двух кусков, и щелчок на стыке в отпечаток не попадает. Окна полной тишины
/// (за краем записи) не считаются: шума в них нет.
pub struct NoiseLearner {
    n: usize,
    window: Vec<f64>,
    re: Vec<f64>,
    im: Vec<f64>,
    sum: Vec<f64>,
    count: usize,
}

impl NoiseLearner {
    /// Сбор на частоте `rate`.
    pub fn new(rate: u32) -> NoiseLearner {
        let n = noise_window(rate);
        NoiseLearner {
            n,
            window: sqrt_hann(n),
            re: vec![0.0; n],
            im: vec![0.0; n],
            sum: vec![0.0; n / 2 + 1],
            count: 0,
        }
    }

    /// Добавить кусок звука: пары «левый, правый».
    pub fn add(&mut self, stereo: &[f32]) {
        let (n, hop) = (self.n, self.n / 4);
        let frames = stereo.len() / 2;
        let mut start = 0;
        while start + n <= frames {
            for i in 0..n {
                self.re[i] = f64::from(stereo[2 * (start + i)]) * self.window[i];
                self.im[i] = f64::from(stereo[2 * (start + i) + 1]) * self.window[i];
            }
            start += hop;
            if self.re.iter().chain(&self.im).all(|v| *v == 0.0) {
                continue;
            }
            fft(&mut self.re, &mut self.im);
            for (k, s) in self.sum.iter_mut().enumerate() {
                *s += packed_power(&self.re, &self.im, k);
            }
            self.count += 1;
        }
    }

    /// Сколько окон вошло.
    pub fn windows(&self) -> usize {
        self.count
    }

    /// Мощность полос, дБ. `None` — не вошло ни одного окна.
    pub fn finish(&self) -> Option<Vec<f32>> {
        if self.count == 0 {
            return None;
        }
        Some(
            self.sum
                .iter()
                .map(|s| {
                    let power = s / self.count as f64;
                    if power > 0.0 {
                        (10.0 * power.log10()).max(SILENT_BIN_DB) as f32
                    } else {
                        SILENT_BIN_DB as f32
                    }
                })
                .collect(),
        )
    }
}

/// Полоса отпечатка, в которой не было ничего.
pub const SILENT_BIN_DB: f64 = -300.0;

/// Отпечаток шума по звуку `stereo` (пары «левый, правый») на частоте `rate`. `None` — звука
/// меньше одного окна.
pub fn noise_profile(stereo: &[f32], rate: u32) -> Option<Vec<f32>> {
    let mut learner = NoiseLearner::new(rate);
    learner.add(stereo);
    learner.finish()
}

/// Больше этого звука в отпечаток не берётся: дольше считать незачем.
pub const LEARN_MAX: Time = Time(30 * TICKS_PER_SECOND);

/// Снять отпечаток шума для шумоподавления `effect` на дорожке или на мастере по отрезкам ленты
/// `ranges`. Отпечаток снимается с того звука, который приходит на вход этого шумоподавления
/// (`Mixer::effect_input`), на частоте проекта. Отрезки, которые заходят друг на друга, считаются
/// один раз; больше 30 секунд звука не берётся.
pub fn learn_noise(
    project: &Project,
    bank: &SourceBank,
    chain: impl Into<ChainOf>,
    effect: EffectId,
    ranges: &[(Time, Time)],
) -> Result<NoiseProfile, String> {
    let chain = chain.into();
    if project.chain(chain).is_none() {
        return Err("такой дорожки нет".into());
    }
    if !matches!(
        project.effect(chain, effect).map(|e| &e.kind),
        Some(EffectKind::Denoise(_))
    ) {
        return Err("отпечаток шума снимает шумоподавление, а его в этой цепочке нет".into());
    }
    let rate = project.sample_rate.max(1);
    let mut spans: Vec<(Time, Time)> = ranges
        .iter()
        .map(|&(from, to)| (from.max(Time::ZERO), to))
        .filter(|(from, to)| to > from)
        .collect();
    spans.sort_by_key(|span| span.0);
    let mut merged: Vec<(Time, Time)> = Vec::new();
    for (from, to) in spans {
        match merged.last_mut() {
            Some(last) if from <= last.1 => last.1 = last.1.max(to),
            _ => merged.push((from, to)),
        }
    }
    let Some(&(first_from, _)) = merged.first() else {
        return Err("нет отрезка, с которого снять отпечаток".into());
    };
    let mut mixer = Mixer::new(rate);
    let mut learner = NoiseLearner::new(rate);
    let mut taken = Time::ZERO;
    // хоть один отрезок длиннее окна: окон нет, только если в отрезках тишина
    let mut whole_window = false;
    let mut sound = Vec::new();
    for (from, to) in merged {
        let to = to.min(from + (LEARN_MAX - taken));
        if to <= from {
            break;
        }
        let (first, last) = (from.to_frames_ceil(rate), to.to_frames_ceil(rate));
        whole_window |= last - first >= noise_window(rate) as i64;
        sound.clear();
        sound.resize((last - first).max(0) as usize * 2, 0.0);
        mixer.effect_input(project, bank, chain, effect, first, &mut sound);
        learner.add(&sound);
        taken += to - from;
    }
    let Some(bins) = learner.finish() else {
        if whole_window {
            return Err("в отрезке тишина: отпечаток снимают с паузы, где слышен только фон".into());
        }
        let ms = noise_window(rate) as f64 * 1000.0 / f64::from(rate);
        return Err(format!(
            "для отпечатка нужно хотя бы {} мс звука подряд",
            ms.ceil()
        ));
    };
    Ok(NoiseProfile {
        rate,
        bins,
        from: first_from,
        len: taken,
    })
}

// ---------------------------------------------------------------- цепочка

#[derive(Clone)]
enum Stage {
    Eq(EqStage),
    Denoise(Box<DenoiseStage>),
    Gate(GateStage),
    Compressor(CompressorStage),
    DeEsser(DeEsserStage),
    Limiter(Box<LimiterStage>),
    Reverb(Box<ReverbStage>),
}

impl Stage {
    fn new(kind: &EffectKind, rate: f64) -> Stage {
        match kind {
            EffectKind::Equalizer(eq) => Stage::Eq(EqStage::new(eq, rate)),
            EffectKind::Denoise(d) => Stage::Denoise(Box::new(DenoiseStage::new(d, rate))),
            EffectKind::Gate(g) => Stage::Gate(GateStage::new(g, rate)),
            EffectKind::Compressor(c) => Stage::Compressor(CompressorStage::new(c, rate)),
            EffectKind::DeEsser(d) => Stage::DeEsser(DeEsserStage::new(d, rate)),
            EffectKind::Limiter(l) => Stage::Limiter(Box::new(LimiterStage::new(l, rate))),
            EffectKind::Reverb(r) => Stage::Reverb(Box::new(ReverbStage::new(r, rate))),
        }
    }

    /// Та же ступень с чистой памятью.
    fn fresh(&self, rate: f64) -> Stage {
        match self {
            Stage::Eq(stage) => Stage::Eq(EqStage::new(
                &Equalizer {
                    bands: stage.bands.clone(),
                },
                rate,
            )),
            Stage::Denoise(stage) => Stage::Denoise(Box::new(DenoiseStage::new(&stage.settings, rate))),
            Stage::Gate(stage) => Stage::Gate(GateStage::new(&stage.settings, rate)),
            Stage::Compressor(stage) => Stage::Compressor(CompressorStage::new(&stage.settings, rate)),
            Stage::DeEsser(stage) => Stage::DeEsser(DeEsserStage::new(&stage.settings, rate)),
            Stage::Limiter(stage) => Stage::Limiter(Box::new(LimiterStage::new(&stage.settings, rate))),
            Stage::Reverb(stage) => Stage::Reverb(Box::new(ReverbStage::new(&stage.settings, rate))),
        }
    }

    fn same_kind(&self, kind: &EffectKind) -> bool {
        matches!(
            (self, kind),
            (Stage::Eq(_), EffectKind::Equalizer(_))
                | (Stage::Denoise(_), EffectKind::Denoise(_))
                | (Stage::Gate(_), EffectKind::Gate(_))
                | (Stage::Compressor(_), EffectKind::Compressor(_))
                | (Stage::DeEsser(_), EffectKind::DeEsser(_))
                | (Stage::Limiter(_), EffectKind::Limiter(_))
                | (Stage::Reverb(_), EffectKind::Reverb(_))
        )
    }

    fn update(&mut self, kind: &EffectKind) {
        match (self, kind) {
            (Stage::Eq(stage), EffectKind::Equalizer(eq)) => stage.update(eq),
            (Stage::Denoise(stage), EffectKind::Denoise(d)) => stage.update(d),
            (Stage::Gate(stage), EffectKind::Gate(g)) => stage.update(g),
            (Stage::Compressor(stage), EffectKind::Compressor(c)) => stage.update(c),
            (Stage::DeEsser(stage), EffectKind::DeEsser(d)) => stage.update(d),
            (Stage::Limiter(stage), EffectKind::Limiter(l)) => stage.update(l),
            (Stage::Reverb(stage), EffectKind::Reverb(r)) => stage.update(r),
            _ => {}
        }
    }

    fn latency(&self) -> usize {
        match self {
            Stage::Denoise(stage) => stage.latency(),
            Stage::Limiter(stage) => stage.latency(),
            Stage::Eq(_) | Stage::Gate(_) | Stage::Compressor(_) | Stage::DeEsser(_) | Stage::Reverb(_) => 0,
        }
    }

    /// Сколько звука перед местом пуска ступени нужно сверх обычной полсекунды, кадры: хвост
    /// ревербератора.
    fn tail(&self, rate: f64) -> usize {
        match self {
            Stage::Reverb(stage) => (stage.settings.tail().as_secs_f64() * rate).ceil() as usize,
            _ => 0,
        }
    }

    fn process(&mut self, io: &mut [f32]) {
        match self {
            Stage::Eq(stage) => stage.process(io),
            Stage::Denoise(stage) => stage.process(io),
            Stage::Gate(stage) => stage.process(io),
            Stage::Compressor(stage) => stage.process(io),
            Stage::DeEsser(stage) => stage.process(io),
            Stage::Limiter(stage) => stage.process(io),
            Stage::Reverb(stage) => stage.process(io),
        }
    }

    /// Показания индикатора ступени с прошлого раза. `None` — у эффекта индикатора нет.
    fn take_meter(&mut self) -> Option<FxMeter> {
        match self {
            Stage::Gate(stage) => Some(stage.take_meter()),
            Stage::Compressor(stage) => Some(stage.take_meter()),
            Stage::DeEsser(stage) => Some(stage.take_meter()),
            Stage::Limiter(stage) => Some(stage.take_meter()),
            Stage::Eq(_) | Stage::Denoise(_) | Stage::Reverb(_) => None,
        }
    }
}

/// Цепочка эффектов дорожки или мастера: включённые эффекты по порядку, с их памятью.
#[derive(Clone)]
pub struct Chain {
    rate: f64,
    stages: Vec<(EffectId, Stage)>,
    /// Кадр выхода, с которого цепочка ждёт следующий блок. `None` — цепочка только что
    /// собрана, и звук через неё ещё не шёл.
    next: Option<i64>,
}

impl Chain {
    /// Цепочка из включённых эффектов `effects` на частоте `rate`.
    pub fn new<'a>(effects: impl IntoIterator<Item = &'a Effect>, rate: u32) -> Chain {
        let rate = f64::from(rate.max(1));
        Chain {
            rate,
            stages: effects
                .into_iter()
                .filter(|e| e.enabled)
                .map(|e| (e.id, Stage::new(&e.kind, rate)))
                .collect(),
            next: None,
        }
    }

    /// Те же включённые эффекты в том же порядке: цепочку можно не собирать заново.
    pub fn fits<'a>(&self, effects: impl IntoIterator<Item = &'a Effect>) -> bool {
        let mut stages = self.stages.iter();
        for effect in effects.into_iter().filter(|e| e.enabled) {
            match stages.next() {
                Some((id, stage)) if *id == effect.id && stage.same_kind(&effect.kind) => {}
                _ => return false,
            }
        }
        stages.next().is_none()
    }

    /// Новые настройки тех же эффектов. Память эффектов остаётся.
    pub fn update<'a>(&mut self, effects: impl IntoIterator<Item = &'a Effect>) {
        for (effect, (_, stage)) in effects.into_iter().filter(|e| e.enabled).zip(&mut self.stages) {
            stage.update(&effect.kind);
        }
    }

    /// Задержка всей цепочки, кадры.
    pub fn latency(&self) -> usize {
        self.stages.iter().map(|(_, s)| s.latency()).sum()
    }

    /// На скольких кадрах звука перед местом пуска цепочка разгоняется, когда начинается
    /// заново: полсекунды и хвосты ревербераторов. `tail_max` — сколько кадров хвостов брать
    /// самое большее: с ним пуск быстрее, но отзвук звука, который был раньше, слышен не весь.
    pub fn warm(&self, tail_max: Option<usize>) -> usize {
        let tails = self.stages.iter().map(|(_, s)| s.tail(self.rate)).sum::<usize>();
        (self.rate / 2.0) as usize + tail_max.map_or(tails, |max| tails.min(max))
    }

    /// Показания индикаторов эффектов с прошлого раза: гейта, компрессора, де-эссера и лимитера.
    pub fn take_meters(&mut self, mut each: impl FnMut(EffectId, FxMeter)) {
        for (id, stage) in &mut self.stages {
            if let Some(meter) = stage.take_meter() {
                each(*id, meter);
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.stages.is_empty()
    }

    /// Пропустить через цепочку звук (пары «левый, правый»).
    pub fn process(&mut self, io: &mut [f32]) {
        for (_, stage) in &mut self.stages {
            stage.process(io);
        }
    }

    /// С какого кадра выхода цепочка ждёт следующий блок.
    pub fn next(&self) -> Option<i64> {
        self.next
    }

    pub fn set_next(&mut self, frame: i64) {
        self.next = Some(frame);
    }

    /// Начать заново: память эффектов чистая, настройки те же.
    pub fn restart(&mut self) {
        for (_, stage) in &mut self.stages {
            *stage = stage.fresh(self.rate);
        }
        self.next = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disabled_or_flat_band_passes_the_sound_unchanged() {
        let flat = Band::new(BandKind::Peak, 1000.0);
        let c = Coefficients::band(&flat, 48_000.0);
        for f in [50.0, 1000.0, 15_000.0] {
            assert!(c.response_db(f, 48_000.0).abs() < 1e-9);
        }
        assert_eq!(Coefficients::IDENTITY.response_db(1000.0, 48_000.0), 0.0);
    }

    #[test]
    fn the_noise_bins_of_the_same_window_are_the_profile_itself() {
        let profile = NoiseProfile {
            rate: 48_000,
            bins: (0..1025).map(|k| -60.0 - k as f32 * 0.02).collect(),
            from: Default::default(),
            len: Default::default(),
        };
        let bins = noise_bins(&profile, 0.0, 2048, 48_000.0);
        assert_eq!(bins.len(), 1025);
        for (k, power) in bins.iter().enumerate() {
            let db = 10.0 * power.log10();
            assert!((db - f64::from(profile.bins[k])).abs() < 1e-4, "полоса {k}");
        }
        // порог +6 дБ поднимает всю линию
        let raised = noise_bins(&profile, 6.0, 2048, 48_000.0);
        assert!((10.0 * (raised[10] / bins[10]).log10() - 6.0).abs() < 1e-3);
        // окно вдвое длиннее: полос вдвое больше, мощность каждой вдвое выше
        let long = noise_bins(&profile, 0.0, 4096, 48_000.0);
        assert_eq!(long.len(), 2049);
        assert!((long[20] / bins[10] - 2.0).abs() < 1e-3);
        // полоса между полосами отпечатка берёт уровень по прямой между ними
        let between = 10.0 * (long[21] / 2.0).log10();
        assert!((between - (-60.0 - 10.5 * 0.02)).abs() < 1e-4, "{between}");
    }
}
