//! Компрессор пульта: кривая и ход сжатия, общие у канала ([`crate::strip`]) и мастера
//! ([`crate::master`]).
//!
//! Так сжимает настоящий Ui24R (замер 22.12.2026). Звук идёт блоками по 4 отсчёта: уровень блока —
//! наибольший модуль, по нему кривая даёт множитель сжатия, множитель догоняет её с атакой или
//! восстановлением, а внутри блока усиление идёт к новому значению по прямой. Атака и
//! восстановление — экспоненты, ручка показывает время до 90 % пути.
//!
//! Кривая стоит в линейной шкале, а не в децибелах: всё, что выше порога, делится на отношение.
//! Поэтому сжатие не бывает больше `20·log10(отношение)` дБ: 4:1 убирает не больше 12 дБ, как бы
//! громко ни играли, 2:1 — не больше 6 дБ, и только лимитер держит порог.

use crate::strip::{coef, db_to_lin};
use std::f64::consts::LN_10;

/// Отсчётов в блоке компрессора.
pub(crate) const BLOCK: usize = 4;
/// Половина мягкого колена, дБ: оно начинается на 3 дБ ниже порога и кончается на 3 дБ выше.
pub const KNEE_DB: f64 = 3.0;

/// Доля пути, которую сжатие проходит за блок, при ручке времени `ms`.
pub(crate) fn pace(sr: f64, ms: f64) -> f64 {
    1.0 - coef(sr / BLOCK as f64, ms / LN_10)
}

/// Кривая компрессора: порог, отношение и колено.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Law {
    /// Порог, множитель.
    thr: f64,
    /// Единица, делённая на отношение: 1 — не сжимает, 0 — лимитер.
    r: f64,
    /// Мягкое колено: 1 — есть, 0 — нет, между ними — кнопка колена в ходу.
    soft: f64,
    /// Верх колена: сжатие там, дБ, и наклон кривой, дБ на дБ.
    top: (f64, f64),
}

impl Law {
    pub(crate) fn new(thr_db: f64, r: f64, soft: f64) -> Law {
        let up = db_to_lin(KNEE_DB);
        let gain = r + (1.0 - r) / up;
        Law {
            thr: db_to_lin(thr_db),
            r,
            soft,
            top: (20.0 * gain.log10(), -(1.0 - r) / up / gain),
        }
    }

    /// Пик, до которого кривая не сжимает.
    pub(crate) fn start(&self) -> f64 {
        if self.soft > 0.0 {
            self.thr / db_to_lin(KNEE_DB)
        } else {
            self.thr
        }
    }

    /// Множитель сжатия при пике блока `peak`.
    #[inline]
    pub(crate) fn gain(&self, peak: f64) -> f64 {
        let hard = if peak > self.thr {
            self.r + (1.0 - self.r) * self.thr / peak
        } else {
            1.0
        };
        if self.soft == 0.0 {
            return hard;
        }
        let over = 20.0 * (peak / self.thr).log10();
        if over <= -KNEE_DB || over >= KNEE_DB {
            return hard;
        }
        // колено — кубика в децибелах: от нуля с нулевым наклоном до кривой и её наклона
        let t = (over + KNEE_DB) / (2.0 * KNEE_DB);
        let (db, slope) = self.top;
        let knee = t * t * ((3.0 - 2.0 * t) * db + (t - 1.0) * slope * 2.0 * KNEE_DB);
        hard + self.soft * (db_to_lin(knee) - hard)
    }
}

/// Куда пришло сжатие за блок: из `from` к `want` с атакой `att` или восстановлением `rel`.
#[inline]
pub(crate) fn follow(from: f64, want: f64, att: f64, rel: f64) -> f64 {
    let to = from + (want - from) * if want < from { att } else { rel };
    // до покоя осталась миллионная доля дБ — уже покой (шаг тише −139 дБ)
    if want == 1.0 && to > 1.0 - 1e-7 {
        1.0
    } else {
        to
    }
}

/// Сжатие в дБ (≥ 0) по множителю.
pub(crate) fn squeeze_db(gain: f64) -> f64 {
    if gain >= 1.0 {
        0.0
    } else {
        -20.0 * gain.max(1e-10).log10()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db(thr: f64, ratio: f64, soft: bool, level: f64) -> f64 {
        let law = Law::new(thr, 1.0 / ratio, if soft { 1.0 } else { 0.0 });
        -squeeze_db(law.gain(db_to_lin(level)))
    }

    #[test]
    fn ratio_divides_what_is_above_the_threshold() {
        // порог −30 и −20: на настоящем Ui24R вышло −9,2, −11,2 и −5,2 дБ
        assert!((db(-30.0, 4.0, false, -12.0) + 9.25).abs() < 0.01);
        assert!((db(-30.0, 4.0, false, 0.0) + 11.25).abs() < 0.01);
        assert!((db(-20.0, 2.0, false, 0.0) + 5.19).abs() < 0.01);
        assert!((db(-30.0, f64::INFINITY, false, -12.0) + 18.0).abs() < 1e-9);
        // больше отношения не сжать
        assert!(db(-90.0, 4.0, false, 0.0) > -20.0 * 4f64.log10());
        assert_eq!(db(-30.0, 4.0, false, -30.0), 0.0);
        assert_eq!(db(-30.0, 1.0, false, 0.0), 0.0);
    }

    #[test]
    fn soft_knee_joins_the_curve_without_a_corner() {
        for ratio in [2.0, 4.0, f64::INFINITY] {
            let soft = |x: f64| db(-30.0, ratio, true, -30.0 + x);
            let hard = |x: f64| db(-30.0, ratio, false, -30.0 + x);
            assert_eq!(soft(-KNEE_DB - 0.01), 0.0);
            assert!((soft(KNEE_DB + 0.01) - hard(KNEE_DB + 0.01)).abs() < 1e-12);
            assert!((soft(KNEE_DB - 1e-6) - hard(KNEE_DB)).abs() < 1e-5);
            // наклон на концах колена — как у кривой по обе стороны
            let slope = |f: &dyn Fn(f64) -> f64, x: f64| (f(x + 1e-4) - f(x - 1e-4)) / 2e-4;
            assert!(slope(&soft, -KNEE_DB + 2e-4).abs() < 1e-3);
            assert!((slope(&soft, KNEE_DB - 2e-4) - slope(&hard, KNEE_DB + 2e-4)).abs() < 1e-3);
            // колено сжимает уже на пороге
            assert!(soft(0.0) < -0.2, "{ratio}: {}", soft(0.0));
        }
        // на самом пороге, 4:1: у настоящего пульта около −0,6 дБ
        assert!((db(-30.0, 4.0, true, -30.0) + 0.56).abs() < 0.01);
    }

    #[test]
    fn knob_time_is_ninety_percent_of_the_way() {
        let sr = 48_000.0;
        for ms in [1.0, 20.0, 400.0] {
            let step = pace(sr, ms);
            let mut g = 1.0;
            for _ in 0..(sr * ms / 1000.0 / BLOCK as f64) as usize {
                g = follow(g, 0.0, step, step);
            }
            assert!((g - 0.1).abs() < 1e-6, "{ms} мс: {g}");
        }
        assert_eq!(pace(sr, 0.0), 1.0);
    }

    #[test]
    fn follow_comes_to_rest() {
        let mut g = 0.5;
        for _ in 0..200 {
            g = follow(g, 1.0, 0.5, 0.2);
        }
        assert_eq!(g, 1.0);
    }
}
