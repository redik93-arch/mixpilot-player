//! Свёртка с импульсом реверба, как `ConvolverNode` в Chromium: импульс нормируется по средней
//! мощности (`normalize = true`), моно-вход сворачивается с каждым каналом импульса, задержки нет.
//!
//! Считается блоками через БПФ. Голова импульса (первые 4096 сэмплов) — блоками по такту, 128
//! сэмплов: на каждый такт одно прямое и по одному обратному БПФ на 256 точек. Хвост — блоками
//! по 4096: вклад блока входа в хвост начинается ровно через 4096 сэмплов, как раз когда блок
//! целиком пришёл, поэтому задержки нет и здесь. Работу хвоста по частичным суммам раскладываем
//! по тактам блока ровно, а в конце блока остаются одно прямое и два обратных БПФ на 8192 точки.
//!
//! Если на входе долго (дольше импульса) точная тишина, выход — точная тишина, а считать нечего:
//! состояние обнуляется, и свёртка спит, пока на вход не придёт звук. Как в браузере, который
//! не считает свёртку после хвоста тишины.

use crate::QUANTUM;
use realfft::num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::sync::Arc;

/// Блок хвоста; голова импульса — столько же сэмплов.
pub const TAIL_BLOCK: usize = 4096;
const HEAD_BLOCK: usize = QUANTUM;
const PARTS_PER_TAIL_BLOCK: usize = TAIL_BLOCK / HEAD_BLOCK;

/// Множитель нормировки импульса, как `CalculateNormalizationScale` в Chromium.
pub fn normalization_scale(ir: &[Vec<f32>], sample_rate: f64) -> f64 {
    let channels = ir.len();
    let len = ir.first().map_or(0, |c| c.len());
    let mut power = 0.0f64;
    for c in ir {
        power += c.iter().map(|&v| v as f64 * v as f64).sum::<f64>();
    }
    let mut power = (power / (channels * len) as f64).sqrt();
    if !power.is_finite() || power < 0.000125 {
        power = 0.000125;
    }
    let mut scale = 1.0 / power;
    scale *= 10f64.powf(-58.0 * 0.05);
    scale *= 44100.0 / sample_rate;
    if channels == 4 {
        scale *= 0.5;
    }
    scale
}

/// Одна ступень: импульс нарезан на части по `block`, вход — блоками по `block`.
struct Stage {
    block: usize,
    bins: usize,
    parts: usize,
    fft: Arc<dyn RealToComplex<f32>>,
    ifft: Arc<dyn ComplexToReal<f32>>,
    /// Спектры частей импульса по каналам: `[канал][часть · bins + k]`, уже поделённые на 2·block.
    kernels: Vec<Vec<Complex<f32>>>,
    /// Спектры последних `parts` блоков входа (кольцо), `[слот · bins + k]`.
    fdl: Vec<Complex<f32>>,
    /// Слот самого свежего спектра.
    newest: usize,
    /// Предыдущий и текущий блок входа.
    window: Vec<f32>,
    acc: Vec<Vec<Complex<f32>>>,
    time: Vec<f32>,
    spectrum: Vec<Complex<f32>>,
    fwd_scratch: Vec<Complex<f32>>,
    inv_scratch: Vec<Complex<f32>>,
    /// Результат последнего блока по каналам.
    out: Vec<Vec<f32>>,
}

impl Stage {
    fn new(
        planner: &mut RealFftPlanner<f32>,
        ir: &[Vec<f32>],
        scale: f32,
        from: usize,
        to: usize,
        block: usize,
    ) -> Stage {
        let size = 2 * block;
        let bins = block + 1;
        let parts = (to - from).div_ceil(block);
        let fft = planner.plan_fft_forward(size);
        let ifft = planner.plan_fft_inverse(size);
        let mut fwd_scratch = fft.make_scratch_vec();
        let norm = 1.0 / size as f32;
        let mut time = vec![0.0f32; size];
        let mut spectrum = fft.make_output_vec();
        let kernels = ir
            .iter()
            .map(|channel| {
                let mut k = Vec::with_capacity(parts * bins);
                for p in 0..parts {
                    time.fill(0.0);
                    let a = from + p * block;
                    let b = (a + block).min(to);
                    for (t, &v) in time.iter_mut().zip(&channel[a..b]) {
                        *t = v * scale;
                    }
                    fft.process_with_scratch(&mut time, &mut spectrum, &mut fwd_scratch)
                        .expect("размеры буферов БПФ");
                    k.extend(spectrum.iter().map(|c| c * norm));
                }
                k
            })
            .collect();
        let inv_scratch = ifft.make_scratch_vec();
        Stage {
            block,
            bins,
            parts,
            kernels,
            fdl: vec![Complex::default(); parts * bins],
            newest: 0,
            window: vec![0.0; size],
            acc: vec![vec![Complex::default(); bins]; ir.len()],
            time,
            spectrum,
            fwd_scratch,
            inv_scratch,
            out: vec![vec![0.0; block]; ir.len()],
            fft,
            ifft,
        }
    }

    fn clear(&mut self) {
        self.fdl.fill(Complex::default());
        self.window.fill(0.0);
        for a in &mut self.acc {
            a.fill(Complex::default());
        }
        for o in &mut self.out {
            o.fill(0.0);
        }
    }

    /// Прибавить к накопителям вклад частей `parts` (часть p берёт блок входа на p блоков старше
    /// самого свежего в кольце плюс `lag`).
    fn accumulate(&mut self, parts: std::ops::Range<usize>, lag: usize) {
        let bins = self.bins;
        for p in parts {
            let slot = (self.newest + self.parts * 2 - (p - lag)) % self.parts;
            let x = &self.fdl[slot * bins..(slot + 1) * bins];
            for (acc, kernel) in self.acc.iter_mut().zip(&self.kernels) {
                let k = &kernel[p * bins..(p + 1) * bins];
                for ((a, &xv), &kv) in acc.iter_mut().zip(x).zip(k) {
                    *a += xv * kv;
                }
            }
        }
    }

    /// Блок входа целиком в `window[block..]`: его спектр в кольцо.
    fn push_block(&mut self) {
        self.time.copy_from_slice(&self.window);
        self.fft
            .process_with_scratch(&mut self.time, &mut self.spectrum, &mut self.fwd_scratch)
            .expect("размеры буферов БПФ");
        self.newest = (self.newest + 1) % self.parts;
        let bins = self.bins;
        self.fdl[self.newest * bins..(self.newest + 1) * bins].copy_from_slice(&self.spectrum);
        self.window.copy_within(self.block.., 0);
    }

    /// Обратное БПФ накопителей в `out`, накопители — в ноль.
    fn finish(&mut self) {
        let block = self.block;
        for (acc, out) in self.acc.iter_mut().zip(&mut self.out) {
            // мнимые части нулевой и последней полосы у вещественного сигнала — нули
            acc[0].im = 0.0;
            acc[block].im = 0.0;
            self.ifft
                .process_with_scratch(acc, &mut self.time, &mut self.inv_scratch)
                .expect("размеры буферов БПФ");
            out.copy_from_slice(&self.time[block..]);
            acc.fill(Complex::default());
        }
    }
}

/// Свёртка моно-входа с импульсом в 1–2 канала.
pub struct Convolver {
    head: Stage,
    tail: Option<Stage>,
    /// Такт внутри блока хвоста.
    phase: usize,
    ir_len: usize,
    /// Сколько кадров подряд на входе точный ноль.
    silent: usize,
    sleeping: bool,
}

impl Convolver {
    /// Тяжёлая работа (БПФ импульса): только в управляющем потоке.
    pub fn new(ir: &[Vec<f32>], sample_rate: f64) -> Convolver {
        let scale = normalization_scale(ir, sample_rate) as f32;
        let len = ir.first().map_or(0, |c| c.len()).max(1);
        let ir_owned: Vec<Vec<f32>>;
        let ir = if ir.iter().any(|c| c.is_empty()) {
            ir_owned = ir.iter().map(|_| vec![0.0; 1]).collect();
            &ir_owned[..]
        } else {
            ir
        };
        let mut planner = RealFftPlanner::<f32>::new();
        let head_end = len.min(TAIL_BLOCK);
        let head = Stage::new(&mut planner, ir, scale, 0, head_end, HEAD_BLOCK);
        let tail =
            (len > TAIL_BLOCK).then(|| Stage::new(&mut planner, ir, scale, TAIL_BLOCK, len, TAIL_BLOCK));
        Convolver {
            head,
            tail,
            phase: 0,
            ir_len: len,
            silent: usize::MAX / 2,
            sleeping: true,
        }
    }

    pub fn channels(&self) -> usize {
        self.head.out.len()
    }

    /// Один такт: `input` — QUANTUM сэмплов, `out` — по QUANTUM на канал импульса.
    pub fn process(&mut self, input: &[f32], out: &mut [&mut [f32]]) {
        let quiet = input.iter().all(|&v| v == 0.0);
        self.silent = if quiet {
            self.silent.saturating_add(input.len())
        } else {
            0
        };
        if self.silent > self.ir_len + 2 * TAIL_BLOCK + 2 * HEAD_BLOCK {
            if !self.sleeping {
                self.head.clear();
                if let Some(t) = &mut self.tail {
                    t.clear();
                }
                self.sleeping = true;
            }
            self.phase = (self.phase + 1) % PARTS_PER_TAIL_BLOCK;
            for o in out.iter_mut() {
                o.fill(0.0);
            }
            return;
        }
        self.sleeping = false;

        // голова: блок = такт
        let head = &mut self.head;
        head.window[HEAD_BLOCK..].copy_from_slice(input);
        head.push_block();
        head.accumulate(0..head.parts, 0);
        head.finish();
        for (o, h) in out.iter_mut().zip(&head.out) {
            o.copy_from_slice(h);
        }

        // хвост: вклад прошлого блока входа идёт сейчас
        if let Some(tail) = &mut self.tail {
            let j = self.phase;
            for (o, t) in out.iter_mut().zip(&tail.out) {
                for (a, &b) in o.iter_mut().zip(&t[j * QUANTUM..(j + 1) * QUANTUM]) {
                    *a += b;
                }
            }
            tail.window[TAIL_BLOCK + j * QUANTUM..TAIL_BLOCK + (j + 1) * QUANTUM].copy_from_slice(input);
            // части 1… берут уже известные блоки входа: считаем их понемногу на каждом такте
            let rest = tail.parts - 1;
            let from = 1 + rest * j / PARTS_PER_TAIL_BLOCK;
            let to = 1 + rest * (j + 1) / PARTS_PER_TAIL_BLOCK;
            tail.accumulate(from..to, 1);
            if j + 1 == PARTS_PER_TAIL_BLOCK {
                tail.push_block();
                tail.accumulate(0..1, 0);
                tail.finish();
            }
        }
        self.phase = (self.phase + 1) % PARTS_PER_TAIL_BLOCK;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(n: usize, seed: u32) -> Vec<f32> {
        let mut s = seed;
        (0..n)
            .map(|_| {
                s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (s as f64 / 4_294_967_296.0 * 2.0 - 1.0) as f32
            })
            .collect()
    }

    fn direct(x: &[f32], h: &[f32], scale: f64) -> Vec<f64> {
        let mut y = vec![0.0f64; x.len()];
        for (n, yn) in y.iter_mut().enumerate() {
            let mut s = 0.0;
            for (k, &hk) in h.iter().enumerate().take(n + 1) {
                s += x[n - k] as f64 * (hk as f64 * scale);
            }
            *yn = s;
        }
        y
    }

    fn run(conv: &mut Convolver, x: &[f32]) -> [Vec<f32>; 2] {
        let mut l = vec![0.0; x.len()];
        let mut r = vec![0.0; x.len()];
        for ((i, a), b) in x
            .chunks(QUANTUM)
            .zip(l.chunks_mut(QUANTUM))
            .zip(r.chunks_mut(QUANTUM))
        {
            conv.process(i, &mut [a, b]);
        }
        [l, r]
    }

    #[test]
    fn matches_direct_convolution_with_head_and_tail() {
        // голова 4096 и хвост из двух частей по 4096
        let ir = vec![noise(9_000, 7), noise(9_000, 99)];
        let x = noise(QUANTUM * 100, 3);
        let mut conv = Convolver::new(&ir, 48_000.0);
        let scale = normalization_scale(&ir, 48_000.0) as f32 as f64;
        let y = run(&mut conv, &x);
        for c in 0..2 {
            let want = direct(&x, &ir[c], scale);
            let peak = want.iter().fold(0.0f64, |m, v| m.max(v.abs()));
            let err = want
                .iter()
                .zip(&y[c])
                .fold(0.0f64, |m, (a, &b)| m.max((a - b as f64).abs()));
            assert!(err / peak < 1e-5, "канал {c}: ошибка {err}, пик {peak}");
        }
    }

    #[test]
    fn no_latency_and_sleeps_after_silence() {
        let mut ir = vec![vec![0.0f32; 6000], vec![0.0f32; 6000]];
        ir[0][0] = 1.0;
        ir[1][5000] = 1.0;
        let mut conv = Convolver::new(&ir, 48_000.0);
        let scale = normalization_scale(&ir, 48_000.0) as f32;
        let mut x = vec![0.0f32; QUANTUM * 100];
        x[10] = 1.0;
        let y = run(&mut conv, &x);
        assert!((y[0][10] - scale).abs() < 1e-5 * scale);
        assert!((y[1][5010] - scale).abs() < 1e-5 * scale);
        assert!(y[1][..5010].iter().all(|v| v.abs() < 1e-5 * scale));
        // долгая тишина: свёртка засыпает и отдаёт точные нули
        let y = run(&mut conv, &vec![0.0f32; QUANTUM * 200]);
        assert!(conv.sleeping);
        assert!(y[0][QUANTUM * 199..].iter().all(|&v| v == 0.0));
        // и просыпается сразу, без задержки
        let mut x = vec![0.0f32; QUANTUM * 50];
        x[3] = 1.0;
        let y = run(&mut conv, &x);
        assert!((y[0][3] - scale).abs() < 1e-5 * scale);
        assert!((y[1][5003] - scale).abs() < 1e-5 * scale);
    }

    #[test]
    fn normalization_like_chromium() {
        // постоянный импульс 0,5 в двух каналах: мощность 0,25, корень 0,5
        let ir = vec![vec![0.5f32; 1000], vec![0.5f32; 1000]];
        let s = normalization_scale(&ir, 48_000.0);
        let want = 2.0 * 10f64.powf(-2.9) * 44100.0 / 48000.0;
        assert!((s - want).abs() < 1e-12);
    }
}
