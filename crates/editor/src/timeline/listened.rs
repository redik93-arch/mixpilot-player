//! Участок, который слушают из чата: пока номер играет, на линейке и на дорожках видно, где он
//! начинается и где кончается.

use super::{screen_x, short_name, Timeline, MARKER_BAND};
use crate::editor::Editor;
use crate::theme;
use egui::{pos2, vec2, CornerRadius, FontId, Painter, Rect, Role, Sense, Stroke, Ui, WidgetInfo};
use mixpilot_editor_core::Time;

/// Насколько плотно участок закрашен на линейке и на дорожках.
const ON_RULER: f32 = 0.45;
const ON_LANE: f32 = 0.22;
/// Толщина линий по его краям, точек.
const EDGE: f32 = 2.0;

/// Участок, который играет, и его имя.
#[derive(Debug, Clone, PartialEq)]
pub struct Listened {
    pub from: Time,
    pub to: Time,
    /// Чем он подписан на линейке: «04 Ведущий».
    pub name: String,
}

impl Timeline {
    /// Какой участок слушают в этом кадре. `None` — никакой.
    pub fn listen_to(&mut self, listened: Option<Listened>) {
        self.listened = listened;
    }

    /// Полоса участка на линейке и его имя у начала. Имя видно и тогда, когда начало левее окна.
    pub(super) fn listened_on_ruler(&self, ui: &Ui, painter: &Painter, editor: &Editor, rect: Rect) {
        let Some(listened) = &self.listened else {
            return;
        };
        let Some(band) = self.listened_across(painter, editor, rect, ON_RULER) else {
            return;
        };
        let text = painter.layout_no_wrap(
            short_name(&listened.name),
            FontId::proportional(10.5),
            theme::on_accent(),
        );
        let flag = Rect::from_min_size(
            pos2(band.left(), rect.top() + 2.0),
            vec2(text.size().x + 10.0, MARKER_BAND - 3.0),
        );
        let corners = CornerRadius {
            nw: 0,
            ne: 3,
            sw: 0,
            se: 3,
        };
        painter.rect_filled(flag, corners, theme::accent());
        let place = pos2(flag.left() + 5.0, flag.center().y - text.size().y / 2.0);
        painter.galley(place, text, theme::on_accent());
        let shown = ui.interact(flag, ui.scope_id().with("listened"), Sense::hover());
        shown.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("Играет {}", listened.name)));
    }

    /// Участок на дорожке: заливка поверх волны, сквозь неё волну видно.
    pub(super) fn listened_on_lane(&self, painter: &Painter, editor: &Editor, rect: Rect) {
        self.listened_across(painter, editor, rect, ON_LANE);
    }

    /// Закрасить участок поперёк полосы и провести линии по его краям. Возвращает закрашенное.
    fn listened_across(&self, painter: &Painter, editor: &Editor, rect: Rect, fill: f32) -> Option<Rect> {
        let listened = self.listened.as_ref()?;
        let (x0, x1) = (
            screen_x(rect, &editor.view, listened.from),
            screen_x(rect, &editor.view, listened.to),
        );
        if x1 < rect.left() || x0 > rect.right() {
            return None;
        }
        let band = Rect::from_x_y_ranges(x0.max(rect.left())..=x1.min(rect.right()), rect.y_range());
        painter.rect_filled(band, 0.0, theme::accent().gamma_multiply(fill));
        for x in [x0, x1] {
            if (rect.left() - EDGE..=rect.right() + EDGE).contains(&x) {
                painter.vline(x, rect.y_range(), Stroke::new(EDGE, theme::accent()));
            }
        }
        Some(band)
    }
}
