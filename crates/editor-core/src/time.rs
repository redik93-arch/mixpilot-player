//! Время на ленте проекта.
//!
//! Время хранится целым числом тиков, по 705 600 000 в секунде. Это число делится на все ходовые
//! частоты дискретизации (8, 16, 22,05, 32, 44,1, 48, 88,2, 96, 176,4 и 192 кГц), поэтому граница
//! любого сэмпла записывается точно. Разрез, подрезка и сдвиг не копят ошибок округления, а файл
//! проекта хранит целые числа. В секунды с дробью время переводится только для показа и для
//! проверок уроков.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::ops::{Add, AddAssign, Neg, Sub, SubAssign};

/// Тиков в секунде.
pub const TICKS_PER_SECOND: i64 = 705_600_000;

/// Момент на ленте или длительность, в тиках.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Time(pub i64);

impl Time {
    pub const ZERO: Time = Time(0);
    pub const MAX: Time = Time(i64::MAX);

    /// Из секунд, с округлением до ближайшего тика. Не число и бесконечность дают ноль.
    pub fn from_secs_f64(secs: f64) -> Time {
        if !secs.is_finite() {
            return Time::ZERO;
        }
        Time((secs * TICKS_PER_SECOND as f64).round() as i64)
    }

    pub fn from_secs(secs: i64) -> Time {
        Time(secs.saturating_mul(TICKS_PER_SECOND))
    }

    pub fn from_millis(ms: i64) -> Time {
        Time(ms.saturating_mul(TICKS_PER_SECOND / 1000))
    }

    pub fn as_secs_f64(self) -> f64 {
        self.0 as f64 / TICKS_PER_SECOND as f64
    }

    /// Момент начала кадра с номером `frame` на частоте `rate`. Для ходовых частот точно.
    pub fn from_frames(frame: i64, rate: u32) -> Time {
        let rate = rate.max(1) as i128;
        let ticks = frame as i128 * TICKS_PER_SECOND as i128;
        // округление к ближайшему: для частот, на которые число тиков не делится
        Time(div_round(ticks, rate) as i64)
    }

    /// Номер кадра, в который попадает момент, на частоте `rate` (округление вниз).
    pub fn to_frames(self, rate: u32) -> i64 {
        (self.0 as i128 * rate as i128).div_euclid(TICKS_PER_SECOND as i128) as i64
    }

    /// Номер первого кадра на частоте `rate`, который начинается не раньше этого момента
    /// (округление вверх). Элемент ленты звучит на кадрах от `pos.to_frames_ceil()` до
    /// `end.to_frames_ceil()`, не включая последний: соседние элементы встают встык.
    pub fn to_frames_ceil(self, rate: u32) -> i64 {
        let scaled = self.0 as i128 * rate as i128;
        (-(-scaled).div_euclid(TICKS_PER_SECOND as i128)) as i64
    }

    /// Номер ближайшего кадра на частоте `rate`.
    pub fn to_frames_round(self, rate: u32) -> i64 {
        div_round(self.0 as i128 * rate as i128, TICKS_PER_SECOND as i128) as i64
    }

    /// Ближайшая граница кадра на частоте `rate`.
    pub fn snap_to_frames(self, rate: u32) -> Time {
        Time::from_frames(self.to_frames_round(rate), rate)
    }

    pub fn is_zero(self) -> bool {
        self.0 == 0
    }

    pub fn max(self, other: Time) -> Time {
        Time(self.0.max(other.0))
    }

    pub fn min(self, other: Time) -> Time {
        Time(self.0.min(other.0))
    }

    pub fn clamp(self, low: Time, high: Time) -> Time {
        Time(self.0.clamp(low.0, high.0.max(low.0)))
    }

    /// Доля `num / den` от этой длительности, с округлением до тика.
    pub fn scale(self, num: i64, den: i64) -> Time {
        if den == 0 {
            return Time::ZERO;
        }
        Time(div_round(self.0 as i128 * num as i128, den as i128) as i64)
    }
}

fn div_round(a: i128, b: i128) -> i128 {
    let (q, r) = (a.div_euclid(b), a.rem_euclid(b));
    if r * 2 >= b {
        q + 1
    } else {
        q
    }
}

impl Add for Time {
    type Output = Time;
    fn add(self, rhs: Time) -> Time {
        Time(self.0.saturating_add(rhs.0))
    }
}

impl Sub for Time {
    type Output = Time;
    fn sub(self, rhs: Time) -> Time {
        Time(self.0.saturating_sub(rhs.0))
    }
}

impl Neg for Time {
    type Output = Time;
    fn neg(self) -> Time {
        Time(self.0.saturating_neg())
    }
}

impl AddAssign for Time {
    fn add_assign(&mut self, rhs: Time) {
        *self = *self + rhs;
    }
}

impl SubAssign for Time {
    fn sub_assign(&mut self, rhs: Time) {
        *self = *self - rhs;
    }
}

impl fmt::Debug for Time {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:.6}s", self.as_secs_f64())
    }
}

/// Время для показа: `м:сс.ммм`, от часа `ч:мм:сс.ммм`.
pub fn format_clock(time: Time) -> String {
    let negative = time.0 < 0;
    let total_ms = div_round(time.0.unsigned_abs() as i128 * 1000, TICKS_PER_SECOND as i128) as u64;
    let (ms, total_s) = (total_ms % 1000, total_ms / 1000);
    let (s, total_m) = (total_s % 60, total_s / 60);
    let (m, h) = (total_m % 60, total_m / 60);
    let sign = if negative && total_ms > 0 { "-" } else { "" };
    if h > 0 {
        format!("{sign}{h}:{m:02}:{s:02}.{ms:03}")
    } else {
        format!("{sign}{m}:{s:02}.{ms:03}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_rates_divide_the_tick() {
        for rate in [
            8_000, 11_025, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 88_200, 96_000, 176_400, 192_000,
        ] {
            assert_eq!(TICKS_PER_SECOND % rate, 0, "частота {rate}");
        }
    }

    #[test]
    fn frames_round_trip_exactly() {
        for rate in [44_100u32, 48_000, 96_000] {
            for frame in [0i64, 1, 2, 479, 48_000, 123_456_789, 48_000 * 3600 * 5] {
                let t = Time::from_frames(frame, rate);
                assert_eq!(t.to_frames(rate), frame);
                assert_eq!(t.to_frames_round(rate), frame);
                assert_eq!(t.snap_to_frames(rate), t);
            }
        }
    }

    #[test]
    fn to_frames_floors_and_handles_negative_time() {
        let one = Time::from_frames(1, 48_000);
        assert_eq!(Time(one.0 - 1).to_frames(48_000), 0);
        assert_eq!(Time(one.0 * 2 - 1).to_frames(48_000), 1);
        assert_eq!(Time(-1).to_frames(48_000), -1);
        assert_eq!(Time(-one.0).to_frames(48_000), -1);
        assert_eq!(Time(one.0 / 2).to_frames_round(48_000), 1);
        assert_eq!(Time(one.0 / 2 - 1).to_frames_round(48_000), 0);
    }

    #[test]
    fn to_frames_ceil_takes_the_first_frame_not_before_the_moment() {
        let one = Time::from_frames(1, 48_000);
        assert_eq!(Time::ZERO.to_frames_ceil(48_000), 0);
        assert_eq!(Time(1).to_frames_ceil(48_000), 1);
        assert_eq!(one.to_frames_ceil(48_000), 1);
        assert_eq!(Time(one.0 + 1).to_frames_ceil(48_000), 2);
        assert_eq!(Time(-1).to_frames_ceil(48_000), 0);
        assert_eq!(Time(-one.0).to_frames_ceil(48_000), -1);
        assert_eq!(Time(-one.0 - 1).to_frames_ceil(48_000), -1);
        // на границе кадра все три округления совпадают
        let t = Time::from_frames(12_345, 44_100);
        assert_eq!(t.to_frames_ceil(44_100), 12_345);
        assert_eq!(t.to_frames(44_100), 12_345);
    }

    #[test]
    fn seconds_convert_both_ways() {
        assert_eq!(Time::from_secs_f64(1.5).0, TICKS_PER_SECOND * 3 / 2);
        assert_eq!(Time::from_secs(2).as_secs_f64(), 2.0);
        assert_eq!(Time::from_millis(250).as_secs_f64(), 0.25);
        assert_eq!(Time::from_secs_f64(f64::NAN), Time::ZERO);
        assert_eq!(Time::from_secs(10).scale(1, 4), Time::from_millis(2500));
    }

    #[test]
    fn clock_text() {
        assert_eq!(format_clock(Time::ZERO), "0:00.000");
        assert_eq!(format_clock(Time::from_millis(61_250)), "1:01.250");
        assert_eq!(format_clock(Time::from_secs(3600 + 62)), "1:01:02.000");
        assert_eq!(format_clock(Time::from_millis(-1500)), "-0:01.500");
    }
}
