//! Измерение звука: что на самом деле получилось в файле.
//!
//! Запись читается потоком, за один проход считаются:
//!
//! - пик по сэмплам и истинный пик (между сэмплами, четырёхкратная передискретизация, как в
//!   ITU-R BS.1770-4);
//! - перегруз: сэмплы на полной шкале и пробеги из двух и более таких подряд;
//! - громкость по ITU-R BS.1770-4 и EBU R 128: интегральная с абсолютным и относительным
//!   гейтами, наибольшие кратковременная (3 с) и моментальная (400 мс), диапазон громкости LRA
//!   (EBU Tech 3342);
//! - тишина в начале и в конце, уровень фона, постоянная составляющая, уровень каждого канала,
//!   похожесть каналов, уровень по секундам;
//! - щелчки: разрывы волны на стыках (жёсткий разрез без фейда, начало без фейда).
//!
//! Способ измерения тот же, что в приложении MixPilot (курс «Звукоредактор»), вплоть до размера
//! блока: отчёты обеих программ можно сравнивать число в число. Коэффициенты K-взвешивания
//! считаются по формулам библиотеки libebur128 (лицензия MIT) для любой частоты дискретизации и
//! на 48 кГц совпадают с табличными из стандарта.
//!
//! Чего здесь пока нет: гула сети, звона микрофона и доли речевой полосы. Они нужны урокам про
//! шум и появятся вместе с ними.

use crate::wav::WavFile;
use std::f64::consts::PI;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

/// Сколько сэмплов на полной шкале подряд считаются одним перегрузом: так его считают пульты и
/// звуковые редакторы.
pub const CLIP_RUN: u32 = 2;

/// Сколько мест щелчков запоминается.
const CLICK_TIMES: usize = 50;

/// Пороги измерения. Обычные значения даёт `Default`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeasureOptions {
    /// Порог тишины, дБFS.
    pub silence_db: f64,
    /// Порог перегруза, доля полной шкалы.
    pub clip_level: f64,
    /// Щелчок: скачок между соседними сэмплами во столько раз больше местного уровня таких
    /// скачков…
    pub click_ratio: f64,
    /// …не меньше этой доли полной шкалы (защита от шума)…
    pub click_min_step: f64,
    /// …не меньше этой доли уровня записи и половины местного уровня за полсекунды вокруг:
    /// порог идёт за уровнем, поэтому общее усиление счёт не меняет, а разрыв в паузе,
    /// которого не слышно, не считается…
    pub click_rel_step: f64,
    /// …и во столько раз больше соседних скачков: разрыв сидит между двумя сэмплами, а не
    /// растянут на несколько, как резкая согласная.
    pub click_isolation: f64,
}

impl Default for MeasureOptions {
    fn default() -> Self {
        MeasureOptions {
            silence_db: -60.0,
            clip_level: 0.9999,
            click_ratio: 8.0,
            click_min_step: 0.002,
            click_rel_step: 0.25,
            click_isolation: 2.5,
        }
    }
}

/// Что получилось в звуке. Уровни в децибелах; у тишины они равны минус бесконечности.
#[derive(Debug, Clone, PartialEq)]
pub struct Measure {
    pub sample_rate: u32,
    pub channels: u16,
    /// Длина в кадрах.
    pub frames: u64,
    /// Пик по сэмплам, дБFS.
    pub sample_peak_db: f64,
    /// Истинный пик, dBTP: наибольшее значение волны между сэмплами.
    pub true_peak_db: f64,
    /// Сэмплов на полной шкале по всем каналам.
    pub clipped_samples: u64,
    /// Перегрузов: пробегов из `CLIP_RUN` и более сэмплов на полной шкале подряд.
    pub clip_runs: u64,
    /// Интегральная громкость, LUFS.
    pub lufs_integrated: f64,
    /// Наибольшая моментальная громкость (окно 400 мс), LUFS.
    pub lufs_momentary_max: f64,
    /// Наибольшая кратковременная громкость (окно 3 с), LUFS.
    pub lufs_short_term_max: f64,
    /// Диапазон громкости LRA, LU.
    pub loudness_range: f64,
    /// Секунд тишины в начале.
    pub leading_silence: f64,
    /// Секунд тишины в конце.
    pub trailing_silence: f64,
    /// Уровень фона, дБFS: десятая часть самых тихих окон по 100 мс между началом и концом
    /// сигнала.
    pub noise_floor_db: f64,
    /// Постоянная составляющая каждого канала, доля полной шкалы.
    pub dc_offset: Vec<f64>,
    /// Уровень по секундам (все каналы вместе), дБFS.
    pub segment_rms_db: Vec<f64>,
    /// Щелчков по всем каналам; разрывы ближе 5 мс друг к другу считаются одним.
    pub clicks: usize,
    /// Где они, секунды от начала (первые пятьдесят).
    pub click_times: Vec<f64>,
    /// Уровень каждого канала за всю запись, дБFS.
    pub channel_rms_db: Vec<f64>,
    /// Похожесть первых двух каналов от −1 до 1: единица — каналы одинаковые. У записи с
    /// одним каналом единица.
    pub correlation: f64,
}

impl Measure {
    /// Длина в секундах.
    pub fn duration(&self) -> f64 {
        self.frames as f64 / self.sample_rate.max(1) as f64
    }

    /// Разброс уровня по секундам, дБ: между тихими и громкими секундами среди тех, где есть
    /// сигнал (громче −50 дБFS).
    pub fn rms_spread(&self) -> f64 {
        let mut loud: Vec<f64> = self
            .segment_rms_db
            .iter()
            .copied()
            .filter(|v| *v > -50.0)
            .collect();
        if loud.len() < 2 {
            return 0.0;
        }
        loud.sort_by(f64::total_cmp);
        let at = |p: f64| loud[(((loud.len() - 1) as f64 * p).round() as usize).min(loud.len() - 1)];
        at(0.9) - at(0.1)
    }
}

fn db(linear: f64) -> f64 {
    if linear > 0.0 {
        20.0 * linear.log10()
    } else {
        f64::NEG_INFINITY
    }
}

fn db_power(power: f64) -> f64 {
    if power > 0.0 {
        10.0 * power.log10()
    } else {
        f64::NEG_INFINITY
    }
}

// ---- фильтры ----

#[derive(Debug, Clone, Copy, PartialEq)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

/// Два каскада K-взвешивания для частоты дискретизации `rate`: полка +4 дБ на высоких и фильтр
/// высоких частот.
fn k_weighting(rate: f64) -> (Biquad, Biquad) {
    let (f0, gain, q) = (1681.974450955533, 3.999843853973347, 0.7071752369554196);
    let k = (PI * f0 / rate).tan();
    let vh = 10f64.powf(gain / 20.0);
    let vb = vh.powf(0.4996667741545416);
    let a0 = 1.0 + k / q + k * k;
    let shelf = Biquad {
        b0: (vh + vb * k / q + k * k) / a0,
        b1: 2.0 * (k * k - vh) / a0,
        b2: (vh - vb * k / q + k * k) / a0,
        a1: 2.0 * (k * k - 1.0) / a0,
        a2: (1.0 - k / q + k * k) / a0,
    };
    let (f1, q1) = (38.13547087602444, 0.5003270373238773);
    let k1 = (PI * f1 / rate).tan();
    let d = 1.0 + k1 / q1 + k1 * k1;
    let highpass = Biquad {
        b0: 1.0,
        b1: -2.0,
        b2: 1.0,
        a1: 2.0 * (k1 * k1 - 1.0) / d,
        a2: (1.0 - k1 / q1 + k1 * k1) / d,
    };
    (shelf, highpass)
}

/// Фильтр второго порядка с памятью между блоками (транспонированная прямая форма II).
struct Filter {
    c: Biquad,
    z1: f64,
    z2: f64,
}

impl Filter {
    fn new(c: Biquad) -> Filter {
        Filter { c, z1: 0.0, z2: 0.0 }
    }

    fn run(&mut self, input: &[f64], out: &mut [f64]) {
        let Biquad { b0, b1, b2, a1, a2 } = self.c;
        let (mut z1, mut z2) = (self.z1, self.z2);
        for (x, y) in input.iter().zip(out.iter_mut()) {
            let value = b0 * x + z1;
            z1 = b1 * x - a1 * value + z2;
            z2 = b2 * x - a2 * value;
            *y = value;
        }
        self.z1 = z1;
        self.z2 = z2;
    }
}

// ---- истинный пик ----

/// Отводов фильтра истинного пика на одну фазу.
const TAPS: usize = 12;
/// Во сколько раз передискретизация.
const PHASES: usize = 4;

/// Фильтр истинного пика: четырёхкратная интерполяция, 48 отводов, окно Блэкмана. Каждая фаза
/// нормирована на единичное усиление.
fn true_peak_taps() -> [[f64; TAPS]; PHASES] {
    let n = TAPS * PHASES;
    let center = (n - 1) as f64 / 2.0;
    let h: Vec<f64> = (0..n)
        .map(|i| {
            let x = (i as f64 - center) / PHASES as f64;
            let sinc = if x == 0.0 { 1.0 } else { (PI * x).sin() / (PI * x) };
            let t = i as f64 / (n - 1) as f64;
            sinc * (0.42 - 0.5 * (2.0 * PI * t).cos() + 0.08 * (4.0 * PI * t).cos())
        })
        .collect();
    let mut phases = [[0.0; TAPS]; PHASES];
    for (p, taps) in phases.iter_mut().enumerate() {
        for (m, tap) in taps.iter_mut().enumerate() {
            *tap = h[p + PHASES * m];
        }
        let sum: f64 = taps.iter().sum();
        for tap in taps.iter_mut() {
            *tap /= sum;
        }
    }
    phases
}

struct TruePeak {
    history: [f64; TAPS],
    pos: usize,
    max: f64,
}

impl TruePeak {
    fn new() -> TruePeak {
        TruePeak {
            history: [0.0; TAPS],
            pos: 0,
            max: 0.0,
        }
    }

    /// Волна между сэмплами считается только там, где сигнал громче −20 дБFS: тише истинный
    /// пик наибольшим всё равно не станет.
    fn run(&mut self, taps: &[[f64; TAPS]; PHASES], block: &[f64]) {
        // сколько ещё сэмплов считать после последнего громкого
        let mut loud = 0;
        for &x in block {
            self.history[self.pos] = x;
            self.pos = (self.pos + 1) % TAPS;
            if !(-0.1..=0.1).contains(&x) {
                loud = TAPS;
            }
            if loud == 0 {
                continue;
            }
            loud -= 1;
            for phase in taps {
                // отводы идут от самого свежего сэмпла к старым
                let mut k = self.pos;
                let mut acc = 0.0;
                for tap in phase {
                    k = if k == 0 { TAPS - 1 } else { k - 1 };
                    acc += tap * self.history[k];
                }
                self.max = self.max.max(acc.abs());
            }
        }
    }
}

// ---- щелчки ----

/// Ищет разрывы волны в одном канале.
///
/// Щелчок от жёсткого разреза — это скачок между соседними сэмплами, которого в самом сигнале
/// нет: разность `x[n] − x[n−1]` в этом месте во много раз больше своего местного уровня
/// (окно ±10 мс без ±1 мс вокруг самого скачка). Речь и музыка такого не дают: у них разность
/// меняется плавно, а удары и взрывные согласные длятся миллисекунды и сами поднимают местный
/// уровень. Фейд и кроссфейд размазывают скачок по сотням сэмплов, и щелчка нет.
///
/// Работает потоком: хвост предыдущего блока переносится, чтобы у каждого места было окно с
/// обеих сторон.
struct ClickDetector {
    /// Половина окна, в котором считается местный уровень.
    window: usize,
    /// Половина зазора вокруг самого скачка.
    gap: usize,
    ratio: f64,
    min_step: f64,
    isolation: f64,
    carry: Vec<f64>,
    work: Vec<f64>,
    diff: Vec<f64>,
    /// Накопленная сумма квадратов разностей: сумма по окну берётся за два обращения.
    energy: Vec<f64>,
    /// Найденные места (номер кадра от начала записи) и величина скачка в каждом. Пороги по
    /// уровню записи применяются позже, когда уровень известен.
    hits: Vec<(u64, f64)>,
}

impl ClickDetector {
    fn new(rate: u32, options: &MeasureOptions) -> ClickDetector {
        let rate = rate as f64;
        ClickDetector {
            window: ((rate * 0.01).round() as usize).max(8),
            gap: ((rate * 0.001).round() as usize).max(1),
            ratio: options.click_ratio,
            min_step: options.click_min_step,
            isolation: options.click_isolation,
            carry: Vec::new(),
            work: Vec::new(),
            diff: Vec::new(),
            energy: Vec::new(),
            hits: Vec::new(),
        }
    }

    /// `block` — очередной блок канала, `first_frame` — номер его первого кадра в записи.
    fn run(&mut self, block: &[f64], first_frame: u64) {
        let (window, gap) = (self.window, self.gap);
        let carried = self.carry.len();
        self.work.clear();
        self.work.extend_from_slice(&self.carry);
        self.work.extend_from_slice(block);
        let len = self.work.len();
        self.diff.clear();
        self.diff.resize(len.max(1), 0.0);
        self.energy.clear();
        self.energy.resize(len + 1, 0.0);
        for i in 1..len {
            let step = self.work[i] - self.work[i - 1];
            self.diff[i] = step;
            self.energy[i + 1] = self.energy[i] + step * step;
        }
        let count = (2 * (window - gap)) as f64;
        let ratio2 = self.ratio * self.ratio;
        for i in window..len.saturating_sub(window) {
            let step = self.diff[i].abs();
            if step < self.min_step {
                continue;
            }
            let around = (self.energy[i + window + 1] - self.energy[i - window])
                - (self.energy[i + gap + 1] - self.energy[i - gap]);
            if step * step <= ratio2 * (around / count) {
                continue;
            }
            let neighbours = self.diff[i - 1].abs().max(self.diff[i + 1].abs());
            if step >= self.isolation * neighbours {
                self.hits.push((first_frame + i as u64 - carried as u64, step));
            }
        }
        // места в последних `window` сэмплах ещё не проверены: они проверятся со следующим блоком
        let keep = (2 * window).min(len);
        self.carry.clear();
        self.carry.extend_from_slice(&self.work[len - keep..]);
    }
}

// ---- громкость ----

/// Вес канала в сумме громкости: фронтальные 1, низкочастотный 0, тыловые 1,41. У моно и
/// стерео просто 1.
fn channel_weight(channel: usize, channels: usize) -> f64 {
    if channels < 5 {
        1.0
    } else if channel == 3 {
        0.0
    } else if channel >= 4 {
        1.41
    } else {
        1.0
    }
}

/// Значение на доле `p` отсортированного ряда, с интерполяцией между соседями.
fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NEG_INFINITY;
    }
    let k = (sorted.len() - 1) as f64 * p;
    let (lo, hi) = (k.floor() as usize, k.ceil() as usize);
    sorted[lo] + (sorted[hi] - sorted[lo]) * (k - lo as f64)
}

/// Средняя взвешенная мощность блоков из `span` окон по 100 мс, с шагом в одно окно.
fn block_powers(hop_energy: &[Vec<f64>], hop_len: usize, span: usize, weights: &[f64]) -> Vec<f64> {
    let hops = hop_energy.first().map_or(0, Vec::len);
    (span.saturating_sub(1)..hops)
        .map(|last| {
            let mut sum = 0.0;
            for (energy, weight) in hop_energy.iter().zip(weights) {
                let block: f64 = energy[last + 1 - span..=last].iter().sum();
                sum += weight * (block / (span * hop_len) as f64);
            }
            sum
        })
        .collect()
}

fn loudness(power: f64) -> f64 {
    -0.691 + db_power(power)
}

/// Интегральная громкость: блоки по 400 мс, абсолютный гейт −70 LUFS и относительный −10 LU от
/// среднего по блокам, прошедшим абсолютный.
fn gated_integrated(hop_energy: &[Vec<f64>], hop_len: usize, weights: &[f64]) -> f64 {
    let powers = block_powers(hop_energy, hop_len, 4, weights);
    let mean = |values: &[f64]| values.iter().sum::<f64>() / values.len() as f64;
    let heard: Vec<f64> = powers.iter().copied().filter(|p| loudness(*p) > -70.0).collect();
    if heard.is_empty() {
        return f64::NEG_INFINITY;
    }
    let gate = loudness(mean(&heard)) - 10.0;
    let passed: Vec<f64> = heard.into_iter().filter(|p| loudness(*p) > gate).collect();
    if passed.is_empty() {
        return f64::NEG_INFINITY;
    }
    loudness(mean(&passed))
}

/// Диапазон громкости по EBU Tech 3342: кратковременная громкость, абсолютный гейт −70 LUFS,
/// относительный −20 LU, разница между 95-й и 10-й долями.
fn loudness_range(short_term: &[f64]) -> f64 {
    let heard: Vec<f64> = short_term.iter().copied().filter(|v| *v > -70.0).collect();
    if heard.len() < 2 {
        return 0.0;
    }
    let mean_power = heard.iter().map(|v| 10f64.powf(v / 10.0)).sum::<f64>() / heard.len() as f64;
    let gate = db_power(mean_power) - 20.0;
    let mut passed: Vec<f64> = heard.into_iter().filter(|v| *v > gate).collect();
    if passed.len() < 2 {
        return 0.0;
    }
    passed.sort_by(f64::total_cmp);
    percentile(&passed, 0.95) - percentile(&passed, 0.10)
}

/// Окна равной длины: средняя мощность звука в каждом.
struct Windows {
    len: usize,
    acc: f64,
    count: usize,
    done: Vec<f64>,
}

impl Windows {
    fn new(len: usize) -> Windows {
        Windows {
            len: len.max(1),
            acc: 0.0,
            count: 0,
            done: Vec::new(),
        }
    }

    #[inline]
    fn push(&mut self, power: f64) {
        self.acc += power;
        self.count += 1;
        if self.count == self.len {
            self.flush();
        }
    }

    /// Закрыть неполное последнее окно.
    fn flush(&mut self) {
        if self.count > 0 {
            self.done.push(self.acc / self.count as f64);
            self.acc = 0.0;
            self.count = 0;
        }
    }
}

// ---- измеритель ----

/// Измеритель: принимает звук кусками любой длины, в конце отдаёт `Measure`.
pub struct Meter {
    rate: u32,
    channels: usize,
    options: MeasureOptions,
    /// Кадров в окне 100 мс.
    hop_len: usize,
    /// Кадров в блоке, которым звук уходит в счёт: секунда.
    block_len: usize,
    /// Недобранный блок: по вектору на канал.
    block: Vec<Vec<f64>>,
    /// Сколько кадров уже посчитано.
    frames: u64,
    taps: [[f64; TAPS]; PHASES],
    shelf: Vec<Filter>,
    highpass: Vec<Filter>,
    true_peak: Vec<TruePeak>,
    clicks: Vec<ClickDetector>,
    /// Энергия K-взвешенного сигнала по окнам 100 мс, по каналам.
    hop_energy: Vec<Vec<f64>>,
    /// Длина текущего пробега сэмплов на полной шкале, по каналам.
    clip_run: Vec<u32>,
    sum: Vec<f64>,
    squares: Vec<f64>,
    /// Сумма произведений первых двух каналов.
    cross: f64,
    sample_peak: f64,
    clipped: u64,
    clip_runs: u64,
    /// Окна 10 мс: по ним ищется тишина в начале и в конце.
    silence: Windows,
    /// Окна 100 мс: по ним считается фон и местный уровень для щелчков.
    floor: Windows,
    /// Окна в секунду.
    seconds: Windows,
    scratch: Vec<f64>,
    weighted: Vec<f64>,
}

impl Meter {
    pub fn new(sample_rate: u32, channels: u16) -> Meter {
        Meter::with_options(sample_rate, channels, MeasureOptions::default())
    }

    pub fn with_options(sample_rate: u32, channels: u16, options: MeasureOptions) -> Meter {
        let rate = sample_rate.max(1);
        let channels = channels.max(1) as usize;
        let hop_len = ((rate as f64 / 10.0).round() as usize).max(1);
        let block_len = hop_len * 10;
        let (shelf, highpass) = k_weighting(rate as f64);
        let per_channel = |make: &dyn Fn() -> Filter| (0..channels).map(|_| make()).collect();
        Meter {
            rate,
            channels,
            options,
            hop_len,
            block_len,
            block: vec![Vec::with_capacity(block_len); channels],
            frames: 0,
            taps: true_peak_taps(),
            shelf: per_channel(&|| Filter::new(shelf)),
            highpass: per_channel(&|| Filter::new(highpass)),
            true_peak: (0..channels).map(|_| TruePeak::new()).collect(),
            clicks: (0..channels)
                .map(|_| ClickDetector::new(rate, &options))
                .collect(),
            hop_energy: vec![Vec::new(); channels],
            clip_run: vec![0; channels],
            sum: vec![0.0; channels],
            squares: vec![0.0; channels],
            cross: 0.0,
            sample_peak: 0.0,
            clipped: 0,
            clip_runs: 0,
            silence: Windows::new((rate as f64 / 100.0).round() as usize),
            floor: Windows::new(hop_len),
            seconds: Windows::new(rate as usize),
            scratch: vec![0.0; block_len],
            weighted: vec![0.0; block_len],
        }
    }

    /// Добавить звук: сэмплы подряд, в каждом кадре по одному на канал. В куске должно быть
    /// целое число кадров: неполный кадр в его конце отбрасывается.
    pub fn push(&mut self, interleaved: &[f32]) {
        for frame in interleaved.chunks_exact(self.channels) {
            for (channel, &sample) in self.block.iter_mut().zip(frame) {
                channel.push(sample as f64);
            }
            if self.block[0].len() == self.block_len {
                self.count_block();
            }
        }
    }

    /// Посчитать набранный блок.
    fn count_block(&mut self) {
        let n = self.block[0].len();
        if n == 0 {
            return;
        }
        let first = self.frames;
        for c in 0..self.channels {
            let x = &self.block[c];
            // пик, перегруз, суммы
            let mut run = self.clip_run[c];
            for &v in x {
                let level = v.abs();
                self.sample_peak = self.sample_peak.max(level);
                self.sum[c] += v;
                self.squares[c] += v * v;
                if level >= self.options.clip_level {
                    self.clipped += 1;
                    run += 1;
                    if run == CLIP_RUN {
                        self.clip_runs += 1;
                    }
                } else {
                    run = 0;
                }
            }
            self.clip_run[c] = run;
            self.true_peak[c].run(&self.taps, x);
            self.clicks[c].run(x, first);
            // K-взвешивание и энергия по окнам 100 мс
            self.shelf[c].run(x, &mut self.scratch[..n]);
            self.highpass[c].run(&self.scratch[..n], &mut self.weighted[..n]);
            let energy = &mut self.hop_energy[c];
            for (i, w) in self.weighted[..n].iter().enumerate() {
                let hop = ((first + i as u64) / self.hop_len as u64) as usize;
                if hop >= energy.len() {
                    energy.resize(hop + 1, 0.0);
                }
                energy[hop] += w * w;
            }
        }
        if self.channels > 1 {
            for (l, r) in self.block[0].iter().zip(&self.block[1]) {
                self.cross += l * r;
            }
        }
        // тишина, фон и секунды считаются по средней мощности каналов
        for i in 0..n {
            let power = self.block.iter().map(|x| x[i] * x[i]).sum::<f64>() / self.channels as f64;
            self.silence.push(power);
            self.floor.push(power);
            self.seconds.push(power);
        }
        self.frames += n as u64;
        for channel in &mut self.block {
            channel.clear();
        }
    }

    /// Закончить измерение.
    pub fn finish(mut self) -> Measure {
        self.count_block();
        self.silence.flush();
        self.floor.flush();
        self.seconds.flush();
        let rate = self.rate as f64;
        let frames = self.frames;
        let length = frames as f64 / rate;

        // тишина в начале и в конце
        let silent = 10f64.powf(self.options.silence_db / 10.0);
        let window = self.silence.len as f64;
        let leading = match self.silence.done.iter().position(|p| *p > silent) {
            Some(first) => first as f64 * window / rate,
            None => length,
        };
        let trailing = match self.silence.done.iter().rposition(|p| *p > silent) {
            Some(last) => ((frames as f64 - (last + 1) as f64 * window) / rate).max(0.0),
            None => length,
        };

        // фон: десятая доля самых тихих окон 100 мс внутри сигнала
        let floor = &self.floor.done;
        let from = ((leading * 10.0).floor() as usize).min(floor.len());
        let to = floor
            .len()
            .saturating_sub((trailing * 10.0).floor() as usize)
            .max(from);
        let mut inner: Vec<f64> = floor[from..to].iter().copied().filter(|p| *p > 0.0).collect();
        inner.sort_by(f64::total_cmp);
        let noise_floor_db = if inner.is_empty() {
            f64::NEG_INFINITY
        } else {
            db_power(percentile(&inner, 0.1))
        };

        // щелчки: скачок должен быть заметен рядом с уровнем записи и с местным уровнем
        let inner_mean = if inner.is_empty() {
            0.0
        } else {
            inner.iter().sum::<f64>() / inner.len() as f64
        };
        let global = self.options.click_rel_step * inner_mean.sqrt();
        let hop_len = self.hop_len as u64;
        let local_rms = |frame: u64| {
            let hop = (frame / hop_len) as usize;
            let around = &floor[hop.saturating_sub(5).min(floor.len())..(hop + 6).min(floor.len())];
            if around.is_empty() {
                0.0
            } else {
                (around.iter().sum::<f64>() / around.len() as f64).sqrt()
            }
        };
        let mut hits: Vec<u64> = self
            .clicks
            .iter()
            .flat_map(|detector| detector.hits.iter())
            .filter(|(frame, step)| *step >= global && *step >= 0.5 * local_rms(*frame))
            .map(|(frame, _)| *frame)
            .collect();
        hits.sort_unstable();
        // разрывы ближе 5 мс друг к другу — один щелчок (стык виден в обоих каналах)
        let merge = (rate * 0.005).round() as u64;
        let mut clicks: Vec<u64> = Vec::new();
        for hit in hits {
            if clicks.last().is_none_or(|last| hit - last > merge) {
                clicks.push(hit);
            }
        }

        // громкость
        let weights: Vec<f64> = (0..self.channels)
            .map(|c| channel_weight(c, self.channels))
            .collect();
        let loudest = |span: usize| {
            block_powers(&self.hop_energy, self.hop_len, span, &weights)
                .into_iter()
                .map(loudness)
                .collect::<Vec<f64>>()
        };
        let momentary = loudest(4);
        let short_term = loudest(30);
        let highest = |values: &[f64]| values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let true_peak = self
            .true_peak
            .iter()
            .map(|t| t.max)
            .fold(self.sample_peak, f64::max);
        let per_frame = |total: f64| if frames > 0 { total / frames as f64 } else { 0.0 };

        Measure {
            sample_rate: self.rate,
            channels: self.channels as u16,
            frames,
            sample_peak_db: db(self.sample_peak),
            true_peak_db: db(true_peak),
            clipped_samples: self.clipped,
            clip_runs: self.clip_runs,
            lufs_integrated: gated_integrated(&self.hop_energy, self.hop_len, &weights),
            lufs_momentary_max: highest(&momentary),
            lufs_short_term_max: highest(&short_term),
            loudness_range: loudness_range(&short_term),
            leading_silence: leading,
            trailing_silence: trailing,
            noise_floor_db,
            dc_offset: self.sum.iter().map(|s| per_frame(*s)).collect(),
            segment_rms_db: self.seconds.done.iter().map(|p| db_power(*p)).collect(),
            clicks: clicks.len(),
            click_times: clicks
                .iter()
                .take(CLICK_TIMES)
                .map(|frame| *frame as f64 / rate)
                .collect(),
            channel_rms_db: self
                .squares
                .iter()
                .map(|q| {
                    if frames > 0 {
                        db_power(q / frames as f64)
                    } else {
                        f64::NEG_INFINITY
                    }
                })
                .collect(),
            correlation: if self.channels < 2 {
                1.0
            } else if self.squares[0] > 0.0 && self.squares[1] > 0.0 {
                self.cross / (self.squares[0] * self.squares[1]).sqrt()
            } else {
                0.0
            },
        }
    }
}

/// Измерить запись целиком. `progress` получает готовую долю в тысячных, `cancel` прерывает
/// работу (тогда возвращается `None`).
pub fn measure_file(
    file: &WavFile,
    progress: &AtomicU32,
    cancel: &AtomicBool,
) -> io::Result<Option<Measure>> {
    let info = file.info();
    let channels = info.channels.max(1) as usize;
    let mut meter = Meter::new(info.sample_rate, info.channels);
    let chunk = 16_384;
    let mut buf = vec![0.0f32; chunk * channels];
    let mut scratch = Vec::new();
    let mut frame = 0u64;
    while frame < info.frames {
        if cancel.load(Relaxed) {
            return Ok(None);
        }
        let got = file.read(frame, &mut buf, &mut scratch)?;
        if got == 0 {
            break;
        }
        meter.push(&buf[..got * channels]);
        frame += got as u64;
        progress.store((frame * 1000 / info.frames.max(1)) as u32, Relaxed);
    }
    progress.store(1000, Relaxed);
    Ok(Some(meter.finish()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn k_weighting_matches_the_table_of_the_standard_at_48_khz() {
        // ITU-R BS.1770-4, таблицы 1 и 2
        let (shelf, highpass) = k_weighting(48_000.0);
        let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
        assert!(near(shelf.b0, 1.53512485958697), "{shelf:?}");
        assert!(near(shelf.b1, -2.69169618940638), "{shelf:?}");
        assert!(near(shelf.b2, 1.19839281085285), "{shelf:?}");
        assert!(near(shelf.a1, -1.69065929318241), "{shelf:?}");
        assert!(near(shelf.a2, 0.73248077421585), "{shelf:?}");
        assert_eq!((highpass.b0, highpass.b1, highpass.b2), (1.0, -2.0, 1.0));
        assert!(near(highpass.a1, -1.99004745483398), "{highpass:?}");
        assert!(near(highpass.a2, 0.99007225036621), "{highpass:?}");
    }

    #[test]
    fn every_phase_of_the_true_peak_filter_passes_a_steady_level_unchanged() {
        for phase in true_peak_taps() {
            assert!((phase.iter().sum::<f64>() - 1.0).abs() < 1e-12);
        }
    }

    #[test]
    fn percentile_interpolates_between_neighbours() {
        let row = [1.0, 2.0, 4.0, 8.0];
        assert_eq!(percentile(&row, 0.0), 1.0);
        assert_eq!(percentile(&row, 1.0), 8.0);
        assert_eq!(percentile(&row, 0.5), 3.0);
        assert_eq!(percentile(&[], 0.5), f64::NEG_INFINITY);
    }
}
