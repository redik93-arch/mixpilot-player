//! Фильтр низких частот `BiquadFilterNode` из Web Audio, на котором стоит обратная связь дилея.
//! Повторяет реализацию Chromium: прямая форма I со счётом в `f64` и выходом в `f32`.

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
        (self.x1, self.x2, self.y1, self.y2) = (x1, x2, y1, y2);
        self.flush();
    }

    /// Один отсчёт: та же арифметика, что в `process`. После такта вызвать `flush`.
    pub fn tick(&mut self, x: f32) -> f32 {
        let y = (self.b0 * x as f64 + self.b1 * self.x1 + self.b2 * self.x2
            - self.a1 * self.y1
            - self.a2 * self.y2) as f32;
        self.x2 = self.x1;
        self.x1 = x as f64;
        self.y2 = self.y1;
        self.y1 = y as f64;
        y
    }

    /// Как в конце такта у Chromium: денормализованные числа в состоянии — ноль.
    pub fn flush(&mut self) {
        let flush = |v: f64| {
            if v.abs() < f32::MIN_POSITIVE as f64 {
                0.0
            } else {
                v
            }
        };
        self.x1 = flush(self.x1);
        self.x2 = flush(self.x2);
        self.y1 = flush(self.y1);
        self.y2 = flush(self.y2);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tick_matches_process() {
        let x: Vec<f32> = (0..512)
            .map(|i| ((i * 7919) % 200) as f32 / 100.0 - 1.0)
            .collect();
        let mut a = Lowpass::new(48_000.0, 4000.0, 1.0);
        let mut b = a.clone();
        let mut out = vec![0.0; 512];
        for (i, o) in x.chunks(128).zip(out.chunks_mut(128)) {
            a.process(i, o);
        }
        let mut out2 = Vec::new();
        for c in x.chunks(128) {
            out2.extend(c.iter().map(|&v| b.tick(v)));
            b.flush();
        }
        assert_eq!(out, out2);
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
