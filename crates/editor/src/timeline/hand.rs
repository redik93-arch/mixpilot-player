//! Рабочее поле под рукой: зажатым колёсиком мыши его двигают в любую сторону, как лист на столе.
//! Момент и дорожка, на которых колёсико нажали, остаются под указателем.

use super::{Places, Timeline};
use crate::editor::Editor;
use egui::{Event, Id, PointerButton, Popup, Pos2, Rect, Ui};

/// Что было под указателем, когда нажали колёсико.
#[derive(Clone, Copy, Debug)]
pub(super) struct Hand {
    /// Момент, секунды. Над панелями дорожек он бывает и раньше начала проекта.
    secs: f64,
    /// Высота указателя на экране.
    y: f32,
    /// На сколько были пролистаны дорожки.
    scrolled: f32,
}

/// Как пролистаны дорожки: вместе они бывают выше места, которое для них есть.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Scrolled {
    /// На сколько точек они ушли вверх.
    pub(super) by: f32,
    /// Дальше этого листать некуда. Ноль — видны все дорожки.
    pub(super) most: f32,
    /// Высота этого места.
    pub(super) room: f32,
}

/// Имя, под которым egui знает, что поле тянут.
fn dragged() -> Id {
    Id::unique("timeline-hand")
}

/// Поле держат зажатым колёсиком.
pub(super) fn is_holding(ui: &Ui) -> bool {
    ui.ctx().dragged_id() == Some(dragged())
}

impl Timeline {
    /// Зажатое колёсико ведёт поле за указателем: вправо и влево едет время, вверх и вниз —
    /// дорожки. Пока его держат, больше под указателем ничего не тянется и не подсвечивается:
    /// ползунок громкости или элемент, на котором колёсико нажали, стоит как стоял.
    pub(super) fn hand_gesture(&mut self, ui: &Ui, editor: &mut Editor, places: &Places) {
        let (pressed, down, busy, away, origin, pointer) = ui.input(|i| {
            let mouse = &i.pointer;
            (
                mouse.button_pressed(PointerButton::Middle),
                mouse.button_down(PointerButton::Middle),
                mouse.primary_down() || mouse.secondary_down(),
                // окно, из которого ушли по Alt+Tab, отпущенной кнопки может и не увидеть
                i.events
                    .iter()
                    .any(|event| matches!(event, Event::WindowFocused(false))),
                mouse.press_origin(),
                mouse.interact_pos(),
            )
        });
        let x = |at: Pos2| (at.x - places.ruler.left()) as f64;
        if pressed && down && !busy {
            // берётся точка, где колёсико нажали: к этому кадру указатель мог уже уйти дальше
            if let Some(at) = origin.filter(|at| self.can_hold(ui, places, *at)) {
                // раскрытое меню закрывается, как от любого нажатия мимо него
                Popup::close_all(ui.ctx());
                self.hand = Some(Hand {
                    secs: editor.view.secs_at(x(at)),
                    y: at.y,
                    scrolled: self.scrolled.by,
                });
            }
        }
        let Some(hand) = self.hand else {
            return;
        };
        if let Some(at) = pointer {
            editor.view.put(hand.secs, x(at));
            self.scrolled.by = (hand.scrolled + hand.y - at.y).clamp(0.0, self.scrolled.most);
            self.note_playhead(editor);
        }
        if down && !away {
            ui.ctx().set_dragged_id(dragged());
        } else {
            self.hand = None;
            if is_holding(ui) {
                ui.ctx().stop_dragging();
            }
        }
    }

    /// Можно ли взять поле в точке `at`: на дорожках, на их панелях, на линейке и в строке мастера.
    /// Полосы прокрутки тянут сами, а окно или меню поверх ленты её закрывает.
    fn can_hold(&self, ui: &Ui, places: &Places, at: Pos2) -> bool {
        let field = Rect::from_min_max(places.corner.min, places.body.max);
        let bar = ui.spacing().scroll;
        let bar_from = places.body.right() - bar.bar_outer_margin - bar.bar_width;
        let on_bar = self.scrolled.most > 0.0 && at.x >= bar_from && at.y >= places.body.top();
        field.contains(at)
            && at.y < field.bottom()
            && !places.corner.contains(at)
            && !on_bar
            && ui.ctx().layer_id_at(at) == Some(ui.layer_id())
    }
}
