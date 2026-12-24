//! Индикаторы уровня в редакторе: что звучит сейчас на каждой дорожке и на мастере, и самый
//! громкий пик с момента сброса.
//!
//! Пики приходят от плеера по мере того, как звук уходит в звуковую карту
//! (`Player::take_levels`). Шкала, столбики и цифры пиков общие с окном ученика: они живут в
//! `mixpilot_ui::meters` и видны здесь под прежними именами.
//!
//! Тем же путём приходят показания эффектов дорожек: уровень, по которому работает гейт,
//! компрессор, де-эссер или лимитер, и на сколько он сейчас убавляет звук. Их рисует окно
//! эффектов.

pub use mixpilot_ui::meters::*;

use crate::editor::Editor;
use egui::{Align2, FontId, Rect, Role, Sense, Ui, WidgetInfo};
use mixpilot_editor_audio::{FxMeter, Levels, METER_SILENT_DB};
use mixpilot_editor_core::{EffectId, TrackId};
use std::collections::HashMap;
use std::time::Instant;

/// Как быстро отпускает показанное ослабление эффекта, дБ в секунду: вверх оно прыгает сразу,
/// вниз идёт плавно, чтобы короткое сжатие успели увидеть.
pub const FX_RELEASE_DB_PER_SEC: f32 = 30.0;
/// Уровень эффекта ниже этого с экрана ушёл: показания забываются.
const FX_GONE_DB: f32 = -120.0;
/// Сколько секунд показания последнего сыгранного отрезка считаются показаниями «сейчас»: звук
/// приходит отрезками, и между ними проходит несколько кадров.
pub const FX_FRESH_SEC: f32 = 0.15;

/// Показания одного эффекта: удержанные (вверх сразу, вниз плавно) и последнего отрезка как есть.
#[derive(Clone, Copy, Debug, Default)]
struct FxShown {
    held: FxMeter,
    now: FxMeter,
    /// Сколько секунд назад пришёл последний отрезок.
    age: f32,
}

/// Индикаторы всех дорожек и мастера.
#[derive(Default)]
pub struct Meters {
    tracks: HashMap<TrackId, [Channel; 2]>,
    master: [Channel; 2],
    /// Показания эффектов, через которые недавно шёл звук.
    effects: HashMap<EffectId, FxShown>,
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
        for shown in self.effects.values_mut() {
            let held = &mut shown.held;
            held.level_db = (held.level_db - FALL_DB_PER_SEC * passed).max(METER_SILENT_DB);
            held.reduction_db = (held.reduction_db - FX_RELEASE_DB_PER_SEC * passed).max(0.0);
            shown.age += passed;
        }
        self.effects
            .retain(|_, shown| shown.held.level_db > FX_GONE_DB || shown.held.reduction_db > 0.0);
        let Some(levels) = levels else {
            return;
        };
        for (id, peak) in levels.tracks() {
            let channels = self.tracks.entry(*id).or_default();
            channels[0].raise(peak[0]);
            channels[1].raise(peak[1]);
        }
        for (id, meter) in levels.effects() {
            let shown = self.effects.entry(*id).or_default();
            shown.held.merge(meter);
            shown.now = *meter;
            shown.age = 0.0;
        }
        self.master[0].raise(levels.master[0]);
        self.master[1].raise(levels.master[1]);
    }

    /// Показания эффекта для глаза: уровень, по которому он работает, и на сколько он убавляет
    /// звук. Вверх они прыгают сразу, вниз идут плавно, как столбик индикатора. `None` — звук
    /// через него не идёт (или давно не шёл).
    pub fn effect(&self, id: EffectId) -> Option<FxMeter> {
        self.effects.get(&id).map(|shown| shown.held)
    }

    /// Показания эффекта за последний сыгранный отрезок, как есть, без плавного отпускания: для
    /// гейта, который открывается и закрывается сразу. `None` — звук через эффект сейчас не идёт.
    pub fn effect_now(&self, id: EffectId) -> Option<FxMeter> {
        self.effects
            .get(&id)
            .filter(|shown| shown.age <= FX_FRESH_SEC)
            .map(|shown| shown.now)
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
        !self.effects.is_empty()
            || self
                .tracks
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
    /// Вход, с которого пишется эта дорожка.
    Input(TrackId),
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
            PeakOf::Input(track) => editor.reset_input_peak(track),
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

    #[test]
    fn an_effect_meter_jumps_up_and_lets_go_slowly() {
        let mut meters = Meters::default();
        let start = Instant::now();
        assert_eq!(meters.effect(EffectId(3)), None);
        let mut levels = Levels::default();
        levels.add_effect(
            EffectId(3),
            FxMeter {
                level_db: -12.0,
                reduction_db: 9.0,
            },
        );
        meters.feed(Some(&levels), start);
        let shown = meters.effect(EffectId(3)).unwrap();
        assert_eq!((shown.level_db, shown.reduction_db), (-12.0, 9.0));
        assert_eq!(meters.effect_now(EffectId(3)), Some(shown));
        assert!(meters.moving());
        // звук стал тише: показания не прыгают вниз, а отпускают
        let mut soft = Levels::default();
        soft.add_effect(
            EffectId(3),
            FxMeter {
                level_db: -40.0,
                reduction_db: 0.0,
            },
        );
        meters.feed(Some(&soft), start + Duration::from_millis(100));
        let shown = meters.effect(EffectId(3)).unwrap();
        assert!((shown.level_db + 14.4).abs() < 0.01, "{shown:?}");
        assert!((shown.reduction_db - 6.0).abs() < 0.01, "{shown:?}");
        // а показания «сейчас» — как есть: гейт закрылся или открылся в этот же миг
        let now = meters.effect_now(EffectId(3)).unwrap();
        assert_eq!((now.level_db, now.reduction_db), (-40.0, 0.0));
        // громче и сильнее — сразу
        meters.feed(Some(&levels), start + Duration::from_millis(120));
        assert_eq!(meters.effect(EffectId(3)).unwrap().reduction_db, 9.0);
        // между отрезками звука проходит несколько кадров: «сейчас» держится на последнем отрезке
        meters.feed(None, start + Duration::from_millis(220));
        assert_eq!(meters.effect_now(EffectId(3)).unwrap().reduction_db, 9.0);
        // звук кончился: «сейчас» показаний нет, сжатие отпускает за треть секунды, уровень уходит
        // со шкалы, и показаний нет совсем
        meters.feed(None, start + Duration::from_millis(520));
        assert_eq!(meters.effect_now(EffectId(3)), None);
        let shown = meters.effect(EffectId(3)).unwrap();
        assert_eq!(shown.reduction_db, 0.0);
        assert!((shown.level_db + 21.6).abs() < 0.01, "{shown:?}");
        meters.feed(None, start + Duration::from_secs(6));
        assert_eq!(meters.effect(EffectId(3)), None);
        assert!(!meters.moving());
        // другой проект — показаний нет
        meters.feed(Some(&levels), start + Duration::from_secs(7));
        meters.clear();
        assert_eq!(meters.effect(EffectId(3)), None);
    }
}
