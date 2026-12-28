//! Выделение дорожек на экране: галочка в полоске с номером и щелчки по панелям с Ctrl и Shift.

use crate::editor::Editor;
use crate::theme;
use egui::{
    pos2, Color32, Modifiers, Pos2, Rect, Response, Role, Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
    WidgetInfo,
};
use mixpilot_editor_core::TrackId;
use mixpilot_ui::os;

/// Сторона галочки и на сколько её середина ниже верха панели: она стоит вровень с именем дорожки.
const TICK: f32 = 14.0;
pub(super) const TICK_DOWN: f32 = 19.0;
/// Место, на котором галочку берёт указатель: во всю ширину полоски и досюда от верха панели.
pub(super) const TICK_PLACE: f32 = 29.0;

const HINT: &str =
    "Выделить дорожку, чтобы удалить её вместе с другими. С Shift — все подряд до этой, Ctrl+A — все";

/// Щелчок с этими клавишами ставит галочки, а не выбирает дорожку.
pub(super) fn ticking(keys: Modifiers) -> bool {
    keys.command || keys.shift
}

/// Щелчок по панели дорожки или по её столбику в микшере: выбрать дорожку, с Ctrl — поставить ей
/// галочку или снять, с Shift — поставить галочки подряд до неё.
pub(crate) fn pick_track(ui: &Ui, editor: &mut Editor, track: TrackId) {
    let keys = ui.input(|i| i.modifiers);
    if keys.shift {
        editor.tick_through(track);
    } else if keys.command {
        editor.toggle_tick(track);
    } else {
        editor.select_track(track);
    }
}

/// Цвет панели дорожки и её столбика в микшере.
pub(crate) fn panel_fill(editor: &Editor, track: TrackId) -> Color32 {
    if editor.highlighted(track) {
        theme::panel_selected()
    } else {
        theme::track_panel()
    }
}

/// Галочка дорожки: `at` — где её берёт указатель и её середина. `on_accent` — она стоит на полоске
/// цвета выбора и поэтому нарисована наоборот.
pub(super) fn tick_box(
    ui: &mut Ui,
    editor: &mut Editor,
    (number, track): (usize, TrackId),
    on_accent: bool,
    at: (Rect, Pos2),
) -> Response {
    let ticked = editor.ticked(track);
    let (place, center) = at;
    let response = ui
        .interact(place, ui.scope_id().with(("tick", track.0)), Sense::click())
        .on_hover_text(os::keys(HINT));
    response.widget_info(|| {
        WidgetInfo::selected(Role::CheckBox, true, ticked, format!("Выделить дорожку {number}"))
    });
    let (paint, ink) = if on_accent {
        (theme::on_accent(), theme::accent())
    } else {
        (theme::accent(), theme::on_accent())
    };
    let (fill, edge) = match (ticked, on_accent) {
        (true, _) => (paint, paint),
        (false, true) => (Color32::TRANSPARENT, paint),
        (false, false) if response.hovered() => (theme::field(), paint),
        (false, false) => (theme::field(), theme::text_faint()),
    };
    let square = Rect::from_center_size(center, Vec2::splat(TICK));
    let painter = ui.painter_at(place);
    painter.rect(square, 4.0, fill, Stroke::new(1.0, edge), StrokeKind::Inside);
    if ticked {
        let at = |x: f32, y: f32| pos2(square.left() + x, square.top() + y);
        let tick = vec![at(3.6, 7.2), at(6.1, 9.8), at(10.6, 4.6)];
        painter.add(Shape::line(tick, Stroke::new(1.8, ink)));
    }
    if response.clicked() {
        if ui.input(|i| i.modifiers.shift) {
            editor.tick_through(track);
        } else {
            editor.toggle_tick(track);
        }
    }
    response
}
