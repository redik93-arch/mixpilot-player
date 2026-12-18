//! Анализатор спектра (RTA) для страницы EQ интерфейса пульта, как `AnalyserNode` в Chromium
//! (окно Блэкмана на 4096 точек, сглаживание 0,6) и `rtaFrame()` в `audio.ts` (122 полосы от 20 Гц
//! до 22 кГц, байт = 240 + 3·дБ). Считается в управляющем потоке: звуковой поток только отдаёт
//! сэмплы выбранной точки.

use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};
use std::sync::Arc;

pub const FFT_SIZE: usize = 4096;
pub const BANDS: usize = 122;
const SMOOTHING: f64 = 0.6;

pub struct Analyser {
    rate: f64,
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    /// Последние `FFT_SIZE` сэмплов, кольцом.
    ring: Vec<f32>,
    pos: usize,
    magnitude: Vec<f32>,
    time: Vec<f32>,
    spectrum: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
}

impl Analyser {
    pub fn new(rate: f64) -> Analyser {
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FFT_SIZE);
        // окно Блэкмана, как ApplyWindow в RealtimeAnalyser
        let (a0, a1, a2) = (0.5 * (1.0 - 0.16), 0.5, 0.5 * 0.16);
        let two_pi = 2.0 * std::f64::consts::PI;
        let window = (0..FFT_SIZE)
            .map(|i| {
                let x = i as f64 / FFT_SIZE as f64;
                (a0 - a1 * (two_pi * x).cos() + a2 * (two_pi * 2.0 * x).cos()) as f32
            })
            .collect();
        Analyser {
            rate,
            time: fft.make_input_vec(),
            spectrum: fft.make_output_vec(),
            scratch: fft.make_scratch_vec(),
            fft,
            window,
            ring: vec![0.0; FFT_SIZE],
            pos: 0,
            magnitude: vec![0.0; FFT_SIZE / 2],
        }
    }

    /// Новая точка измерения: как новый `AnalyserNode` — пустой буфер, сглаживание с нуля.
    pub fn reset(&mut self) {
        self.ring.fill(0.0);
        self.pos = 0;
        self.magnitude.fill(0.0);
    }

    pub fn push(&mut self, samples: &[f32]) {
        for &s in samples {
            self.ring[self.pos] = s;
            self.pos = (self.pos + 1) % FFT_SIZE;
        }
    }

    /// Спектр в дБ по полосам БПФ (2048 полос), со сглаживанием, как `getFloatFrequencyData`.
    pub fn analyse(&mut self) -> &[f32] {
        for (i, t) in self.time.iter_mut().enumerate() {
            *t = self.ring[(self.pos + i) % FFT_SIZE] * self.window[i];
        }
        self.fft
            .process_with_scratch(&mut self.time, &mut self.spectrum, &mut self.scratch)
            .expect("размеры буферов БПФ");
        // как RealtimeAnalyser: модуль полосы, делённый на размер БПФ
        let scale = 1.0 / FFT_SIZE as f64;
        for (m, c) in self.magnitude.iter_mut().zip(&self.spectrum) {
            let v = (c.re as f64).hypot(c.im as f64) * scale;
            *m = (SMOOTHING * *m as f64 + (1.0 - SMOOTHING) * v) as f32;
        }
        for (t, &m) in self.time.iter_mut().zip(&self.magnitude) {
            *t = 20.0 * m.log10();
        }
        &self.time[..FFT_SIZE / 2]
    }

    /// Кадр для интерфейса пульта: 122 полосы, 0 — тише −80 дБ.
    pub fn frame(&mut self) -> [u8; BANDS] {
        let rate = self.rate;
        let data = self.analyse();
        let bin_hz = rate / FFT_SIZE as f64;
        let last = data.len() - 1;
        let mut out = [0u8; BANDS];
        for (k, o) in out.iter_mut().enumerate() {
            let f0 = 20.0 * 1102.5f64.powf(k as f64 / BANDS as f64);
            let f1 = 20.0 * 1102.5f64.powf((k + 1) as f64 / BANDS as f64);
            let b0 = ((f0 / bin_hz).floor() as usize).min(last);
            let b1 = ((f1 / bin_hz).floor() as usize).max(b0).min(last);
            let best = data[b0..=b1]
                .iter()
                .fold(-200.0f64, |m, &v| if v as f64 > m { v as f64 } else { m });
            *o = if best <= -80.0 {
                0
            } else {
                (240.0 + 3.0 * best + 0.5).floor().clamp(0.0, 255.0) as u8
            };
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sine_shows_up_in_its_band_and_silence_is_zero() {
        let mut a = Analyser::new(48_000.0);
        assert_eq!(a.frame(), [0u8; BANDS]);
        let hz = 1000.0;
        let x: Vec<f32> = (0..FFT_SIZE)
            .map(|i| (2.0 * std::f64::consts::PI * hz * i as f64 / 48_000.0).sin() as f32)
            .collect();
        a.reset();
        for _ in 0..20 {
            a.push(&x);
            a.analyse();
        }
        let f = a.frame();
        let top = f.iter().enumerate().max_by_key(|(_, &v)| v).unwrap().0;
        let center = 20.0 * 1102.5f64.powf((top as f64 + 0.5) / BANDS as f64);
        assert!((center / hz).log2().abs() < 0.1, "полоса {top}, {center} Гц");
        // синус 0 дБFS под окном Блэкмана: половина амплитуды на полосу и усиление окна 0,42 —
        // −13,5 дБ, байт около 200
        assert!((198..=203).contains(&f[top]), "{}", f[top]);
    }
}
