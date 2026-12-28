//! Какой кусок ленты виден в окне: масштаб, прокрутка и деления линейки.
//!
//! Здесь только арифметика: рисование в `timeline`.

use mixpilot_editor_core::Time;

/// Самый крупный масштаб, точек экрана на секунду: на 48 кГц это 16 точек на сэмпл.
pub const MAX_PX_PER_SEC: f64 = 768_000.0;
/// Самый мелкий: больше пяти часов в окне шириной в тысячу точек.
pub const MIN_PX_PER_SEC: f64 = 0.05;
/// Масштаб нового окна: десять секунд на тысячу точек.
pub const DEFAULT_PX_PER_SEC: f64 = 100.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimeView {
    /// Точек экрана на секунду.
    pub px_per_sec: f64,
    /// Время у левого края ленты, секунды. Не меньше нуля.
    pub left: f64,
}

impl Default for TimeView {
    fn default() -> Self {
        TimeView {
            px_per_sec: DEFAULT_PX_PER_SEC,
            left: 0.0,
        }
    }
}

impl TimeView {
    /// Где на ленте момент `time`: точки от левого края ленты (может быть за её пределами).
    pub fn x_of(&self, time: Time) -> f64 {
        (time.as_secs_f64() - self.left) * self.px_per_sec
    }

    /// Какой момент под точкой `x` (от левого края ленты). Левее начала проекта — ноль.
    pub fn time_at(&self, x: f64) -> Time {
        Time::from_secs_f64(self.secs_at(x).max(0.0))
    }

    pub fn secs_at(&self, x: f64) -> f64 {
        self.left + x / self.px_per_sec
    }

    /// Изменить масштаб в `factor` раз так, чтобы момент под точкой `x` остался под ней.
    pub fn zoom_around(&mut self, x: f64, factor: f64) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let anchor = self.secs_at(x);
        self.px_per_sec = (self.px_per_sec * factor).clamp(MIN_PX_PER_SEC, MAX_PX_PER_SEC);
        self.put(anchor, x);
    }

    /// Прокрутить так, чтобы момент `secs` встал под точку `x`. Левее начала проекта лента не
    /// уходит.
    pub fn put(&mut self, secs: f64, x: f64) {
        self.left = (secs - x / self.px_per_sec).max(0.0);
    }

    /// Прокрутить на `dx` точек: положительное значение сдвигает окно вправо по времени.
    pub fn scroll_px(&mut self, dx: f64) {
        self.left = (self.left + dx / self.px_per_sec).max(0.0);
    }

    /// Показать отрезок от нуля до `duration` целиком, с небольшим запасом справа.
    pub fn fit(&mut self, duration: Time, width: f64) {
        let secs = duration.as_secs_f64();
        self.left = 0.0;
        self.px_per_sec = if secs > 0.0 && width > 1.0 {
            (width / (secs * 1.04)).clamp(MIN_PX_PER_SEC, MAX_PX_PER_SEC)
        } else {
            DEFAULT_PX_PER_SEC
        };
    }

    /// Если момент не виден, прокрутить так, чтобы он оказался в окне: ушедший за правый край
    /// встаёт у левого (лента «перелистывается»), ушедший за левый — тоже у левого с запасом.
    pub fn reveal(&mut self, time: Time, width: f64) {
        let x = self.x_of(time);
        if x < 0.0 || x > width {
            let margin = (width * 0.1) / self.px_per_sec;
            self.left = (time.as_secs_f64() - margin).max(0.0);
        }
    }
}

/// Деления линейки.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ticks {
    /// Шаг подписанных делений, секунды.
    pub major: f64,
    /// На сколько частей подписанный шаг делят короткие деления.
    pub parts: u32,
    /// Сколько знаков после запятой в подписи секунд.
    pub decimals: usize,
}

/// (шаг в секундах, на сколько частей он делится, знаков после запятой)
const STEPS: [(f64, u32, usize); 26] = [
    (0.0001, 5, 4),
    (0.0002, 4, 4),
    (0.0005, 5, 4),
    (0.001, 5, 3),
    (0.002, 4, 3),
    (0.005, 5, 3),
    (0.01, 5, 2),
    (0.02, 4, 2),
    (0.05, 5, 2),
    (0.1, 5, 1),
    (0.2, 4, 1),
    (0.5, 5, 1),
    (1.0, 5, 0),
    (2.0, 4, 0),
    (5.0, 5, 0),
    (10.0, 5, 0),
    (15.0, 3, 0),
    (30.0, 6, 0),
    (60.0, 6, 0),
    (120.0, 4, 0),
    (300.0, 5, 0),
    (600.0, 5, 0),
    (900.0, 3, 0),
    (1800.0, 6, 0),
    (3600.0, 6, 0),
    (7200.0, 4, 0),
];

/// Подобрать деления, чтобы между подписанными было не меньше `min_px` точек.
pub fn ticks(px_per_sec: f64, min_px: f64) -> Ticks {
    let (major, parts, decimals) = STEPS
        .iter()
        .copied()
        .find(|(step, _, _)| step * px_per_sec >= min_px)
        .unwrap_or(STEPS[STEPS.len() - 1]);
    Ticks {
        major,
        parts,
        decimals,
    }
}

/// Подпись деления: «м:сс», «ч:мм:сс», с долями секунды, если шаг мельче секунды.
pub fn tick_label(secs: f64, decimals: usize) -> String {
    // целые десятитысячные: на них лежит любое деление, и дроби не дают «0:59.9999»
    let units = (secs.max(0.0) * 10_000.0).round() as u64;
    let whole = units / 10_000;
    let (h, m, s) = (whole / 3600, whole / 60 % 60, whole % 60);
    let mut text = if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    };
    if decimals > 0 {
        let frac = format!("{:04}", units % 10_000);
        text.push('.');
        text.push_str(&frac[..decimals.min(4)]);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(s: f64) -> Time {
        Time::from_secs_f64(s)
    }

    #[test]
    fn points_and_moments_convert_both_ways() {
        let view = TimeView {
            px_per_sec: 50.0,
            left: 2.0,
        };
        assert_eq!(view.x_of(secs(2.0)), 0.0);
        assert_eq!(view.x_of(secs(4.0)), 100.0);
        assert_eq!(view.x_of(secs(1.0)), -50.0);
        assert_eq!(view.time_at(100.0), secs(4.0));
        // левее начала проекта времени нет
        assert_eq!(view.time_at(-500.0), Time::ZERO);
    }

    #[test]
    fn zoom_keeps_the_moment_under_the_pointer() {
        let mut view = TimeView {
            px_per_sec: 100.0,
            left: 10.0,
        };
        let before = view.secs_at(300.0);
        view.zoom_around(300.0, 2.0);
        assert_eq!(view.px_per_sec, 200.0);
        assert!((view.secs_at(300.0) - before).abs() < 1e-9);
        view.zoom_around(300.0, 0.25);
        assert_eq!(view.px_per_sec, 50.0);
        assert!((view.secs_at(300.0) - before).abs() < 1e-9);
    }

    #[test]
    fn a_moment_is_put_under_the_pointer_unless_the_project_starts_there() {
        let mut view = TimeView {
            px_per_sec: 100.0,
            left: 10.0,
        };
        view.put(12.0, 500.0);
        assert_eq!(view.left, 7.0);
        assert_eq!(view.secs_at(500.0), 12.0);
        // указатель левее ленты, над панелями дорожек: счёт тот же
        view.put(12.0, -100.0);
        assert_eq!(view.left, 13.0);
        // раньше начала проекта показывать нечего: лента упирается в него
        view.put(2.0, 500.0);
        assert_eq!(view.left, 0.0);
        assert_eq!(view.px_per_sec, 100.0);
    }

    #[test]
    fn zoom_and_scroll_stay_in_bounds() {
        let mut view = TimeView::default();
        view.zoom_around(0.0, 1e12);
        assert_eq!(view.px_per_sec, MAX_PX_PER_SEC);
        view.zoom_around(0.0, 1e-30);
        assert_eq!(view.px_per_sec, MIN_PX_PER_SEC);
        view.zoom_around(0.0, f64::NAN);
        view.zoom_around(0.0, -1.0);
        assert_eq!(view.px_per_sec, MIN_PX_PER_SEC);

        let mut view = TimeView::default();
        view.scroll_px(250.0);
        assert_eq!(view.left, 2.5);
        view.scroll_px(-10_000.0);
        assert_eq!(view.left, 0.0);
        // отдаление у самого начала не уводит левее нуля
        view.zoom_around(500.0, 0.1);
        assert_eq!(view.left, 0.0);
    }

    #[test]
    fn fit_shows_the_whole_project() {
        let mut view = TimeView {
            px_per_sec: 3.0,
            left: 77.0,
        };
        view.fit(secs(90.0), 1000.0);
        assert_eq!(view.left, 0.0);
        let end = view.x_of(secs(90.0));
        assert!(end > 900.0 && end < 1000.0, "конец на {end}");
        // пустой проект: обычный масштаб
        view.fit(Time::ZERO, 1000.0);
        assert_eq!(view, TimeView::default());
    }

    #[test]
    fn reveal_scrolls_only_when_needed() {
        let mut view = TimeView {
            px_per_sec: 100.0,
            left: 10.0,
        };
        view.reveal(secs(15.0), 1000.0);
        assert_eq!(view.left, 10.0);
        // ушло за правый край: момент встаёт у левого края с запасом в десятую окна
        view.reveal(secs(20.5), 1000.0);
        assert_eq!(view.left, 19.5);
        view.reveal(secs(3.0), 1000.0);
        assert_eq!(view.left, 2.0);
        view.reveal(secs(0.2), 1000.0);
        assert_eq!(view.left, 0.0);
    }

    #[test]
    fn ruler_steps_follow_the_zoom() {
        let step = |px_per_sec: f64| ticks(px_per_sec, 80.0).major;
        assert_eq!(step(100.0), 1.0);
        assert_eq!(step(10.0), 10.0);
        assert_eq!(step(1.0), 120.0);
        assert_eq!(step(0.05), 1800.0);
        assert_eq!(step(0.01), 7200.0);
        assert_eq!(step(2000.0), 0.05);
        assert_eq!(step(48_000.0), 0.002);
        assert_eq!(step(MAX_PX_PER_SEC), 0.0002);
        // между подписями всегда хватает места
        let mut px = MIN_PX_PER_SEC * 40.0;
        while px <= MAX_PX_PER_SEC {
            let t = ticks(px, 80.0);
            assert!(t.major * px >= 80.0, "масштаб {px}");
            assert!(t.major * px < 80.0 * 6.5, "масштаб {px}: слишком редко");
            px *= 1.3;
        }
    }

    #[test]
    fn ruler_labels() {
        assert_eq!(tick_label(0.0, 0), "0:00");
        assert_eq!(tick_label(75.0, 0), "1:15");
        assert_eq!(tick_label(3600.0 + 62.0, 0), "1:01:02");
        assert_eq!(tick_label(1.5, 1), "0:01.5");
        assert_eq!(tick_label(59.95, 2), "0:59.95");
        assert_eq!(tick_label(0.3 * 3.0, 1), "0:00.9");
        assert_eq!(tick_label(0.0001 * 7.0, 4), "0:00.0007");
        assert_eq!(tick_label(59.99999, 0), "1:00");
    }
}
