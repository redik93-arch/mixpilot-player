//! Де-эссер канала: приглушает шипящие («с», «ш», «ц»), когда они громче порога.
//!
//! Так работает де-эссер настоящего Ui24R (замер 22.12.2026). Из звука вычитается его же широкая
//! полоса вокруг частоты де-эссера: `выход = вход − c·полоса`. Сколько вычесть, решает следящий
//! фильтр с той же серединой, но поуже: пик его выхода идёт по кривой компрессора с жёстким коленом
//! ([`crate::comp`]), и чем он выше порога, тем больше `c`. Как у компрессора, больше отношения не
//! убрать: при 2,5:1 середина полосы тише не больше чем на 8 дБ, и только ∞:1 гасит её совсем.
//!
//! Полоса широкая (Q 0,15): когда на 9,5 кГц звук тише на 6 дБ, на 3 кГц он тише на 4 дБ, на
//! 1 кГц — на 1 дБ, а на 300 Гц не меняется. Ширина обоих фильтров — по формуле полос EQ Ui24R,
//! поэтому к верхам они сужаются так же. Времена постоянные: атака 3 мс, восстановление 50 мс, до
//! 90 % пути.
//!
//! Порог здесь — уровень самого звука в полосе, дБFS. У пульта подпись под ручкой другая, её
//! переводит приложение.
//!
//! Своё, не как у пульта: частота, порог и отношение идут плавно, а кнопка включает и выключает
//! де-эссер за 20 мс, без щелчков. Пока звук в полосе тише порога, он проходит бит в бит.

use crate::comp::{follow, pace, squeeze_db, Law, BLOCK};
use crate::strip::{below_nyquist, peak_alpha, Smooth, Switch};
use std::f64::consts::PI;

/// Добротность полосы, которая вычитается.
const BAND_Q: f64 = 0.15;
/// Добротность фильтра, который следит за уровнем шипящих.
const EAR_Q: f64 = 0.707;
/// Атака, мс до 90 % пути.
const ATTACK_MS: f64 = 3.0;
/// Восстановление, мс до 90 % пути.
const RELEASE_MS: f64 = 50.0;

/// Настройки де-эссера, посчитанные для звукового потока.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DeessSettings {
    pub(crate) on: bool,
    /// `tan(w/2)` середины полосы.
    g: f64,
    /// Затухание полосового фильтра с добротностью 1; у полосы и у следящего фильтра оно делится
    /// на их добротности.
    k: f64,
    thr_db: f64,
    /// Единица, делённая на отношение.
    r: f64,
}

impl DeessSettings {
    pub(crate) fn new(sr: f64, on: bool, hz: f64, thr_db: f64, ratio: f64) -> DeessSettings {
        let w = 2.0 * PI * below_nyquist(sr, hz.max(20.0)) / sr;
        DeessSettings {
            on,
            g: (0.5 * w).tan(),
            k: 2.0 * peak_alpha(w, 1.0) / w.sin(),
            thr_db,
            // отношение меньше 1 (или не число) — де-эссер ничего не убирает
            r: if ratio >= 1.0 { 1.0 / ratio } else { 1.0 },
        }
    }
}

/// Полосовой фильтр с единицей в середине полосы, в виде SVF: коэффициенты можно менять на каждом
/// отсчёте.
#[derive(Debug, Clone, Copy, Default)]
struct BandPass {
    k: f64,
    a1: f64,
    a2: f64,
    a3: f64,
    ic1: f64,
    ic2: f64,
}

impl BandPass {
    #[inline(always)]
    fn tune(&mut self, g: f64, k: f64) {
        self.k = k;
        self.a1 = 1.0 / (1.0 + g * (g + k));
        self.a2 = g * self.a1;
        self.a3 = g * self.a2;
    }

    #[inline(always)]
    fn next(&mut self, v0: f64) -> f64 {
        let v3 = v0 - self.ic2;
        let v1 = self.a1 * self.ic1 + self.a2 * v3;
        let v2 = self.ic2 + self.a2 * self.ic1 + self.a3 * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        self.k * v1
    }

    fn rest(&mut self) {
        self.ic1 = 0.0;
        self.ic2 = 0.0;
    }

    /// Хвост ниже 1e-200 — уже ноль: иначе тишина уводит состояние в денормализованные числа.
    fn settle(&mut self) {
        for v in [&mut self.ic1, &mut self.ic2] {
            if v.abs() < 1e-200 {
                *v = 0.0;
            }
        }
    }
}

/// Де-эссер в звуковом потоке.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Deesser {
    on: Switch,
    active: bool,
    /// Множитель середины полосы в конце прошлого блока: 1 — не приглушает.
    gain: f64,
    g: Smooth,
    k: Smooth,
    thr: Smooth,
    r: Smooth,
    /// Полоса, которая вычитается.
    band: BandPass,
    /// Следящий фильтр: по его уровню работает кривая.
    ear: BandPass,
    att: f64,
    rel: f64,
}

impl Deesser {
    pub(crate) fn new(sr: f64) -> Deesser {
        Deesser {
            on: Switch::new(false, sr),
            active: false,
            gain: 1.0,
            g: Smooth::new(0.0, sr),
            k: Smooth::new(0.0, sr),
            thr: Smooth::new(0.0, sr),
            r: Smooth::new(1.0, sr),
            band: BandPass::default(),
            ear: BandPass::default(),
            att: pace(sr, ATTACK_MS),
            rel: pace(sr, RELEASE_MS),
        }
    }

    /// Новые настройки. `snap` — звука нет: встать на них сразу.
    pub(crate) fn set(&mut self, s: &DeessSettings, snap: bool) {
        let starting = s.on && !self.active;
        self.active |= s.on;
        for (knob, to) in [
            (&mut self.g, s.g),
            (&mut self.k, s.k),
            (&mut self.thr, s.thr_db),
            (&mut self.r, s.r),
        ] {
            if snap || starting {
                knob.jump(to);
            } else {
                knob.set(to);
            }
        }
        if snap {
            self.on.jump(s.on);
            if !s.on {
                self.stop();
            }
        } else {
            self.on.set(s.on);
        }
    }

    /// Выключен совсем: больше не считает и ничего не помнит.
    fn stop(&mut self) {
        self.active = false;
        self.gain = 1.0;
        self.band.rest();
        self.ear.rest();
    }

    fn tune(&mut self) {
        let (g, k) = (self.g.value(), self.k.value());
        self.band.tune(g, k / BAND_Q);
        self.ear.tune(g, k / EAR_Q);
    }

    /// Пропустить такт на месте. Возвращает, на сколько дБ (≥ 0) приглушалась середина полосы.
    pub(crate) fn run(&mut self, x: &mut [f64]) -> f64 {
        if !self.active {
            return 0.0;
        }
        let still = [&self.g, &self.k, &self.thr, &self.r].iter().all(|k| k.steady());
        let law = |d: &Deesser| Law::new(d.thr.value(), d.r.value(), 0.0);
        let mut curve = law(self);
        self.tune();
        let mut least = 1.0f64;
        for block in x.chunks_mut(BLOCK) {
            let mut band = [0.0; BLOCK];
            let mut peak = 0.0f64;
            for (v, band) in block.iter().zip(&mut band) {
                if !still {
                    for knob in [&mut self.g, &mut self.k, &mut self.thr, &mut self.r] {
                        knob.next();
                    }
                    self.tune();
                }
                *band = self.band.next(*v);
                peak = peak.max(self.ear.next(*v).abs());
            }
            if !still {
                curve = law(self);
            }
            let mut g = self.gain;
            self.gain = follow(g, curve.gain(peak), self.att, self.rel);
            least = least.min(self.gain);
            let step = (self.gain - g) / BLOCK as f64;
            for (v, band) in block.iter_mut().zip(band) {
                g += step;
                *v -= self.on.next() * (1.0 - g) * band;
            }
        }
        for knob in [&mut self.g, &mut self.k, &mut self.thr, &mut self.r] {
            knob.settle();
        }
        self.band.settle();
        self.ear.settle();
        if self.on.off() {
            self.stop();
        }
        squeeze_db(least)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::QUANTUM;

    const SR: f64 = 48_000.0;
    /// Порог из замера: на пульте написано −45 дБ, а сам звук в полосе при этом на 18,06 дБ громче.
    const THRESH_DB: f64 = -26.94;

    fn settings(on: bool, hz: f64, thr_db: f64, ratio: f64) -> DeessSettings {
        DeessSettings::new(SR, on, hz, thr_db, ratio)
    }

    fn deesser(ratio: f64) -> Deesser {
        let mut d = Deesser::new(SR);
        d.set(&settings(true, 9500.0, THRESH_DB, ratio), true);
        d
    }

    fn tone(hz: f64, db: f64, seconds: f64) -> Vec<f64> {
        let amp = 10f64.powf(db / 20.0);
        (0..(seconds * SR) as usize)
            .map(|i| amp * (2.0 * PI * hz * i as f64 / SR).sin())
            .collect()
    }

    fn run(d: &mut Deesser, x: &[f64]) -> Vec<f64> {
        let mut y = x.to_vec();
        for chunk in y.chunks_mut(QUANTUM) {
            d.run(chunk);
        }
        y
    }

    /// На сколько дБ изменился тон, когда де-эссер установился.
    fn gain_db(ratio: f64, hz: f64, db: f64) -> f64 {
        let x = tone(hz, db, 0.3);
        let y = run(&mut deesser(ratio), &x);
        let power = |v: &[f64]| v[v.len() / 2..].iter().map(|s| s * s).sum::<f64>();
        10.0 * (power(&y) / power(&x)).log10()
    }

    #[test]
    fn quietens_each_frequency_like_the_ui24r() {
        // запись настоящего пульта: 2,5:1, 9,5 кГц, порог −45 дБ, тоны −12 дБFS
        for (hz, want) in [
            (2000.0, -1.45),
            (3000.0, -2.89),
            (4000.0, -3.99),
            (5000.0, -4.73),
            (6000.0, -5.20),
            (8000.0, -5.69),
            (10_000.0, -5.84),
            (12_000.0, -5.46),
            (16_000.0, -4.19),
        ] {
            let got = gain_db(2.5, hz, -12.0);
            assert!((got - want).abs() < 0.06, "{hz} Гц: {got:.2} дБ, у пульта {want}");
        }
        // ∞:1 при том же пороге
        let got = gain_db(f64::INFINITY, 6000.0, -12.0);
        assert!((got + 11.46).abs() < 0.15, "∞:1: {got:.2} дБ");
    }

    #[test]
    fn quietens_the_more_the_louder_like_the_ui24r() {
        // та же запись: тон 6 кГц ступенями. Уровень пульт считает грубее нашего, отсюда 0,1 дБ
        for (db, want) in [
            (-30.0, 0.0),
            (-24.0, -0.52),
            (-18.0, -3.36),
            (-12.0, -5.20),
            (-6.0, -6.3),
            (0.0, -6.87),
        ] {
            let got = gain_db(2.5, 6000.0, db);
            assert!(
                (got - want).abs() < 0.12,
                "{db} дБFS: {got:.2} дБ, у пульта {want}"
            );
        }
        // больше отношения не убрать: 2,5:1 — не больше 8 дБ в середине полосы
        assert!(gain_db(2.5, 9500.0, 0.0) > -20.0 * 2.5f64.log10());
        assert_eq!(gain_db(1.0, 6000.0, 0.0), 0.0, "1:1 — ничего");
        assert_eq!(gain_db(0.5, 6000.0, 0.0), 0.0, "меньше 1:1 не бывает");
    }

    #[test]
    fn attack_and_release_do_not_depend_on_the_knobs() {
        let mut d = deesser(2.5);
        // сколько полосы вычитается, когда тон −12 дБFS установился
        run(&mut d, &tone(6000.0, -12.0, 0.3));
        let full = 1.0 - d.gain;
        assert!((full - 0.4644).abs() < 0.005, "{full}");
        run(&mut d, &tone(6000.0, -55.0, 0.05));
        let left = 1.0 - d.gain;
        assert!((left / full - 0.1).abs() < 0.01, "через 50 мс осталось {left}");
        let mut d = deesser(2.5);
        run(&mut d, &tone(6000.0, -12.0, 0.003));
        let came = 1.0 - d.gain;
        assert!((came / full - 0.9).abs() < 0.02, "за 3 мс пришло {came}");
    }

    #[test]
    fn quiet_and_low_sound_passes_bit_exact() {
        for (hz, db) in [(6000.0, -30.0), (1000.0, -12.0), (100.0, 0.0)] {
            let x = tone(hz, db, 0.1);
            assert_eq!(run(&mut deesser(f64::INFINITY), &x), x, "{hz} Гц {db} дБFS");
        }
    }

    #[test]
    fn switched_off_it_fades_out_then_stops_and_forgets() {
        let mut d = deesser(4.0);
        let loud = tone(6000.0, -6.0, 0.05);
        run(&mut d, &loud);
        d.set(&settings(false, 9500.0, THRESH_DB, 4.0), false);
        let y = run(&mut d, &loud[..QUANTUM]);
        assert!(d.active && y != loud[..QUANTUM], "уходит плавно, 20 мс");
        run(&mut d, &loud);
        assert!(!d.active && d.gain == 1.0);
        assert_eq!((d.band.ic1, d.ear.ic2), (0.0, 0.0));
        assert_eq!(run(&mut d, &loud), loud, "выключен — провод");
        // а без звука выключается сразу
        let mut d = deesser(4.0);
        run(&mut d, &loud);
        d.set(&settings(false, 9500.0, THRESH_DB, 4.0), true);
        assert!(!d.active);
    }

    #[test]
    fn steady_knobs_and_moving_knobs_count_the_same() {
        // ручка дошла до места: дальше звук тот же, что у стоявшей там с самого начала
        let mut a = deesser(4.0);
        let mut b = deesser(4.0);
        b.set(&settings(true, 5000.0, -40.0, 2.0), true);
        b.set(&settings(true, 9500.0, THRESH_DB, 4.0), false);
        let x = tone(6000.0, -12.0, 0.6);
        let (ya, yb) = (run(&mut a, &x), run(&mut b, &x));
        let from = x.len() / 2;
        let worst = ya[from..]
            .iter()
            .zip(&yb[from..])
            .fold(0.0f64, |m, (p, q)| m.max((p - q).abs()));
        assert!(worst < 1e-6, "{worst}");
    }

    #[test]
    fn knobs_out_of_range_stay_sound() {
        // частота у самого Найквиста и нелепые числа не роняют звук
        for (hz, sr) in [(15_000.0, 32_000.0), (40_000.0, 44_100.0), (0.0, 48_000.0)] {
            let mut d = Deesser::new(sr);
            d.set(&DeessSettings::new(sr, true, hz, -60.0, f64::INFINITY), true);
            let y = run(&mut d, &tone(6000.0, 0.0, 0.1));
            assert!(
                y.iter().all(|v| v.is_finite() && v.abs() < 4.0),
                "{hz} Гц при {sr}"
            );
        }
    }
}
