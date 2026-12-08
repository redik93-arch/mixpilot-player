//! Полоса урока: шаги с итогами проверок, маркеры проекта, бегунок позиции. Щелчок или
//! перетаскивание по полосе — перемотка туда.

use crate::model::{CheckStatus, Lesson, Session};
use egui::{
    pos2, vec2, Align2, Color32, FontId, Rect, Role, Sense, Shape, Stroke, StrokeKind, Ui, WidgetInfo,
};
use mixpilot_ui::theme;

/// Высота полосы.
pub const HEIGHT: f32 = 46.0;
/// Место под время слева и справа от полосы.
const TIME_WIDTH: f32 = 52.0;
/// Полоска маркеров и регионов внизу полосы.
const MARKER_LANE: f32 = 8.0;

/// Минуты и секунды: «1:05».
pub fn mmss(seconds: f64) -> String {
    let s = seconds.max(0.0);
    format!("{}:{:02}", (s / 60.0).floor() as u64, (s % 60.0).floor() as u64)
}

/// Где кончается полоса: запись урока или последний шаг, что дальше. Не короче секунды.
pub fn end_of(session: &Session) -> f64 {
    session
        .steps
        .iter()
        .map(|s| s.to)
        .fold(session.duration, f64::max)
        .max(1.0)
}

/// Цвет итога проверок шага.
pub fn verdict_color(verdict: Option<CheckStatus>) -> Color32 {
    match verdict {
        Some(CheckStatus::Ok) => theme::ok(),
        Some(CheckStatus::Fail) => theme::error(),
        Some(CheckStatus::Warn) => theme::warning(),
        Some(CheckStatus::Skipped) => theme::text_faint(),
        _ => theme::button(),
    }
}

/// Нарисовать полосу во всю ширину. `now` — позиция плеера сейчас. Возвращает позицию, куда
/// перемотать, если по полосе щёлкнули или отпустили бегунок.
pub fn show(ui: &mut Ui, lesson: Option<&Lesson>, session: &Session, now: f64) -> Option<f64> {
    let end = end_of(session);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
    let bar = Rect::from_min_max(
        pos2(row.left() + TIME_WIDTH, row.top()),
        pos2(row.right() - TIME_WIDTH, row.bottom()),
    );
    let response = ui.interact(bar, ui.scope_id().with("lesson-bar"), Sense::click_and_drag());
    response.widget_info(|| {
        let mut info = WidgetInfo::labeled(Role::Slider, true, "Полоса урока");
        info.current_text_value = Some(format!("{} из {}", mmss(now), mmss(end)));
        info
    });
    let x_of = |t: f64| bar.left() + (t.clamp(0.0, end) / end) as f32 * bar.width();
    let t_of = |x: f32| f64::from(((x - bar.left()) / bar.width()).clamp(0.0, 1.0)) * end;
    let painter = ui.painter_at(row);

    let time_font = FontId::monospace(12.5);
    painter.text(
        pos2(bar.left() - 8.0, bar.center().y),
        Align2::RIGHT_CENTER,
        mmss(now),
        time_font.clone(),
        theme::text(),
    );
    painter.text(
        pos2(bar.right() + 8.0, bar.center().y),
        Align2::LEFT_CENTER,
        mmss(end),
        time_font,
        theme::text_faint(),
    );
    painter.rect_filled(bar, 3.0, theme::well());

    // шаги: цвет — итог проверок, рамка — шаг, который идёт сейчас
    let steps_band = bar.top() + 4.0..=bar.bottom() - MARKER_LANE - 2.0;
    let mut under_pointer = None;
    let pointer = response.hover_pos();
    for (k, step) in session.steps.iter().enumerate() {
        let segment = Rect::from_x_y_ranges(x_of(step.from) + 1.0..=x_of(step.to) - 1.0, steps_band.clone());
        if segment.width() <= 0.0 {
            continue;
        }
        let verdict = session.verdict(&step.id);
        let color = verdict_color(verdict);
        let fill = if verdict.is_some() {
            color.gamma_multiply(0.35)
        } else {
            theme::track_panel()
        };
        painter.rect_filled(segment, 2.0, fill);
        painter.rect_filled(
            Rect::from_min_size(segment.min, vec2(segment.width(), 3.0)),
            2.0,
            color,
        );
        let active = usize::try_from(session.active_step).is_ok_and(|a| a == k);
        if active {
            painter.rect_stroke(
                segment,
                2.0,
                Stroke::new(1.5, theme::accent()),
                StrokeKind::Inside,
            );
        }
        let label = format!("{}. {}", k + 1, step.title);
        ui.painter_at(segment.shrink2(vec2(5.0, 0.0))).text(
            pos2(segment.left() + 6.0, segment.center().y + 1.5),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(12.0),
            if active { theme::text() } else { theme::text_dim() },
        );
        if pointer.is_some_and(|p| segment.x_range().contains(p.x)) {
            under_pointer = Some(format!(
                "{}. {} · {}–{}",
                k + 1,
                step.title,
                mmss(step.from),
                mmss(step.to)
            ));
        }
    }

    // маркеры чёрточкой, регионы полосой — внизу, под шагами
    if let Some(lesson) = lesson {
        let lane = Rect::from_x_y_ranges(bar.x_range(), bar.bottom() - MARKER_LANE..=bar.bottom() - 2.0);
        for marker in &lesson.markers {
            let x = x_of(marker.pos);
            match marker.end.filter(|_| marker.is_region) {
                Some(end) => {
                    let span = Rect::from_x_y_ranges(x..=x_of(end).max(x + 2.0), lane.y_range());
                    painter.rect_filled(span, 1.0, theme::marker().gamma_multiply(0.55));
                }
                None => {
                    painter.vline(x, lane.y_range(), Stroke::new(2.0, theme::marker()));
                }
            }
        }
    }

    // бегунок: где играет сейчас
    let head = x_of(now);
    painter.vline(head, bar.y_range(), Stroke::new(2.0, theme::playhead()));
    painter.add(Shape::convex_polygon(
        vec![
            pos2(head - 5.0, bar.top()),
            pos2(head + 5.0, bar.top()),
            pos2(head, bar.top() + 6.0),
        ],
        theme::playhead(),
        Stroke::NONE,
    ));

    // куда попадёт щелчок или отпущенный бегунок
    let latest = ui.input(|i| i.pointer.latest_pos());
    let ghost = if response.dragged() || response.is_pointer_button_down_on() {
        latest
    } else {
        pointer
    };
    if let Some(at) = ghost {
        let x = at.x.clamp(bar.left(), bar.right());
        painter.vline(x, bar.y_range(), Stroke::new(1.0, theme::text_dim()));
        let text = mmss(t_of(x));
        let galley = painter.layout_no_wrap(text, FontId::monospace(11.5), theme::text());
        let label = Rect::from_min_size(
            pos2(
                (x + 4.0).min(bar.right() - galley.size().x - 6.0),
                bar.top() + 2.0,
            ),
            galley.size() + vec2(4.0, 0.0),
        );
        painter.rect_filled(label, 2.0, theme::well());
        painter.galley(label.min + vec2(2.0, 0.0), galley, theme::text());
    }
    if let Some(text) = under_pointer {
        response.clone().on_hover_text(text);
    }
    if response.clicked() || response.drag_stopped() {
        return latest.map(|at| t_of(at.x));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SessionStep;

    #[test]
    fn time_is_written_as_minutes_and_seconds() {
        assert_eq!(mmss(0.0), "0:00");
        assert_eq!(mmss(5.9), "0:05");
        assert_eq!(mmss(65.0), "1:05");
        assert_eq!(mmss(600.0), "10:00");
        assert_eq!(mmss(-3.0), "0:00");
    }

    #[test]
    fn the_bar_ends_with_the_song_or_the_last_step() {
        let step = |to| SessionStep {
            to,
            ..SessionStep::default()
        };
        let mut session = Session {
            duration: 200.0,
            steps: vec![step(30.0), step(150.0)],
            ..Session::default()
        };
        assert_eq!(end_of(&session), 200.0);
        session.steps.push(step(230.0));
        assert_eq!(end_of(&session), 230.0);
        assert_eq!(
            end_of(&Session::default()),
            1.0,
            "пустой урок — не деление на ноль"
        );
    }
}
