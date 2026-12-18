//! Индикаторы уровня: шкала в децибелах, столбики каналов и цифра самого громкого пика.
//!
//! Столбик поднимается до пика сразу, а опускается плавно, как у стрелки: так короткий удар
//! успевают увидеть. Цифра над столбиком — самый громкий пик с момента сброса; дошло до 0 дБFS —
//! цифра красная и держится красной, пока её не сбросят. Откуда берутся пики, решает окно: здесь
//! только то, как индикатор выглядит и как движется.

use crate::theme;
use egui::{pos2, Color32, Painter, Rect, Stroke};

/// Низ шкалы индикатора, дБ: тише — пусто.
pub const FLOOR_DB: f32 = -60.0;
/// Верх шкалы, дБ: перегруз видно и выше нуля.
pub const TOP_DB: f32 = 6.0;
/// Как быстро столбик опускается, дБ в секунду.
pub const FALL_DB_PER_SEC: f32 = 24.0;
/// Отметки на шкале, дБ.
pub const MARKS: [f32; 6] = [0.0, -6.0, -12.0, -24.0, -36.0, -48.0];

/// Один канал индикатора.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Channel {
    /// Высота столбика, дБ.
    pub level_db: f32,
    /// Самый громкий пик с момента сброса, множитель: 0 — пиков не было.
    pub peak: f32,
}

impl Default for Channel {
    fn default() -> Self {
        Channel {
            level_db: f32::NEG_INFINITY,
            peak: 0.0,
        }
    }
}

impl Channel {
    /// Пришёл пик (множитель): столбик сразу поднимается до него, если стоял ниже, а цифра
    /// запоминает самый громкий.
    pub fn raise(&mut self, peak: f32) {
        self.level_db = self.level_db.max(db(peak));
        self.peak = self.peak.max(peak);
    }

    /// Прошло `seconds` секунд: столбик опускается, а ниже шкалы пропадает совсем. Цифра пика
    /// остаётся.
    pub fn fall(&mut self, seconds: f32) {
        self.level_db -= FALL_DB_PER_SEC * seconds;
        if self.level_db < FLOOR_DB - 1.0 {
            self.level_db = f32::NEG_INFINITY;
        }
    }

    /// Был перегруз: пик дошёл до полной шкалы.
    pub fn clipped(&self) -> bool {
        self.peak >= 1.0
    }
}

/// Множитель в децибелах; тишина — минус бесконечность.
fn db(gain: f32) -> f32 {
    if gain > 0.0 {
        20.0 * gain.log10()
    } else {
        f32::NEG_INFINITY
    }
}

/// Цифра пика: «−3,2», «+0,4», а без пиков «−∞».
pub fn peak_text(peak: f32) -> String {
    if peak <= 0.0 {
        return "−∞".into();
    }
    let value = (db(peak) * 10.0).round() / 10.0;
    let text = format!("{:.1}", value.abs()).replace('.', ",");
    if value < 0.0 {
        format!("−{text}")
    } else if value > 0.0 {
        format!("+{text}")
    } else {
        text
    }
}

/// Цвет цифры пика: красный, если был перегруз.
pub fn peak_color(channels: &[Channel]) -> Color32 {
    if channels.iter().any(Channel::clipped) {
        theme::error()
    } else {
        theme::text_dim()
    }
}

/// Доля шкалы, на которой стоит уровень `db`: 0 — низ, 1 — верх.
pub fn share(db: f32) -> f32 {
    ((db - FLOOR_DB) / (TOP_DB - FLOOR_DB)).clamp(0.0, 1.0)
}

/// Столбик одного канала: снизу вверх (`vertical`) или слева направо. Цвет меняется по высоте:
/// так видно, в какой зоне уровень, даже не глядя на шкалу.
fn bar(painter: &Painter, rect: Rect, level_db: f32, vertical: bool) {
    painter.rect_filled(rect, 0.0, theme::well());
    let top = share(level_db);
    if top <= 0.0 {
        return;
    }
    // зоны по цвету: до −12 зелёная, до нуля жёлтая, у самого нуля и выше красная
    let zones = [
        (FLOOR_DB, -12.0, theme::ok()),
        (-12.0, -0.5, theme::warning()),
        (-0.5, TOP_DB, theme::error()),
    ];
    for (from, to, fill) in zones {
        let (a, b) = (share(from), share(to).min(top));
        if b <= a {
            continue;
        }
        let part = if vertical {
            Rect::from_x_y_ranges(
                rect.x_range(),
                rect.bottom() - b * rect.height()..=rect.bottom() - a * rect.height(),
            )
        } else {
            Rect::from_x_y_ranges(
                rect.left() + a * rect.width()..=rect.left() + b * rect.width(),
                rect.y_range(),
            )
        };
        painter.rect_filled(part, 0.0, fill);
    }
}

/// Отметка шкалы словами: «0», «−12», «+6».
pub fn mark_text(db: f32) -> String {
    if db > 0.0 {
        format!("+{db}")
    } else if db < 0.0 {
        format!("−{}", -db)
    } else {
        "0".into()
    }
}

/// Стерео-индикатор: два столбика рядом (`vertical`) или друг под другом, с рисками 0, −12 и
/// −24 дБ поперёк.
pub fn draw(painter: &Painter, rect: Rect, channels: [Channel; 2], vertical: bool) {
    let gap = 1.0;
    let (first, second) = if vertical {
        let half = (rect.width() - gap) / 2.0;
        (
            Rect::from_min_size(rect.min, egui::vec2(half, rect.height())),
            Rect::from_min_max(pos2(rect.right() - half, rect.top()), rect.max),
        )
    } else {
        let half = (rect.height() - gap) / 2.0;
        (
            Rect::from_min_size(rect.min, egui::vec2(rect.width(), half)),
            Rect::from_min_max(pos2(rect.left(), rect.bottom() - half), rect.max),
        )
    };
    bar(painter, first, channels[0].level_db, vertical);
    bar(painter, second, channels[1].level_db, vertical);
    for mark in [0.0, -12.0, -24.0] {
        let at = share(mark);
        let stroke = Stroke::new(1.0, theme::panel_edge());
        if vertical {
            painter.hline(rect.x_range(), rect.bottom() - at * rect.height(), stroke);
        } else {
            painter.vline(rect.left() + at * rect.width(), rect.y_range(), stroke);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peaks_are_written_for_people() {
        assert_eq!(peak_text(0.0), "−∞");
        assert_eq!(peak_text(1.0), "0,0");
        assert_eq!(peak_text(0.9995), "0,0", "не «−0,0»");
        assert_eq!(peak_text(0.5), "−6,0");
        assert_eq!(peak_text(10f32.powf(0.4 / 20.0)), "+0,4");
        assert_eq!(peak_text(10f32.powf(-23.04 / 20.0)), "−23,0");
    }

    #[test]
    fn marks_the_scale_and_the_red_peak_number() {
        assert_eq!(mark_text(6.0), "+6");
        assert_eq!(mark_text(0.0), "0");
        assert_eq!(mark_text(-12.0), "−12");
        assert_eq!(share(FLOOR_DB - 10.0), 0.0);
        assert_eq!(share(TOP_DB + 10.0), 1.0);
        assert!((share(0.0) - 60.0 / 66.0).abs() < 1e-6);
        let quiet = Channel {
            level_db: -6.0,
            peak: 0.5,
        };
        let loud = Channel {
            level_db: 0.0,
            peak: 1.0,
        };
        assert_eq!(peak_color(&[quiet, quiet]), theme::text_dim());
        assert_eq!(
            peak_color(&[quiet, loud]),
            theme::error(),
            "перегруз в одном канале: цифра красная"
        );
        assert_eq!(peak_color(&[loud, quiet]), theme::error());
    }

    #[test]
    fn a_channel_jumps_up_falls_slowly_and_keeps_its_peak() {
        let mut channel = Channel::default();
        channel.raise(0.5);
        assert!((channel.level_db + 6.02).abs() < 0.01, "{channel:?}");
        assert!(!channel.clipped());
        // полсекунды: столбик опустился на 12 дБ, цифра пика та же
        channel.fall(0.5);
        assert!((channel.level_db + 18.02).abs() < 0.01, "{channel:?}");
        assert_eq!(channel.peak, 0.5);
        // тише пришло — столбик не прыгает вниз; громче — сразу вверх
        channel.raise(0.01);
        assert!((channel.level_db + 18.02).abs() < 0.01);
        channel.raise(1.0);
        assert_eq!(channel.level_db, 0.0);
        assert!(channel.clipped());
        // ниже шкалы столбик пропадает совсем, а цифра пика остаётся до сброса
        channel.fall(10.0);
        assert_eq!(channel.level_db, f32::NEG_INFINITY);
        assert_eq!(channel.peak, 1.0);
        // тишина столбик не поднимает
        channel.raise(0.0);
        assert_eq!(channel.level_db, f32::NEG_INFINITY);
    }
}
