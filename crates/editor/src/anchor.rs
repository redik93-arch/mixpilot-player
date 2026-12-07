//! Места окна для подсказок урока: где на этом кадре нарисована каждая часть окна.
//!
//! Части окна отмечают своё место, пока рисуются. Подсказка урока (`pane::tour`) рисуется
//! после них и всплывает у отмеченного места. Место, которое на этом кадре не рисовалось
//! (микшер закрыт, дорожек нет, панель дорожки ушла за край прокрутки), не находится, и
//! подсказка встаёт посреди окна.

use egui::{Context, Id, Rect, Ui};
use mixpilot_editor_lesson::Anchor;

#[derive(Clone, Copy)]
struct Marked {
    /// Номер прохода egui, на котором место отмечено.
    pass: u64,
    rect: Rect,
}

fn key(anchor: Anchor) -> Id {
    Id::unique(("lesson-anchor", anchor.name()))
}

/// Отметить, где на этом кадре нарисовано место окна. Пустое место не отмечается.
pub fn mark(ctx: &Context, anchor: Anchor, rect: Rect) {
    if !rect.is_positive() {
        return;
    }
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|data| data.insert_temp(key(anchor), Marked { pass, rect }));
}

/// Отметить место так, как его видно в `ui`: что ушло за край прокрутки, не отмечается.
pub fn mark_in(ui: &Ui, anchor: Anchor, rect: Rect) {
    mark(ui.ctx(), anchor, rect.intersect(ui.clip_rect()));
}

/// Где на этом кадре нарисовано место окна.
pub fn find(ctx: &Context, anchor: Anchor) -> Option<Rect> {
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|data| data.get_temp::<Marked>(key(anchor)))
        .filter(|marked| marked.pass == pass)
        .map(|marked| marked.rect)
}

/// Где место окна было нарисовано на последнем законченном кадре: для проверок снаружи кадра.
pub fn drawn(ctx: &Context, anchor: Anchor) -> Option<Rect> {
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|data| data.get_temp::<Marked>(key(anchor)))
        .filter(|marked| marked.pass + 1 == pass)
        .map(|marked| marked.rect)
}
