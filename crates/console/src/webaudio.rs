//! Два узла Web Audio, из которых браузер собирает дилей и хорус: `BiquadFilterNode` (только
//! фильтр низких частот) и `DelayNode`. Повторяют реализацию Chromium: фильтр — прямая форма I
//! со счётом в `f64` и выходом в `f32`, задержка — кольцевой буфер с линейной интерполяцией.

use crate::QUANTUM;
use std::f64::consts::PI;

/// `BiquadFilterNode` типа `lowpass`: частота среза и добротность Q в дБ, как в Web Audio.
#[derive(Debug, Clone)]
pub struct Lowpass {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    x1: f64,
    x2: f64,
    y1: f64,
    y2: f64,
}

impl Lowpass {
    pub fn new(sample_rate: f64, hz: f32, q_db: f32) -> Lowpass {
        // как BiquadDSPKernel: частота и Найквист — float, деление тоже во float
        let nyquist = (0.5 * sample_rate) as f32;
        let cutoff = ((hz / nyquist) as f64).clamp(0.0, 1.0);
        let (b0, b1, b2, a0, a1, a2) = if cutoff == 1.0 {
            (1.0, 0.0, 0.0, 1.0, 0.0, 0.0)
        } else if cutoff > 0.0 {
            let resonance = 10f64.powf(q_db as f64 / 20.0);
            let theta = PI * cutoff;
            let alpha = theta.sin() / (2.0 * resonance);
            let cosw = theta.cos();
            let beta = (1.0 - cosw) / 2.0;
            (beta, 2.0 * beta, beta, 1.0 + alpha, -2.0 * cosw, 1.0 - alpha)
        } else {
            (0.0, 0.0, 0.0, 1.0, 0.0, 0.0)
        };
        let k = 1.0 / a0;
        Lowpass {
            b0: b0 * k,
            b1: b1 * k,
            b2: b2 * k,
            a1: a1 * k,
            a2: a2 * k,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }

    pub fn process(&mut self, input: &[f32], out: &mut [f32]) {
        let (b0, b1, b2, a1, a2) = (self.b0, self.b1, self.b2, self.a1, self.a2);
        let (mut x1, mut x2, mut y1, mut y2) = (self.x1, self.x2, self.y1, self.y2);
        for (o, &x) in out.iter_mut().zip(input) {
            let y = (b0 * x as f64 + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2) as f32;
            *o = y;
            x2 = x1;
            x1 = x as f64;
            y2 = y1;
            y1 = y as f64;
        }
        // как Chromium: денормализованные числа в состоянии — ноль
        let flush = |v: f64| {
            if v.abs() < f32::MIN_POSITIVE as f64 {
                0.0
            } else {
                v
            }
        };
        self.x1 = flush(x1);
        self.x2 = flush(x2);
        self.y1 = flush(y1);
        self.y2 = flush(y2);
    }

    /// Обнулить состояние.
    pub fn reset(&mut self) {
        (self.x1, self.x2, self.y1, self.y2) = (0.0, 0.0, 0.0, 0.0);
    }

    /// Состояние нулевое: на нулевом входе выход — ноль.
    pub fn is_quiet(&self) -> bool {
        self.x1 == 0.0 && self.x2 == 0.0 && self.y1 == 0.0 && self.y2 == 0.0
    }
}

/// `DelayNode`: кольцевой буфер на наибольшую задержку плюс такт.
#[derive(Debug, Clone)]
pub struct DelayLine {
    buf: Vec<f32>,
    w: usize,
    max_frames: f64,
}

impl DelayLine {
    pub fn new(max_seconds: f64, sample_rate: f64) -> DelayLine {
        let max_frames = (max_seconds * sample_rate).ceil();
        DelayLine {
            buf: vec![0.0; QUANTUM + max_frames as usize],
            w: 0,
            max_frames,
        }
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    /// Обнулить буфер: всё записанное ушло.
    pub fn clear(&mut self) {
        self.buf.fill(0.0);
    }

    fn write(&mut self, input: &[f32]) {
        let len = self.buf.len();
        let first = (len - self.w).min(input.len());
        self.buf[self.w..self.w + first].copy_from_slice(&input[..first]);
        self.buf[..input.len() - first].copy_from_slice(&input[first..]);
        self.w = (self.w + input.len()) % len;
    }

    /// Сдвинуть запись на `frames` кадров нулей, не трогая буфер (он и так весь в нулях).
    pub fn advance_silent(&mut self, frames: usize) {
        self.w = (self.w + frames) % self.buf.len();
    }

    /// Задержка постоянна весь такт (`delay_frames` — в кадрах, может быть дробной).
    pub fn process_const(&mut self, input: &[f32], delay_frames: f64, out: &mut [f32]) {
        let len = self.buf.len();
        let delay = delay_frames.clamp(0.0, self.max_frames);
        let mut read = self.w as f64 + len as f64 - delay;
        if read >= len as f64 {
            read -= len as f64;
        }
        let r1 = read as usize;
        let r2 = (r1 + 1) % len;
        let frac = (read - r1 as f64) as f32;
        self.write(input);
        for (i, o) in out.iter_mut().enumerate() {
            let s1 = self.buf[(r1 + i) % len];
            *o = if frac == 0.0 {
                s1
            } else {
                let s2 = self.buf[(r2 + i) % len];
                s1 + frac * (s2 - s1)
            };
        }
    }

    /// Задержка своя у каждого кадра (её качает генератор), в секундах. Счёт — как у векторной
    /// ветки Chromium для x86 (она и работает на компьютерах учеников): позиция чтения во float.
    pub fn process_varying(
        &mut self,
        input: &[f32],
        delay_seconds: &[f32],
        sample_rate: f32,
        out: &mut [f32],
    ) {
        let len = self.buf.len();
        let len_f = len as f32;
        let max = (self.max_frames / sample_rate as f64) as f32;
        let w0 = self.w;
        self.write(input);
        for (i, (o, &d)) in out.iter_mut().zip(delay_seconds).enumerate() {
            let delay = d.max(0.0).min(max) * sample_rate;
            let w = ((w0 + i) % len) as f32;
            // порядок сложения важен: Chromium считает w + (len − delay), иначе дробь уходит на ulp
            let mut read = w + (len_f - delay);
            if read >= len_f {
                read -= len_f;
            }
            let r1 = read as usize;
            let r2 = (r1 + 1) % len;
            let frac = read - r1 as f32;
            let (s1, s2) = (self.buf[r1 % len], self.buf[r2]);
            *o = s1 + frac * (s2 - s1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_delay_is_exact() {
        let mut d = DelayLine::new(0.01, 48_000.0);
        let input: Vec<f32> = (0..1024).map(|i| i as f32).collect();
        let mut out = vec![0.0; 1024];
        for (i, o) in input.chunks(128).zip(out.chunks_mut(128)) {
            d.process_const(i, 300.0, o);
        }
        assert!(out[..300].iter().all(|&v| v == 0.0));
        for (n, &v) in out.iter().enumerate().skip(300) {
            assert_eq!(v, (n - 300) as f32);
        }
    }

    #[test]
    fn short_delay_reads_this_quantum() {
        let mut d = DelayLine::new(0.01, 48_000.0);
        let input: Vec<f32> = (1..=128).map(|i| i as f32).collect();
        let mut out = vec![0.0; 128];
        d.process_const(&input, 5.0, &mut out);
        assert_eq!(&out[..5], &[0.0; 5]);
        assert_eq!(out[5], 1.0);
        assert_eq!(out[127], 123.0);
    }

    #[test]
    fn fractional_delay_interpolates() {
        let mut d = DelayLine::new(0.01, 48_000.0);
        let input: Vec<f32> = (0..256).map(|i| i as f32).collect();
        let mut out = vec![0.0; 256];
        for (i, o) in input.chunks(128).zip(out.chunks_mut(128)) {
            d.process_const(i, 10.25, o);
        }
        assert!((out[200] - 189.75).abs() < 1e-4);
        let mut v = DelayLine::new(0.01, 48_000.0);
        let mut out2 = vec![0.0; 256];
        for (i, o) in input.chunks(128).zip(out2.chunks_mut(128)) {
            v.process_varying(i, &[10.25 / 48_000.0; 128], 48_000.0, o);
        }
        assert!((out2[200] - 189.75).abs() < 1e-4);
    }

    #[test]
    fn lowpass_passes_dc_and_kills_nyquist() {
        let mut f = Lowpass::new(48_000.0, 4000.0, 1.0);
        let mut out = vec![0.0; 4800];
        f.process(&vec![1.0; 4800], &mut out);
        assert!((out[4799] - 1.0).abs() < 1e-6);
        let mut f = Lowpass::new(48_000.0, 4000.0, 1.0);
        let alt: Vec<f32> = (0..4800).map(|i| if i % 2 == 0 { 1.0 } else { -1.0 }).collect();
        f.process(&alt, &mut out);
        assert!(out[4000..].iter().all(|v| v.abs() < 1e-3));
    }
}
