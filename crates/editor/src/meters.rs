//! Индикаторы уровня: что звучит сейчас на каждой дорожке и на мастере, и самый громкий пик с
//! момента сброса.
//!
//! Пики приходят от плеера по мере того, как звук уходит в звуковую карту
//! (`Player::take_levels`). Столбик поднимается до пика сразу, а опускается плавно, как у
//! стрелки: так короткий удар успевают увидеть. Цифра над столбиком — самый громкий пик с
//! момента сброса; дошло до 0 дБFS — цифра красная и держится красной, пока её не сбросят.

use crate::editor::Editor;
use crate::theme;
use egui::{pos2, Align2, Color32, FontId, Painter, Rect, Role, Sense, Stroke, Ui, WidgetInfo};
use mixpilot_editor_audio::Levels;
use mixpilot_editor_core::TrackId;
use std::collections::HashMap;
use std::time::Instant;

/// Низ шкалы индикатора, дБ: тише — пусто.
pub const FLOOR_DB: f32 = -60.0;
/// Верх шкалы, дБ: перегруз видно и выше нуля.
pub const TOP_DB: f32 = 6.0;
/// Как быстро столбик опускается, дБ в секунду.
const FALL_DB_PER_SEC: f32 = 24.0;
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
    fn raise(&mut self, peak: f32) {
        self.level_db = self.level_db.max(db(peak));
        self.peak = self.peak.max(peak);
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

/// Индикаторы всех дорожек и мастера.
#[derive(Default)]
pub struct Meters {
    tracks: HashMap<TrackId, [Channel; 2]>,
    master: [Channel; 2],
    last: Option<Instant>,
}

impl Meters {
    /// Прошло время до `now`, и пришли пики того, что прозвучало (или не пришли, если звук не
    /// шёл): столбики опускаются, потом поднимаются до новых пиков.
    pub fn feed(&mut self, levels: Option<&Levels>, now: Instant) {
        let passed = self
            .last
            .map_or(0.0, |last| now.saturating_duration_since(last).as_secs_f32());
        self.last = Some(now);
        let fall = FALL_DB_PER_SEC * passed;
        for channel in self.tracks.values_mut().flatten().chain(&mut self.master) {
            channel.level_db -= fall;
            if channel.level_db < FLOOR_DB - 1.0 {
                channel.level_db = f32::NEG_INFINITY;
            }
        }
        let Some(levels) = levels else {
            return;
        };
        for (id, peak) in levels.tracks() {
            let channels = self.tracks.entry(*id).or_default();
            channels[0].raise(peak[0]);
            channels[1].raise(peak[1]);
        }
        self.master[0].raise(levels.master[0]);
        self.master[1].raise(levels.master[1]);
    }

    /// Индикатор дорожки: левый и правый канал после её громкости и панорамы.
    pub fn track(&self, id: TrackId) -> [Channel; 2] {
        self.tracks.get(&id).copied().unwrap_or_default()
    }

    /// Индикатор мастера: то, что ушло в звуковую карту.
    pub fn master(&self) -> [Channel; 2] {
        self.master
    }

    /// Сбросить цифру пика дорожки.
    pub fn reset_track(&mut self, id: TrackId) {
        if let Some(channels) = self.tracks.get_mut(&id) {
            for channel in channels {
                channel.peak = 0.0;
            }
        }
    }

    /// Сбросить цифры пиков мастера.
    pub fn reset_master(&mut self) {
        for channel in &mut self.master {
            channel.peak = 0.0;
        }
    }

    /// Забыть индикаторы дорожек, которых больше нет.
    pub fn retain(&mut self, alive: impl Fn(TrackId) -> bool) {
        self.tracks.retain(|id, _| alive(*id));
    }

    /// Забыть всё: открыт другой проект.
    pub fn clear(&mut self) {
        *self = Meters::default();
    }

    /// Какой-то столбик ещё не опустился до конца: окну нужно рисовать дальше.
    pub fn moving(&self) -> bool {
        self.tracks
            .values()
            .flatten()
            .chain(&self.master)
            .any(|c| c.level_db > f32::NEG_INFINITY)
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
        theme::ERROR
    } else {
        theme::TEXT_DIM
    }
}

/// Чей пик показывает цифра: щелчок по ней сбрасывает его.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeakOf {
    Track(TrackId),
    Master,
}

/// Цифра пика над индикатором: самый громкий пик с момента сброса, красная, если был перегруз.
/// Щелчок по ней сбрасывает пик. `name` — имя для экранного диктора и тестов (у каждой цифры
/// своё), `align` — к какому краю `rect` прижата цифра.
pub fn peak_number(
    ui: &mut Ui,
    editor: &mut Editor,
    rect: Rect,
    channels: &[Channel],
    of: PeakOf,
    name: String,
    align: Align2,
) {
    let peak = channels.iter().fold(0.0f32, |m, c| m.max(c.peak));
    let text = peak_text(peak);
    let response = ui
        .interact(rect, ui.scope_id().with(("peak", name.as_str())), Sense::click())
        .on_hover_text(
            "Самый громкий пик с момента сброса, дБFS. Красный — звук доходил до 0 дБFS: это перегруз, \
             звук искажён. Щёлкните, чтобы сбросить",
        );
    response.widget_info(|| {
        let mut info = WidgetInfo::labeled(Role::Button, true, name.clone());
        info.current_text_value = Some(text.clone());
        info
    });
    ui.painter_at(rect).text(
        align.pos_in_rect(&rect),
        align,
        &text,
        FontId::proportional(10.5),
        peak_color(channels),
    );
    if response.clicked() {
        match of {
            PeakOf::Track(track) => editor.reset_track_peak(track),
            PeakOf::Master => editor.reset_master_peak(),
        }
    }
}

/// Доля шкалы, на которой стоит уровень `db`: 0 — низ, 1 — верх.
pub fn share(db: f32) -> f32 {
    ((db - FLOOR_DB) / (TOP_DB - FLOOR_DB)).clamp(0.0, 1.0)
}

/// Столбик одного канала: снизу вверх (`vertical`) или слева направо. Цвет меняется по высоте:
/// так видно, в какой зоне уровень, даже не глядя на шкалу.
fn bar(painter: &Painter, rect: Rect, level_db: f32, vertical: bool) {
    painter.rect_filled(rect, 0.0, theme::WINDOW);
    let top = share(level_db);
    if top <= 0.0 {
        return;
    }
    // зоны по цвету: до −12 зелёная, до нуля жёлтая, у самого нуля и выше красная
    let zones = [
        (FLOOR_DB, -12.0, theme::OK),
        (-12.0, -0.5, theme::WARNING),
        (-0.5, TOP_DB, theme::ERROR),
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
        let stroke = Stroke::new(1.0, theme::PANEL_EDGE);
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
    use std::time::Duration;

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
        assert_eq!(peak_color(&[quiet, quiet]), theme::TEXT_DIM);
        assert_eq!(
            peak_color(&[quiet, loud]),
            theme::ERROR,
            "перегруз в одном канале: цифра красная"
        );
        assert_eq!(peak_color(&[loud, quiet]), theme::ERROR);
    }

    #[test]
    fn a_bar_jumps_up_falls_slowly_and_the_peak_stays_until_reset() {
        let mut meters = Meters::default();
        let start = Instant::now();
        let mut levels = Levels::default();
        levels.add_track(TrackId(7), [0.5, 0.25]);
        levels.master = [1.0, 0.5];
        meters.feed(Some(&levels), start);
        let track = meters.track(TrackId(7));
        assert!((track[0].level_db + 6.02).abs() < 0.01 && (track[1].level_db + 12.04).abs() < 0.01);
        assert!(meters.master()[0].clipped() && !meters.master()[1].clipped());
        // полсекунды без звука: столбик опустился на 12 дБ, цифра пика та же
        meters.feed(None, start + Duration::from_millis(500));
        let track = meters.track(TrackId(7));
        assert!((track[0].level_db + 18.02).abs() < 0.01, "{track:?}");
        assert_eq!(track[0].peak, 0.5);
        // тише пришло — столбик не прыгает вниз
        let mut soft = Levels::default();
        soft.add_track(TrackId(7), [0.01, 0.01]);
        meters.feed(Some(&soft), start + Duration::from_millis(500));
        assert!((meters.track(TrackId(7))[0].level_db + 18.02).abs() < 0.01);
        // за три секунды опускается до конца шкалы и пропадает
        meters.feed(None, start + Duration::from_secs(4));
        assert!(!meters.moving());
        assert_eq!(meters.track(TrackId(7))[0].peak, 0.5);
        meters.reset_track(TrackId(7));
        meters.reset_master();
        assert_eq!(meters.track(TrackId(7))[0].peak, 0.0);
        assert!(!meters.master()[0].clipped());
        // дорожки, которой не стало, нет и в индикаторах
        meters.retain(|_| false);
        assert_eq!(meters.track(TrackId(7)), [Channel::default(); 2]);
    }
}
