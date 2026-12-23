//! Строки: чистка того, что прислал сайт, адреса, числа словами.

use chrono::{DateTime, Local};
use serde_json::Value;

/// Первые `max` знаков.
pub fn cut(text: &str, max: usize) -> &str {
    match text.char_indices().nth(max) {
        Some((at, _)) => &text[..at],
        None => text,
    }
}

/// Строка от сайта или из файла одной строкой: управляющие знаки — пробелами, края обрезаны, не
/// длиннее `max` знаков. Не строка — пусто.
pub fn line(value: Option<&Value>, max: usize) -> String {
    let Some(text) = value.and_then(Value::as_str) else {
        return String::new();
    };
    one_line(text, max)
}

/// То же для обычной строки.
pub fn one_line(text: &str, max: usize) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last_control = false;
    for c in text.chars() {
        let control = c.is_control();
        if !control {
            out.push(c);
        } else if !last_control {
            out.push(' ');
        }
        last_control = control;
    }
    cut(out.trim(), max).trim_end().to_string()
}

/// Адрес страницы от сайта: только http и https, не длиннее 500 знаков. Его открывает браузер, и
/// ничего другого сайт прислать не должен.
pub fn web_address(value: Option<&Value>) -> Option<String> {
    let text = value?.as_str()?;
    if text.chars().count() > 500 {
        return None;
    }
    let url = reqwest::Url::parse(text).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.to_string())
}

/// Кусок адреса: всё, кроме букв, цифр и `-_.~`, записывается через `%`.
pub fn encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Сколько ждать, словами: «40 с», «3 мин», «2 ч».
pub fn wait(ms: i64) -> String {
    let seconds = (ms.max(1000) + 999) / 1000;
    if seconds < 90 {
        format!("{seconds} с")
    } else if seconds < 90 * 60 {
        format!("{} мин", (seconds + 59) / 60)
    } else {
        format!("{} ч", (seconds + 3599) / 3600)
    }
}

/// Когда это было по часам этого компьютера: «сегодня в 14:05», «21.12.2026 в 9:30». Время — в
/// миллисекундах от 1970 года.
pub fn when(ms: i64) -> String {
    when_seen(ms, Local::now())
}

fn when_seen(ms: i64, now: DateTime<Local>) -> String {
    let Some(then) = DateTime::from_timestamp_millis(ms) else {
        return String::new();
    };
    let then = then.with_timezone(&Local);
    let clock = then.format("%-H:%M");
    if then.date_naive() == now.date_naive() {
        format!("сегодня в {clock}")
    } else {
        format!("{} в {clock}", then.format("%d.%m.%Y"))
    }
}

/// Размер файла: «740 КБ», «312 МБ», «1,6 ГБ».
pub fn size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let bytes = bytes as f64;
    if bytes < KB * KB {
        format!("{} КБ", (bytes / KB).ceil().max(1.0))
    } else if bytes < KB * KB * KB {
        let mb = bytes / KB / KB;
        if mb < 10.0 {
            format!("{mb:.1} МБ").replace('.', ",")
        } else {
            format!("{} МБ", mb.round())
        }
    } else {
        format!("{:.1} ГБ", bytes / KB / KB / KB).replace('.', ",")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn lines_from_the_site_stay_one_line() {
        assert_eq!(
            line(Some(&json!("  Анна\u{1}\u{2}\nПетрова  ")), 80),
            "Анна Петрова"
        );
        assert_eq!(line(Some(&json!("абвгд")), 3), "абв");
        assert_eq!(line(Some(&json!("аб  вгд")), 3), "аб");
        assert_eq!(line(Some(&json!(12)), 80), "");
        assert_eq!(line(None, 80), "");
        assert_eq!(cut("я", 5), "я");
    }

    #[test]
    fn only_web_addresses_are_opened() {
        let address = |text: &str| web_address(Some(&json!(text)));
        assert_eq!(
            address("https://mchat-ai.com/link/12345678").as_deref(),
            Some("https://mchat-ai.com/link/12345678")
        );
        assert_eq!(address("file:///C:/Windows/notepad.exe"), None);
        assert_eq!(address("javascript:alert(1)"), None);
        assert_eq!(address("не адрес"), None);
        assert_eq!(address(&format!("https://a.b/{}", "x".repeat(500))), None);
        assert_eq!(web_address(None), None);
    }

    #[test]
    fn moments_are_told_by_the_clock_of_this_computer() {
        use chrono::TimeZone;
        let at = |day: u32, hour: u32, minute: u32| {
            Local.with_ymd_and_hms(2026, 12, day, hour, minute, 0).unwrap()
        };
        let now = at(23, 18, 0);
        assert_eq!(when_seen(at(23, 9, 5).timestamp_millis(), now), "сегодня в 9:05");
        assert_eq!(
            when_seen(at(21, 14, 30).timestamp_millis(), now),
            "21.12.2026 в 14:30"
        );
        assert_eq!(when_seen(i64::MAX, now), "");
    }

    #[test]
    fn numbers_read_like_words() {
        assert_eq!(wait(0), "1 с");
        assert_eq!(wait(40_000), "40 с");
        assert_eq!(wait(150_000), "3 мин");
        assert_eq!(wait(7_200_000), "2 ч");
        assert_eq!(size(10), "1 КБ");
        assert_eq!(size(740 * 1024), "740 КБ");
        assert_eq!(size(3 * 1024 * 1024 + 512 * 1024), "3,5 МБ");
        assert_eq!(size(312 * 1024 * 1024), "312 МБ");
        assert_eq!(size(1_717_986_918), "1,6 ГБ");
        assert_eq!(
            encode("Материалы/a b.wav"),
            "%D0%9C%D0%B0%D1%82%D0%B5%D1%80%D0%B8%D0%B0%D0%BB%D1%8B%2Fa%20b.wav"
        );
    }
}
