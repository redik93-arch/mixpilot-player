//! Индикаторы уровня в редакторе: что звучит сейчас на каждой дорожке и на мастере, и самый
//! громкий пик с момента сброса.
//!
//! Пики приходят от плеера по мере того, как звук уходит в звуковую карту
//! (`Player::take_levels`). Шкала, столбики и цифры пиков общие с окном ученика: они живут в
//! `mixpilot_ui::meters` и видны здесь под прежними именами.

pub use mixpilot_ui::meters::*;

use crate::editor::Editor;
use egui::{Align2, FontId, Rect, Role, Sense, Ui, WidgetInfo};
use mixpilot_editor_audio::Levels;
use mixpilot_editor_core::TrackId;
use std::collections::HashMap;
use std::time::Instant;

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
        for channel in self.tracks.values_mut().flatten().chain(&mut self.master) {
            channel.fall(passed);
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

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
