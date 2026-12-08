//! Числа словами для ученика: «120 мс», «0:07,2», «−16,2 LUFS».
//!
//! Запятая вместо точки и настоящий минус, как пишут по-русски. Так же показывает числа
//! приложение MixPilot: отчёты двух программ читаются одинаково.

/// Число с `digits` знаками после запятой. Половина округляется от нуля; у нуля минуса нет.
pub fn fixed(value: f64, digits: usize) -> String {
    let scale = 10f64.powi(digits as i32);
    let rounded = (value.abs() * scale + 0.5).floor() / scale;
    let sign = if value < 0.0 && rounded > 0.0 { "−" } else { "" };
    format!("{sign}{rounded:.digits$}").replace('.', ",")
}

/// Длительность: до секунды в миллисекундах, дальше в секундах.
pub fn seconds(value: f64) -> String {
    if !value.is_finite() {
        return "—".into();
    }
    let millis = (value * 1000.0).round() as i64;
    // 999,6 мс округляется до целой секунды: её и пишем секундой
    if millis.abs() < 1000 {
        format!("{millis} мс").replace('-', "−")
    } else {
        format!("{} с", fixed(value, 2))
    }
}

/// Место на ленте: минуты, секунды и десятые.
pub fn position(value: f64) -> String {
    if !value.is_finite() {
        return "—".into();
    }
    // сначала округление до десятых, потом деление на минуты: иначе 59,96 с стало бы «0:60,0»
    let tenths = (value.abs() * 10.0 + 0.5).floor() as i64;
    let sign = if value < 0.0 && tenths > 0 { "−" } else { "" };
    format!("{sign}{}:{:02},{}", tenths / 600, tenths % 600 / 10, tenths % 10)
}

/// Уровень в децибелах с единицей: «−16,2 LUFS», «+1,5 дБ», а у тишины «−∞».
pub fn level(value: f64, unit: &str) -> String {
    if value == f64::NEG_INFINITY || value < -150.0 {
        "−∞".into()
    } else if !value.is_finite() {
        "—".into()
    } else {
        let plus = if value > 0.0 { "+" } else { "" };
        format!("{plus}{} {unit}", fixed(value, 1))
    }
}

/// Уровень в децибелах без привязки к шкале.
pub fn decibels(value: f64) -> String {
    level(value, "дБ")
}

pub fn hertz(value: f64) -> String {
    if !value.is_finite() {
        "—".into()
    } else if value >= 1000.0 {
        format!(
            "{} кГц",
            fixed(value / 1000.0, if value >= 10_000.0 { 0 } else { 1 })
        )
    } else {
        format!("{} Гц", value.round() as i64)
    }
}

/// Целое: число элементов, дорожек, щелчков.
pub fn whole(value: f64) -> String {
    if value.is_finite() {
        format!("{}", value.round() as i64).replace('-', "−")
    } else {
        "—".into()
    }
}

/// Число как есть: целое без дробной части, остальные с двумя знаками.
pub fn number(value: f64) -> String {
    if value.is_finite() {
        fixed(value, if value.fract() == 0.0 { 0 } else { 2 })
    } else {
        "—".into()
    }
}

pub fn yes_no(value: bool) -> &'static str {
    if value {
        "да"
    } else {
        "нет"
    }
}

/// Панорама и другие доли в процентах со знаком.
pub fn percent(value: f64) -> String {
    if value.is_finite() {
        let rounded = value.round() as i64;
        let plus = if rounded > 0 { "+" } else { "" };
        format!("{plus}{rounded}%").replace('-', "−")
    } else {
        "—".into()
    }
}

/// Сколько чего, с нужным окончанием: «1 точка», «3 точки», «11 точек». Слова даются для
/// одного, для двух и для пяти.
pub fn count(n: usize, one: &str, two: &str, five: &str) -> String {
    let word = match (n % 10, n % 100) {
        (_, 11..=14) => five,
        (1, _) => one,
        (2..=4, _) => two,
        _ => five,
    };
    format!("{n} {word}")
}

/// Время занятия: «45 с», «3 мин 20 с».
pub fn minutes(seconds: u64) -> String {
    if seconds < 60 {
        format!("{seconds} с")
    } else {
        format!("{} мин {} с", seconds / 60, seconds % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_written_the_russian_way() {
        assert_eq!(fixed(1.25, 1), "1,3");
        assert_eq!(fixed(-1.25, 1), "−1,3");
        assert_eq!(fixed(-0.04, 1), "0,0");
        assert_eq!(fixed(16.0, 0), "16");
        assert_eq!(number(2.0), "2");
        assert_eq!(number(0.333), "0,33");
        assert_eq!(number(f64::NAN), "—");
        assert_eq!(whole(3.0), "3");
        assert_eq!(whole(-2.0), "−2");
        assert_eq!(whole(f64::INFINITY), "—");
    }

    #[test]
    fn durations_switch_to_milliseconds_below_a_second() {
        assert_eq!(seconds(0.012), "12 мс");
        assert_eq!(seconds(0.9996), "1,00 с");
        assert_eq!(seconds(1.0), "1,00 с");
        assert_eq!(seconds(2.345), "2,35 с");
        assert_eq!(seconds(-0.25), "−250 мс");
        assert_eq!(seconds(f64::NAN), "—");
        assert_eq!(minutes(45), "45 с");
        assert_eq!(minutes(200), "3 мин 20 с");
    }

    #[test]
    fn positions_are_minutes_and_seconds() {
        assert_eq!(position(0.0), "0:00,0");
        assert_eq!(position(7.24), "0:07,2");
        assert_eq!(position(59.96), "1:00,0");
        assert_eq!(position(125.5), "2:05,5");
        assert_eq!(position(f64::NAN), "—");
    }

    #[test]
    fn levels_carry_their_unit_and_sign() {
        assert_eq!(level(-16.23, "LUFS"), "−16,2 LUFS");
        assert_eq!(level(1.5, "дБ"), "+1,5 дБ");
        assert_eq!(level(0.0, "dBTP"), "0,0 dBTP");
        assert_eq!(level(f64::NEG_INFINITY, "дБFS"), "−∞");
        assert_eq!(level(-200.0, "дБFS"), "−∞");
        assert_eq!(level(f64::NAN, "дБFS"), "—");
        assert_eq!(decibels(-3.0), "−3,0 дБ");
    }

    #[test]
    fn frequencies_and_shares_read_naturally() {
        assert_eq!(hertz(440.0), "440 Гц");
        assert_eq!(hertz(1500.0), "1,5 кГц");
        assert_eq!(hertz(48_000.0), "48 кГц");
        assert_eq!(percent(-30.2), "−30%");
        assert_eq!(percent(12.0), "+12%");
        assert_eq!(percent(0.0), "0%");
        assert_eq!(yes_no(true), "да");
        assert_eq!(yes_no(false), "нет");
    }

    #[test]
    fn counts_take_the_right_ending() {
        let points = |n| count(n, "точка", "точки", "точек");
        let words: Vec<String> = [0, 1, 2, 4, 5, 11, 12, 14, 21, 22, 25, 101, 111, 112]
            .into_iter()
            .map(points)
            .collect();
        assert_eq!(
            words,
            [
                "0 точек",
                "1 точка",
                "2 точки",
                "4 точки",
                "5 точек",
                "11 точек",
                "12 точек",
                "14 точек",
                "21 точка",
                "22 точки",
                "25 точек",
                "101 точка",
                "111 точек",
                "112 точек"
            ]
        );
    }
}
