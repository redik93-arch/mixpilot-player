//! Ручка-крутилка, как на цифровом пульте: кольцо вокруг ручки показывает положение, сверху —
//! что это за ручка, снизу — значение в единицах.
//!
//! Ручку тянут вверх или вправо, чтобы прибавить, и вниз или влево, чтобы убавить; с Shift она
//! идёт впятеро медленнее. Двойной щелчок ставит её в исходное положение, колесо мыши двигает по
//! шагу. Сама ручка положения не хранит: окно даёт ей положение и получает новое ([`Turn`]).

use crate::theme;
use egui::{
    pos2, vec2, Align2, Color32, CursorIcon, Event, FontId, Id, MouseWheelSource, MouseWheelUnit, Pos2, Rect,
    Response, Sense, Shape, Stroke, Ui, Vec2, WidgetInfo,
};
use std::f32::consts::PI;

/// Сколько точек надо протянуть мышью, чтобы ручка прошла весь ход.
pub const TRAVEL: f32 = 160.0;
/// С Shift ручка идёт во столько раз медленнее.
pub const FINE: f32 = 0.2;
/// Один щелчок колеса мыши — такая доля хода.
pub const WHEEL_STEP: f64 = 0.01;
/// Высота подписи над ручкой и значения под ней.
const CAPTION: f32 = 16.0;
const VALUE: f32 = 17.0;
/// Кольцо идёт на три четверти круга, разрыв — внизу. Углы — по часовой стрелке от «трёх часов».
const START: f32 = 0.75 * PI;
const SWEEP: f32 = 1.5 * PI;

/// Высота места под ручку диаметром `diameter` с подписью и значением.
pub fn height(diameter: f32) -> f32 {
    CAPTION + diameter + VALUE
}

/// Высота места под ручку без строки значения ([`Knob::bare`]): подпись и сама ручка.
pub fn bare_height(diameter: f32) -> f32 {
    CAPTION + diameter + 2.0
}

/// На сколько ниже верха своего места стоит центр ручки диаметром `diameter`. По этой линии
/// рядом с ручками встают кнопки.
pub fn center(diameter: f32) -> f32 {
    CAPTION + diameter / 2.0
}

/// Где на месте `rect` пишется подпись над ручкой и где значение под ней (центры строк): так же
/// подписывается и то, что стоит в ряду с ручками.
pub fn caption_at(rect: Rect) -> Pos2 {
    pos2(rect.center().x, rect.top() + 6.0)
}

pub fn value_at(rect: Rect) -> Pos2 {
    pos2(rect.center().x, rect.bottom() - 7.0)
}

/// Шрифт подписи над ручкой и значения под ней.
pub fn caption_font() -> FontId {
    FontId::proportional(11.5)
}

pub fn value_font() -> FontId {
    theme::strong(12.5)
}

/// Что сделали с ручкой.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Turn {
    /// Новое положение, в пределах хода ручки.
    pub value: f64,
    /// Жест кончился: ручку отпустили, поставили двойным щелчком или подвинули колесом. Пока её
    /// тянут — `false`.
    pub last: bool,
}

/// Ручка: что на ней написано и как она выглядит. Рисует её [`Knob::show`].
pub struct Knob<'a> {
    id: Id,
    label: &'a str,
    caption: &'a str,
    text: &'a str,
    value: f64,
    range: [f64; 2],
    reset: Option<f64>,
    origin: Option<f64>,
    color: Color32,
    enabled: bool,
    diameter: f32,
    width: f32,
    wheel: bool,
    hint: &'a str,
    bare: bool,
}

impl<'a> Knob<'a> {
    /// Ручка в положении `value`. `id` — её имя в окне (у каждой своё), `label` — как её зовёт
    /// экранный диктор: «Компрессор: порог».
    pub fn new(id: Id, label: &'a str, value: f64) -> Knob<'a> {
        Knob {
            id,
            label,
            caption: "",
            text: "",
            value,
            range: [0.0, 1.0],
            reset: None,
            origin: None,
            color: theme::accent(),
            enabled: true,
            diameter: 36.0,
            width: 60.0,
            wheel: false,
            hint: "",
            bare: false,
        }
    }

    /// Подпись над ручкой.
    pub fn caption(mut self, caption: &'a str) -> Self {
        self.caption = caption;
        self
    }

    /// Значение под ручкой, уже в единицах: «120 Гц».
    pub fn text(mut self, text: &'a str) -> Self {
        self.text = text;
        self
    }

    /// Ход ручки: от и до.
    pub fn range(mut self, range: [f64; 2]) -> Self {
        if range[0] < range[1] {
            self.range = range;
        }
        self
    }

    /// Положение, в которое ручку ставит двойной щелчок.
    pub fn reset(mut self, reset: Option<f64>) -> Self {
        self.reset = reset;
        self
    }

    /// Кольцо растёт не от начала хода, а от этого положения в обе стороны: усиление полосы
    /// эквалайзера (от нуля), панорама (от центра).
    pub fn origin(mut self, origin: f64) -> Self {
        self.origin = Some(origin);
        self
    }

    /// Цвет кольца.
    pub fn color(mut self, color: Color32) -> Self {
        self.color = color;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Диаметр ручки вместе с кольцом и ширина места под неё (подпись и значение — по этой ширине).
    pub fn size(mut self, diameter: f32, width: f32) -> Self {
        self.diameter = diameter;
        self.width = width.max(diameter);
        self
    }

    /// Ручку двигает и колесо мыши. Включать там, где под указателем нечего прокручивать.
    pub fn wheel(mut self, wheel: bool) -> Self {
        self.wheel = wheel;
        self
    }

    /// Подсказка под указателем.
    pub fn hint(mut self, hint: &'a str) -> Self {
        self.hint = hint;
        self
    }

    /// Без строки значения под ручкой: значение показывает то, что окно ставит под ней само
    /// (например, поле, в котором число можно набрать). Место ручки ниже на эту строку
    /// ([`bare_height`]).
    pub fn bare(mut self) -> Self {
        self.bare = true;
        self
    }

    /// Нарисовать ручку и сказать, что с ней сделали.
    pub fn show(self, ui: &mut Ui) -> (Response, Option<Turn>) {
        let [min, max] = self.range;
        let span = max - min;
        let tall = if self.bare {
            bare_height(self.diameter)
        } else {
            height(self.diameter)
        };
        let (rect, _) = ui.allocate_exact_size(vec2(self.width, tall), Sense::hover());
        let sense = if self.enabled {
            Sense::click_and_drag()
        } else {
            Sense::hover()
        };
        let response = ui.interact(rect, self.id, sense);
        let mut value = self.value.clamp(min, max);
        let mut turn = None;
        let grip_id = self.id.with("grip");
        if self.enabled {
            if response.drag_started() {
                // то, что мышь прошла до того, как окно поняло, что это протяжка, тоже в счёт
                let start = response.total_drag_delta().unwrap_or_default() - response.drag_delta();
                ui.data_mut(|d| d.insert_temp(grip_id, (value, start.x - start.y)));
            }
            let grip = ui.data(|d| d.get_temp::<(f64, f32)>(grip_id));
            if let (true, Some(reset)) = (response.double_clicked(), self.reset) {
                value = reset.clamp(min, max);
                turn = Some(Turn { value, last: true });
            } else if let (true, Some((from, mut travel))) =
                (response.dragged() || response.drag_stopped(), grip)
            {
                let delta = response.drag_delta();
                let slow = if ui.input(|i| i.modifiers.shift) {
                    FINE
                } else {
                    1.0
                };
                travel += (delta.x - delta.y) * slow;
                let moved = (from + f64::from(travel / TRAVEL) * span).clamp(min, max);
                let last = response.drag_stopped();
                if last {
                    ui.data_mut(|d| d.remove::<(f64, f32)>(grip_id));
                } else {
                    ui.data_mut(|d| d.insert_temp(grip_id, (from, travel)));
                }
                if last || moved != value {
                    turn = Some(Turn { value: moved, last });
                }
                value = moved;
            } else if self.wheel && response.hovered() {
                let steps = f64::from(wheel_steps(ui).y);
                if steps != 0.0 {
                    value = (value + steps * WHEEL_STEP * span).clamp(min, max);
                    turn = Some(Turn { value, last: true });
                }
            }
        }
        let (label, text, enabled) = (self.label.to_string(), self.text.to_string(), self.enabled);
        response.widget_info(|| {
            let mut info = WidgetInfo::slider(enabled, value, label.clone());
            info.current_text_value = Some(text.clone());
            info
        });
        let held = response.dragged() || response.is_pointer_button_down_on();
        if ui.is_rect_visible(rect) {
            let share = ((value - min) / span) as f32;
            let origin = self.origin.map(|o| ((o.clamp(min, max) - min) / span) as f32);
            let center = pos2(rect.center().x, rect.top() + center(self.diameter));
            let look = Look {
                color: self.color,
                enabled: self.enabled,
                hot: self.enabled && (response.hovered() || held),
            };
            paint(ui.painter(), center, self.diameter, share, origin, &look);
            let dim = if self.enabled {
                theme::text_dim()
            } else {
                theme::text_faint()
            };
            fit_text(
                ui,
                caption_at(rect),
                self.caption,
                FontId::proportional,
                caption_font().size,
                rect.width(),
                dim,
            );
            if !self.bare {
                fit_text(
                    ui,
                    value_at(rect),
                    self.text,
                    theme::strong,
                    value_font().size,
                    rect.width(),
                    if self.enabled {
                        theme::text()
                    } else {
                        theme::text_faint()
                    },
                );
            }
        }
        let response = if !self.enabled {
            response
        } else {
            let response = response.on_hover_cursor(if held {
                CursorIcon::Grabbing
            } else {
                CursorIcon::Grab
            });
            if self.hint.is_empty() || held {
                response
            } else {
                response.on_hover_text(self.hint)
            }
        };
        (response, turn)
    }
}

/// На сколько щелчков повернули колесо мыши в этом кадре, без сглаживания: `y` от себя — плюс. Инерция
/// трекпада Mac не считается: пальцы уже подняли, и крутить дальше нечего.
pub fn wheel_steps(ui: &Ui) -> Vec2 {
    let line = ui.ctx().options(|o| o.input_options.line_scroll_speed);
    ui.input(|i| {
        i.events
            .iter()
            .map(|event| match event {
                Event::MouseWheel {
                    source: MouseWheelSource::Momentum,
                    ..
                } => Vec2::ZERO,
                Event::MouseWheel { unit, delta, .. } => match unit {
                    MouseWheelUnit::Point => *delta / line,
                    MouseWheelUnit::Line => *delta,
                    MouseWheelUnit::Page => *delta * 10.0,
                },
                _ => Vec2::ZERO,
            })
            .fold(Vec2::ZERO, |all, one| all + one)
    })
}

/// Строка по центру `at`; не помещается в `width` — мельче, но не мельче девяти точек.
fn fit_text(
    ui: &Ui,
    at: Pos2,
    text: &str,
    font: impl Fn(f32) -> FontId,
    size: f32,
    width: f32,
    color: Color32,
) {
    if text.is_empty() {
        return;
    }
    let painter = ui.painter();
    let mut size = size;
    let galley = loop {
        let galley = painter.layout_no_wrap(text.to_string(), font(size), color);
        if galley.size().x <= width || size <= 9.0 {
            break galley;
        }
        size -= 0.5;
    };
    let rect = Align2::CENTER_CENTER.anchor_size(at, galley.size());
    painter.galley(rect.min, galley, color);
}

/// Как ручка выглядит сейчас.
struct Look {
    color: Color32,
    enabled: bool,
    /// Под указателем или в руке.
    hot: bool,
}

/// Точки дуги кольца радиусом `radius` от доли `from` до доли `to` хода.
fn arc(center: Pos2, radius: f32, from: f32, to: f32) -> Vec<Pos2> {
    let (from, to) = (from.min(to), from.max(to));
    let steps = (((to - from) * 48.0).ceil() as usize).max(1);
    (0..=steps)
        .map(|k| {
            let angle = START + SWEEP * (from + (to - from) * k as f32 / steps as f32);
            center + radius * vec2(angle.cos(), angle.sin())
        })
        .collect()
}

/// Ручка: кольцо хода, на нём дуга положения, в середине сама ручка с риской.
fn paint(painter: &egui::Painter, center: Pos2, diameter: f32, share: f32, origin: Option<f32>, look: &Look) {
    let share = share.clamp(0.0, 1.0);
    let ring = if diameter >= 44.0 { 4.0 } else { 3.0 };
    let radius = diameter / 2.0 - ring / 2.0;
    painter.add(Shape::line(
        arc(center, radius, 0.0, 1.0),
        Stroke::new(ring, theme::well()),
    ));
    let color = if look.enabled {
        look.color
    } else {
        theme::button_hover()
    };
    let from = origin.unwrap_or(0.0);
    if (share - from).abs() > 0.004 {
        painter.add(Shape::line(
            arc(center, radius, from, share),
            Stroke::new(ring, color),
        ));
    } else if origin.is_some() {
        // ручка в своём нуле: на кольце — точка, чтобы нуль было видно
        let angle = START + SWEEP * from;
        painter.circle_filled(
            center + radius * vec2(angle.cos(), angle.sin()),
            ring / 2.0 + 0.5,
            color,
        );
    }
    let cap = diameter / 2.0 - ring - 3.0;
    let shade = if theme::is_light() { 22 } else { 70 };
    painter.circle_filled(
        center + vec2(0.0, 1.5),
        cap + 0.5,
        Color32::from_black_alpha(shade),
    );
    let edge = if look.hot {
        theme::text_dim()
    } else {
        theme::knob_edge()
    };
    painter.circle(center, cap, theme::knob(), Stroke::new(1.2, edge));
    let angle = START + SWEEP * share;
    let dir = vec2(angle.cos(), angle.sin());
    let mark = if look.enabled {
        theme::text()
    } else {
        theme::text_faint()
    };
    painter.line_segment(
        [center + dir * (cap * 0.38), center + dir * (cap - 2.5)],
        Stroke::new(2.0, mark),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_runs_three_quarters_of_a_circle_with_the_gap_below() {
        let center = pos2(100.0, 100.0);
        let points = arc(center, 10.0, 0.0, 1.0);
        let (first, last) = (points[0], *points.last().unwrap());
        // начало — внизу слева, конец — внизу справа, середина хода — ровно наверху
        assert!(first.x < center.x && first.y > center.y, "{first:?}");
        assert!(last.x > center.x && last.y > center.y, "{last:?}");
        assert!((first.y - last.y).abs() < 1e-3);
        let top = arc(center, 10.0, 0.5, 0.5)[0];
        assert!(
            (top.x - 100.0).abs() < 1e-3 && (top.y - 90.0).abs() < 1e-3,
            "{top:?}"
        );
        // дуга «от нуля вниз» идёт в ту же сторону, что и «вверх»: от меньшего к большему
        assert_eq!(arc(center, 10.0, 0.5, 0.2), arc(center, 10.0, 0.2, 0.5));
    }

    #[test]
    fn the_wheel_and_the_fingers_turn_but_their_inertia_does_not() {
        let turned = |source, unit, delta| {
            let wheel = Event::MouseWheel {
                source,
                unit,
                delta,
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            };
            let input = egui::RawInput {
                events: vec![wheel],
                ..Default::default()
            };
            let mut steps = Vec2::ZERO;
            let mut output = egui::Context::default().run_ui(input, |ui| steps = wheel_steps(ui));
            // рисовать этот кадр некому
            output.textures_delta.clear();
            steps
        };
        let line = turned(MouseWheelSource::Wheel, MouseWheelUnit::Line, vec2(0.0, 2.0));
        assert_eq!(line, vec2(0.0, 2.0));
        // два пальца по трекпаду: сорок точек — щелчок колеса
        let point = MouseWheelUnit::Point;
        assert_eq!(
            turned(MouseWheelSource::Trackpad, point, vec2(20.0, -80.0)),
            vec2(0.5, -2.0)
        );
        assert_eq!(
            turned(MouseWheelSource::Momentum, point, vec2(0.0, -80.0)),
            Vec2::ZERO
        );
    }

    #[test]
    fn the_place_for_a_knob_holds_its_caption_and_value() {
        assert_eq!(height(36.0), 36.0 + CAPTION + VALUE);
        // без строки значения место ниже, а центр ручки там же
        assert_eq!(bare_height(36.0), 36.0 + CAPTION + 2.0);
        assert_eq!(center(36.0), CAPTION + 18.0);
    }
}
