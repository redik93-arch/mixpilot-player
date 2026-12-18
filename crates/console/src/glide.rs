//! Плавный ход ручки, как `glide()` в `audio.ts`.
//!
//! В браузере ручка двигает параметр узла Web Audio так: `setTargetAtTime(цель, t, 10 мс)` и через
//! десять постоянных времени `setValueAtTime(цель)`. Значит, от текущего значения к цели идёт
//! экспонента с постоянной 10 мс, а через 100 мс параметр стоит ровно на цели (остаток e⁻¹⁰,
//! −87 дБ от шага, на слух незаметен). Пока идёт переход, значение своё у каждого кадра; потом
//! параметр постоянный, и закрытый посыл даёт настоящий ноль.
//!
//! Значения параметров в Web Audio — `f32`, поэтому и здесь.

/// Постоянная времени перехода, секунды.
pub const GLIDE_TAU: f64 = 0.01;

#[derive(Debug, Clone)]
pub struct Glide {
    /// Значение на последнем отданном кадре.
    value: f32,
    target: f32,
    from: f64,
    /// Кадров от начала перехода; `>= len` — перехода нет.
    k: u32,
    len: u32,
    /// Кадров на одну постоянную времени.
    tau_frames: f64,
}

impl Glide {
    pub fn new(value: f32, rate: f64) -> Glide {
        let len = (rate * GLIDE_TAU * 10.0).round().max(1.0) as u32;
        Glide {
            value,
            target: value,
            from: value as f64,
            k: len,
            len,
            tau_frames: rate * GLIDE_TAU,
        }
    }

    /// Новая цель. Та же цель — ничего не происходит (как проверка `glideTarget` в `audio.ts`);
    /// иначе переход начинается с текущего значения со следующего кадра.
    pub fn set(&mut self, target: f32) {
        if target == self.target {
            return;
        }
        self.target = target;
        self.from = self.value as f64;
        self.k = 0;
    }

    pub fn target(&self) -> f32 {
        self.target
    }

    /// Перехода нет: значение постоянно и равно цели.
    pub fn steady(&self) -> bool {
        self.k >= self.len
    }

    /// Постоянное значение (имеет смысл, когда [`Glide::steady`]).
    pub fn value(&self) -> f32 {
        self.value
    }

    #[inline]
    fn at(&self, k: u32) -> f32 {
        if k >= self.len {
            return self.target;
        }
        let t = self.target as f64;
        (t + (self.from - t) * (-(k as f64) / self.tau_frames).exp()) as f32
    }

    /// Значения на `out.len()` кадров вперёд.
    pub fn fill(&mut self, out: &mut [f32]) {
        if self.steady() {
            out.fill(self.target);
            self.value = self.target;
            return;
        }
        for v in out.iter_mut() {
            *v = self.at(self.k);
            if self.k < self.len {
                self.k += 1;
            }
        }
        if let Some(&last) = out.last() {
            self.value = last;
        }
    }

    /// Пропустить `frames` кадров, не считая значений (узел за параметром молчит, а время идёт).
    pub fn skip(&mut self, frames: usize) {
        if self.steady() || frames == 0 {
            return;
        }
        let k = self.k.saturating_add(frames as u32);
        self.value = self.at(k - 1);
        self.k = k.min(self.len);
        if self.k >= self.len {
            self.value = self.target;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exponential_then_exact_target() {
        let mut g = Glide::new(0.0, 48_000.0);
        g.set(1.0);
        let mut buf = vec![0.0; 4800 + 128];
        g.fill(&mut buf);
        assert_eq!(buf[0], 0.0, "первый кадр — прежнее значение");
        let tau = 480;
        assert!((buf[tau] as f64 - (1.0 - (-1.0f64).exp())).abs() < 1e-6);
        assert!(buf[4799] < 1.0);
        assert!(buf[4800..].iter().all(|&v| v == 1.0));
        assert!(g.steady());
    }

    #[test]
    fn same_target_does_nothing_and_new_target_starts_from_current_value() {
        let mut g = Glide::new(0.5, 48_000.0);
        g.set(0.5);
        assert!(g.steady());
        g.set(1.0);
        let mut buf = [0.0; 128];
        g.fill(&mut buf);
        let reached = buf[127];
        g.set(0.0);
        g.fill(&mut buf);
        assert_eq!(buf[0], reached);
        assert!(buf[127] < reached);
    }

    #[test]
    fn skip_matches_fill() {
        let mut a = Glide::new(0.2, 48_000.0);
        let mut b = a.clone();
        a.set(0.9);
        b.set(0.9);
        let mut buf = [0.0; 128];
        for _ in 0..10 {
            a.fill(&mut buf);
            b.skip(128);
            assert_eq!(a.value, b.value);
        }
        a.set(0.1);
        b.set(0.1);
        let mut x = [0.0; 128];
        let mut y = [0.0; 128];
        a.fill(&mut x);
        b.fill(&mut y);
        assert_eq!(x, y);
        for _ in 0..40 {
            b.skip(128);
        }
        assert!(b.steady());
        assert_eq!(b.value(), 0.1);
    }
}
