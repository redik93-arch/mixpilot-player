//! Задержка дорожки: на сколько весь её звук раньше или позже, чем она стоит на ленте. В панели
//! дорожки её показывают часы под красной кнопкой, щелчок по ним открывает окошко с числом. То же
//! число стоит в столбике микшера.

use crate::editor::Editor;
use crate::theme;
use crate::timeline::{parse_db, Room};
use egui::{
    vec2, Align2, Button, DragValue, FontId, Id, Key, Label, Popup, PopupCloseBehavior, Rect, Response,
    RichText, Role, Sense, SetOpenCommand, Ui, WidgetInfo,
};
use mixpilot_editor_core::{Action, Project, Time, Track, TrackId, TRACK_DELAY_MAX};
use mixpilot_ui::icons::{self, Icon};

/// Место, на котором часы берёт указатель: в узкой полоске с номером дорожки.
const CLOCK: egui::Vec2 = vec2(20.0, 18.0);
/// Где в ней стоят часы: на сколько их середина ниже верха.
const CLOCK_DOWN: f32 = 76.0;
/// Поле числа в окошке часов и ширина самого окошка.
const FIELD: egui::Vec2 = vec2(96.0, 26.0);
const WIDTH: f32 = 290.0;

const HINT: &str =
    "Задержка дорожки: минус — её звук раньше, плюс — позже. Потяните в сторону или щёлкните, \
                    чтобы ввести число; двойной щелчок — без задержки";

/// Число со знаком, не точнее `decimals` знаков после запятой и без лишних нулей.
fn number(ms: f64, decimals: usize) -> String {
    let mut text = format!("{:.decimals$}", ms.abs());
    if decimals > 0 {
        text.truncate(text.trim_end_matches('0').trim_end_matches('.').len());
    }
    let sign = match ms {
        _ if text == "0" => "",
        ms if ms < 0.0 => "−",
        _ => "+",
    };
    format!("{sign}{text}").replace('.', ",")
}

/// Задержка для показа: «−42,05 мс», «0 мс». Сотые миллисекунды — это меньше одного сэмпла, а у
/// больших чисел и они ни к чему.
pub(crate) fn delay_text(ms: f64) -> String {
    format!("{} мс", number(ms, if ms.abs() < 99.95 { 2 } else { 1 }))
}

/// То же в тесноте под часами: «−42», «2,5».
fn short_text(ms: f64) -> String {
    let text = match ms.abs() {
        far if far >= 999.5 => (if ms < 0.0 { "−1 с" } else { "1 с" }).into(),
        far if far >= 9.95 => number(ms, 0),
        far if far >= 0.1 => number(ms, 1),
        _ => number(ms, 2),
    };
    text.trim_start_matches('+').into()
}

/// Задержка, которую даёт число в поле: до сотой миллисекунды, как оно и показано.
fn delay_of(ms: f64) -> Time {
    Time::from_millis_f64((ms * 100.0).round() / 100.0)
}

/// Записать задержку в проект, если она не та, что уже записана; иначе на экране и в звуке снова
/// записанная.
fn write(editor: &mut Editor, track: TrackId, ms: f64) {
    let delay = delay_of(ms);
    let recorded = editor.project().track(track).map(|track| track.delay);
    if recorded.is_some_and(|recorded| recorded != delay) {
        editor.apply(Action::SetTrackDelay { track, delay });
    } else {
        editor.end_preview();
    }
}

/// Число задержки, которое сейчас тянут или набирают: у ленты и у микшера своё. Звук уже идёт с
/// ним, а в проект оно записывается, когда поле отпустили.
#[derive(Default)]
pub(crate) struct DelayField {
    held: Option<(TrackId, f64)>,
}

impl DelayField {
    /// Бросить число, которое меняют. Возвращает, меняли ли его: тогда звук ещё идёт с ним.
    pub(crate) fn abandon(&mut self) -> bool {
        self.held.take().is_some()
    }

    /// То же, если дорожки, чьё число меняют, больше нет.
    pub(crate) fn abandon_lost(&mut self, project: &Project) -> bool {
        self.held.is_some_and(|(track, _)| project.track(track).is_none()) && self.abandon()
    }

    /// Записать число, которое меняют.
    pub(crate) fn commit(&mut self, editor: &mut Editor) {
        if let Some((track, ms)) = self.held.take() {
            write(editor, track, ms);
        }
    }

    /// Поле задержки дорожки на месте `rect`. Escape возвращает прежнее число, двойной щелчок
    /// убирает задержку.
    pub(crate) fn show(&mut self, ui: &mut Ui, editor: &mut Editor, track: &Track, rect: Rect, name: String) {
        let mut ms = match self.held {
            Some((held, ms)) if held == track.id => ms,
            _ => track.delay.as_millis_f64(),
        };
        let most = TRACK_DELAY_MAX.as_millis_f64();
        let field = DragValue::new(&mut ms)
            .range(-most..=most)
            .speed(0.2)
            .custom_formatter(|ms, _| delay_text(ms))
            .custom_parser(parse_db);
        // пока задержки нет, число не выделяется, а потом горит тем же цветом, что и часы
        let color = if track.delay.is_zero() {
            theme::text_faint()
        } else {
            theme::accent()
        };
        let response = ui
            .scope(|ui| {
                ui.visuals_mut().override_text_color = Some(color);
                // в столбике микшера с обычными полями «−42,05 мс» не помещается
                ui.spacing_mut().button_padding.x = 4.0;
                ui.put(rect, field)
            })
            .inner
            .on_hover_text(HINT);
        response.widget_info(|| {
            let mut info = WidgetInfo::drag_value(true, ms);
            info.label = Some(name.clone());
            info
        });
        if response.double_clicked() {
            self.held = None;
            response.surrender_focus();
            write(editor, track.id, 0.0);
            return;
        }
        if response.changed() {
            self.held = Some((track.id, ms));
            editor.preview(&Action::SetTrackDelay {
                track: track.id,
                delay: delay_of(ms),
            });
        }
        if self.held.is_none_or(|(held, _)| held != track.id) {
            return;
        }
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            self.held = None;
            editor.end_preview();
        } else if !(response.dragged() || response.has_focus()) {
            self.commit(editor);
        }
    }

    /// Часы в полоске с номером дорожки `strip`: они горят, когда у дорожки есть задержка, и под
    /// ними стоит её число. Щелчок открывает под панелью дорожки окошко, где её ставят; `asked` —
    /// его просят открыть из меню. На низкой дорожке часам места нет, и остаётся только меню.
    /// `number` — номер дорожки, а с ним выбрана ли она: её полоска цвета выбора. Возвращает,
    /// открыто ли окошко.
    pub(crate) fn clock(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        track: &Track,
        (number, selected): (usize, bool),
        strip: Rect,
        asked: bool,
    ) -> bool {
        let ms = track.delay.as_millis_f64();
        let set = !track.delay.is_zero();
        let id = ui.scope_id().with(("track-delay", track.id.0));
        let response = if Room::of(strip.height()) == Room::Full {
            clock_face(ui, id, ms, (number, selected), strip)
        } else {
            ui.interact(strip, id, Sense::hover())
        };
        let command = match asked {
            true => Some(SetOpenCommand::Bool(true)),
            false => response.clicked().then_some(SetOpenCommand::Toggle),
        };
        Popup::from_response(&response)
            .anchor(strip)
            .open_memory(command)
            // число тянут и набирают: окошко при этом остаётся открытым
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .width(WIDTH)
            .show(|ui| {
                ui.set_width(WIDTH);
                let title = format!("Задержка дорожки «{}»", track.name);
                ui.add(Label::new(RichText::new(title).font(theme::strong(13.0))).truncate());
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    let (_, place) = ui.allocate_space(FIELD);
                    self.show(
                        ui,
                        editor,
                        track,
                        place,
                        format!("Поле задержки дорожки {number}"),
                    );
                    let clear = Button::new("Убрать").min_size(vec2(0.0, FIELD.y));
                    if ui.add_enabled(set, clear).clicked() {
                        self.held = None;
                        write(editor, track.id, 0.0);
                    }
                });
                ui.add_space(2.0);
                let about = "Минус — звук дорожки раньше, плюс — позже. Элементы на ленте стоят, где \
                             стояли: сдвигается только звук.";
                ui.add(Label::new(RichText::new(about).color(theme::text_dim())).wrap());
            })
            .is_some()
    }
}

/// Сами часы и число под ними.
fn clock_face(ui: &Ui, id: Id, ms: f64, (number, selected): (usize, bool), strip: Rect) -> Response {
    let set = ms != 0.0;
    let center = strip.center_top() + vec2(0.0, CLOCK_DOWN);
    let response = ui
        .interact(Rect::from_center_size(center, CLOCK), id, Sense::click())
        .on_hover_text(if set {
            format!("Задержка дорожки: {}. Щёлкните, чтобы изменить", delay_text(ms))
        } else {
            "Задержка дорожки: сдвинуть весь её звук раньше или позже".into()
        });
    response.widget_info(|| {
        let mut info = WidgetInfo::selected(Role::Button, true, set, format!("Задержка дорожки {number}"));
        info.current_text_value = Some(delay_text(ms));
        info
    });
    let ink = match (response.hovered(), set, selected) {
        (true, _, false) => theme::text(),
        (true, _, true) | (_, true, true) => theme::on_accent(),
        (false, true, false) => theme::accent(),
        (false, false, false) => theme::text_faint(),
        (false, false, true) => theme::on_accent().gamma_multiply(0.55),
    };
    let painter = ui.painter();
    icons::paint(
        painter,
        Rect::from_center_size(center, vec2(16.0, 16.0)),
        Icon::Delay,
        ink,
    );
    if set {
        let color = if selected {
            theme::on_accent()
        } else {
            theme::text()
        };
        let text = short_text(ms);
        let size = if text.chars().count() > 3 { 9.0 } else { 10.0 };
        painter.text(
            center + vec2(0.0, 15.0),
            Align2::CENTER_CENTER,
            text,
            FontId::proportional(size),
            color,
        );
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_delay_is_written_with_its_sign_and_without_spare_zeros() {
        for (ms, long, short) in [
            (0.0, "0 мс", "0"),
            (-0.001, "0 мс", "0"),
            (0.03, "+0,03 мс", "0,03"),
            (-0.3, "−0,3 мс", "−0,3"),
            (12.5, "+12,5 мс", "12"),
            (-42.05, "−42,05 мс", "−42"),
            (-9.96, "−9,96 мс", "−10"),
            (-9.9, "−9,9 мс", "−9,9"),
            (100.0, "+100 мс", "100"),
            (-250.25, "−250,2 мс", "−250"),
            (999.96, "+1000 мс", "1 с"),
            (-1000.0, "−1000 мс", "−1 с"),
        ] {
            assert_eq!(delay_text(ms), long, "{ms}");
            assert_eq!(short_text(ms), short, "{ms}");
        }
    }

    #[test]
    fn the_number_on_the_screen_is_the_number_in_the_project() {
        for ms in [-42.05, 0.01, 12.5, 999.99, -1000.0] {
            let delay = delay_of(ms);
            assert!((delay.as_millis_f64() - ms).abs() < 1e-5, "{ms}: {delay:?}");
            assert_eq!(delay_of(delay.as_millis_f64()), delay);
        }
    }
}
