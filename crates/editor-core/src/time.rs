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

    /// Из миллисекунд с дробной частью, с округлением до ближайшего тика. Не число и бесконечность
    /// дают ноль.
    pub fn from_millis_f64(ms: f64) -> Time {
        Time::from_secs_f64(ms / 1000.0)
    }

    pub fn as_secs_f64(self) -> f64 {
        self.0 as f64 / TICKS_PER_SECOND as f64
    }

    pub fn as_millis_f64(self) -> f64 {
        self.as_secs_f64() * 1000.0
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

/// Время, набранное человеком: «12:34», «1:02:03», «12:34,5» или секунды числом («754», «2,5»).
/// Секунды после двоеточия и минуты после часов меньше 60, дробь пишется через точку или
/// запятую. Отрицательного времени не бывает.
pub fn parse_clock(text: &str) -> Option<Time> {
    let text = text.trim().replace(',', ".");
    let parts: Vec<&str> = text.split(':').collect();
    if parts.len() > 3 {
        return None;
    }
    let (whole, last) = parts.split_at(parts.len() - 1);
    let digits = |s: &str| s.chars().all(|c| c.is_ascii_digit());
    // секунды: целые и до девяти знаков после точки
    let (int, frac) = last[0].split_once('.').unwrap_or((last[0], ""));
    if (int.is_empty() && frac.is_empty()) || !digits(int) || !digits(frac) || frac.len() > 9 {
        return None;
    }
    let mut secs: i64 = if int.is_empty() { 0 } else { int.parse().ok()? };
    if !whole.is_empty() && secs >= 60 {
        return None;
    }
    let frac_ticks = if frac.is_empty() {
        0
    } else {
        let n: i128 = frac.parse().ok()?;
        div_round(n * TICKS_PER_SECOND as i128, 10i128.pow(frac.len() as u32)) as i64
    };
    // минуты, а перед ними часы
    for (i, part) in whole.iter().rev().enumerate() {
        if part.is_empty() || !digits(part) {
            return None;
        }
        let value: i64 = part.parse().ok()?;
        if i == 0 && whole.len() == 2 && value >= 60 {
            return None;
        }
        let scale = if i == 0 { 60 } else { 3600 };
        secs = secs.checked_add(value.checked_mul(scale)?)?;
    }
    Some(Time(secs.checked_mul(TICKS_PER_SECOND)?.checked_add(frac_ticks)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_time_is_read_like_a_clock() {
        assert_eq!(parse_clock("12:34"), Some(Time::from_secs(754)));
        assert_eq!(parse_clock(" 12:34 "), Some(Time::from_secs(754)));
        assert_eq!(parse_clock("12:34.000"), Some(Time::from_secs(754)));
        assert_eq!(
            parse_clock("1234"),
            Some(Time::from_secs(1234)),
            "без двоеточия — секунды"
        );
        assert_eq!(parse_clock("1:02:03"), Some(Time::from_secs(3723)));
        assert_eq!(parse_clock("0:05,5"), Some(Time::from_millis(5500)));
        assert_eq!(parse_clock("0:05.25"), Some(Time::from_millis(5250)));
        assert_eq!(parse_clock("2,5"), Some(Time::from_millis(2500)));
        assert_eq!(parse_clock(".5"), Some(Time::from_millis(500)));
        assert_eq!(parse_clock("0"), Some(Time::ZERO));
        // наносекунда — 0,7 тика: дробь округляется до ближайшего тика
        assert_eq!(parse_clock("0.000000001"), Some(Time(1)));
        // то, что показывают часы, читается обратно в то же время
        let shown = Time::from_millis(3_723_456);
        assert_eq!(parse_clock(&format_clock(shown)), Some(shown));
        for wrong in [
            "",
            " ",
            ":",
            ":30",
            "1:75",
            "1:60:00",
            "-3",
            "12:34:56:78",
            "1:02:03:04",
            "1e3",
            "12:3a",
            "1..5",
            "1,2,3",
            "0.0000000001",
        ] {
            assert_eq!(parse_clock(wrong), None, "«{wrong}»");
        }
    }

    #[test]
    fn common_rates_divide_the_tick() {
        for rate in [
            8_000, 11_025, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 88_200, 96_000, 176_400, 192_000,
        ] {
            assert_eq!(TICKS_PER_SECOND % rate, 0, "частота {rate}");
        }
    }

    #[test]
    fn milliseconds_with_a_fraction_go_there_and_back() {
        assert_eq!(Time::from_millis_f64(42.0), Time::from_millis(42));
        assert_eq!(Time::from_millis_f64(-0.5), Time(-352_800));
        assert_eq!(Time::from_millis_f64(f64::NAN), Time::ZERO);
        for ms in [0.0, 0.01, -42.05, 999.99, -1000.0] {
            let back = Time::from_millis_f64(ms).as_millis_f64();
            assert!((back - ms).abs() < 1e-6, "{ms}: {back}");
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
