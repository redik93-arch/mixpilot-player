//! Фильтр на выходе эффекта, на обе стороны: LPF, HPF или полоса (SVF Simper). Его числа идут к
//! новым ручкам плавно. В конце хода ручки фильтр, как у Ui24R, выключается совсем: звук идёт мимо
//! него.

use crate::strip::svf_peak;
use crate::{Stereo, QUANTUM};
use std::f64::consts::PI;

/// Постоянная сглаживания чисел, секунды.
const TAU: f64 = 0.02;

/// Добротность Баттерворта: ровно до среза.
pub(crate) const BUTTERWORTH: f64 = std::f64::consts::FRAC_1_SQRT_2;

#[derive(Debug, Clone, Copy)]
enum Shape {
    Low,
    High,
    /// Полоса с серединой на этой частоте, Гц.
    Bell(f64),
}

/// Числа SVF: `g = tan(π·f/fs)`, затухание `k`; сколько в выходе самого звука, полосы и низов.
type Numbers = [f64; 5];

#[derive(Debug, Clone, Copy)]
pub(crate) struct Tone {
    shape: Shape,
    q: f64,
    rate: f64,
    now: Numbers,
    target: Numbers,
    /// Доля пути к новым числам, которая остаётся после отсчёта.
    a: f64,
    ic1: [f64; 2],
    ic2: [f64; 2],
}

impl Tone {
    /// LPF с добротностью `q`; от 22 050 Гц он выключен.
    pub(crate) fn low(q: f64, rate: f64, hz: f64) -> Tone {
        Tone::new(Shape::Low, q, rate, hz)
    }

    /// HPF с добротностью `q`; до 20 Гц он выключен.
    pub(crate) fn high(q: f64, rate: f64, hz: f64) -> Tone {
        Tone::new(Shape::High, q, rate, hz)
    }

    /// Полоса, как в EQ канала; в 0 дБ она выключена.
    pub(crate) fn bell(q: f64, rate: f64, hz: f64, gain_db: f64) -> Tone {
        Tone::new(Shape::Bell(hz), q, rate, gain_db)
    }

    fn new(shape: Shape, q: f64, rate: f64, value: f64) -> Tone {
        let mut tone = Tone {
            shape,
            q,
            rate,
            now: [0.0; 5],
            target: [0.0; 5],
            a: (-1.0 / (rate * TAU)).exp(),
            ic1: [0.0; 2],
            ic2: [0.0; 2],
        };
        tone.set(value);
        tone.reset();
        tone
    }

    /// Ручка: частота среза, Гц, а у полосы — усиление, дБ. Фильтр дойдёт до неё плавно.
    pub(crate) fn set(&mut self, value: f64) {
        let k = 1.0 / self.q;
        let g = |hz: f64| (PI * hz.clamp(1.0, 0.49 * self.rate) / self.rate).tan();
        self.target = match self.shape {
            Shape::Low if value < 22_049.9 => [g(value), k, 0.0, 0.0, 1.0],
            Shape::High if value > 20.1 => [g(value), k, 1.0, -k, -1.0],
            Shape::Low | Shape::High => [g(value), k, 1.0, 0.0, 0.0],
            Shape::Bell(hz) => match svf_peak(self.rate, hz, self.q, value) {
                Some(s) => [s.g, s.k, 1.0, s.m1, 0.0],
                None => [g(hz), k, 1.0, 0.0, 0.0],
            },
        };
    }

    /// Звука нет: забыть его и встать на место сразу.
    pub(crate) fn reset(&mut self) {
        self.now = self.target;
        self.ic1 = [0.0; 2];
        self.ic2 = [0.0; 2];
    }

    /// Такт звука на месте.
    pub(crate) fn run(&mut self, x: &mut Stereo) {
        let moving = self.now != self.target;
        if !moving && self.now[2..] == [1.0, 0.0, 0.0] {
            self.ic1 = [0.0; 2];
            self.ic2 = [0.0; 2];
            return;
        }
        let mut now = self.now;
        for i in 0..QUANTUM {
            if moving {
                for (v, t) in now.iter_mut().zip(&self.target) {
                    *v = t + (*v - t) * self.a;
                }
            }
            let [g, k, m0, m1, m2] = now;
            let a1 = 1.0 / (1.0 + g * (g + k));
            let a2 = g * a1;
            let a3 = g * a2;
            for (c, x) in x.iter_mut().enumerate() {
                let v0 = x[i] as f64;
                let v3 = v0 - self.ic2[c];
                let v1 = a1 * self.ic1[c] + a2 * v3;
                let v2 = self.ic2[c] + a2 * self.ic1[c] + a3 * v3;
                self.ic1[c] = 2.0 * v1 - self.ic1[c];
                self.ic2[c] = 2.0 * v2 - self.ic2[c];
                x[i] = (m0 * v0 + m1 * v1 + m2 * v2) as f32;
            }
        }
        let there = |(v, t): (&f64, &f64)| (v - t).abs() <= 1e-8 * t.abs().max(1e-2);
        self.now = if now.iter().zip(&self.target).all(there) {
            self.target
        } else {
            now
        };
        // исчезающе малое состояние — ноль
        for v in self.ic1.iter_mut().chain(&mut self.ic2) {
            if v.abs() < 1e-30 {
                *v = 0.0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f64 = 48_000.0;

    /// Усиление фильтра на тоне `hz`, дБ.
    fn gain(mut tone: Tone, hz: f64) -> f64 {
        let (mut from, mut to) = (0.0f64, 0.0f64);
        for q in 0..400 {
            let x: [f32; QUANTUM] =
                std::array::from_fn(|i| (0.5 * (2.0 * PI * hz * (q * QUANTUM + i) as f64 / SR).sin()) as f32);
            let mut y = [x; 2];
            tone.run(&mut y);
            assert_eq!(y[0], y[1]);
            if q >= 100 {
                let power = |x: &[f32]| x.iter().map(|&v| (v as f64).powi(2)).sum::<f64>();
                from += power(&x);
                to += power(&y[0]);
            }
        }
        10.0 * (to / from).log10()
    }

    #[test]
    fn cuts_by_its_quality_at_the_corner() {
        // на частоте среза фильтр второго порядка усиливает ровно в Q раз
        for q in [BUTTERWORTH, 0.2] {
            let want = 20.0 * q.log10();
            let low = gain(Tone::low(q, SR, 1000.0), 1000.0);
            let high = gain(Tone::high(q, SR, 1000.0), 1000.0);
            assert!((low - want).abs() < 0.05, "LPF {q}: {low}");
            assert!((high - want).abs() < 0.05, "HPF {q}: {high}");
        }
        assert!(gain(Tone::low(BUTTERWORTH, SR, 1000.0), 8000.0) < -34.0);
        assert!(gain(Tone::high(BUTTERWORTH, SR, 1000.0), 125.0) < -34.0);
    }

    #[test]
    fn bell_lifts_its_middle_and_leaves_the_edges() {
        for db in [6.0, -6.0] {
            let bell = Tone::bell(0.33, SR, 150.0, db);
            assert!((gain(bell, 150.0) - db).abs() < 0.05);
            assert!(gain(bell, 6000.0).abs() < 0.05);
        }
    }

    #[test]
    fn the_end_of_the_knob_switches_it_off() {
        let x: Stereo =
            std::array::from_fn(|s| std::array::from_fn(|i| ((i * 37 + s) % 19) as f32 * 0.05 - 0.4));
        for mut tone in [
            Tone::low(0.2, SR, 22_050.0),
            Tone::high(0.2, SR, 20.0),
            Tone::high(0.2, SR, 0.0),
            Tone::bell(0.33, SR, 150.0, 0.0),
        ] {
            let mut y = x;
            tone.run(&mut y);
            assert_eq!(y, x, "мимо фильтра — бит в бит");
        }
    }

    #[test]
    fn moves_to_the_new_place_and_stops() {
        let mut tone = Tone::low(BUTTERWORTH, SR, 22_050.0);
        tone.set(500.0);
        let mut x = [[0.25f32; QUANTUM]; 2];
        tone.run(&mut x);
        assert!((x[0][0] - 0.25).abs() < 1e-3, "без скачка: {}", x[0][0]);
        for _ in 0..400 {
            tone.run(&mut [[0.25; QUANTUM]; 2]);
        }
        assert!(tone.now == tone.target);
        // и обратно: выключился, и звук снова идёт мимо
        tone.set(22_050.0);
        for _ in 0..400 {
            tone.run(&mut [[0.25; QUANTUM]; 2]);
        }
        let mut x = [[0.3f32; QUANTUM]; 2];
        tone.run(&mut x);
        assert_eq!(x, [[0.3f32; QUANTUM]; 2]);
    }
}
