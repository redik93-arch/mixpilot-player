//! Шаг урока, который идёт сейчас, и его проверки: что нужно, что есть сейчас, что уже решено.

use crate::model::{Check, CheckStatus, Session, SessionStep};
use crate::timeline::mmss;
use egui::{pos2, vec2, Color32, Painter, Rect, RichText, Sense, Shape, Stroke, Ui};
use mixpilot_ui::{markdown, theme};

/// Значок итога проверки: рисуется линиями, чтобы не зависеть от шрифта.
pub fn check_mark(painter: &Painter, rect: Rect, status: CheckStatus) {
    let c = rect.center();
    let r = rect.width().min(rect.height()) / 2.0;
    match status {
        CheckStatus::Ok => {
            painter.add(Shape::line(
                vec![
                    pos2(c.x - r * 0.7, c.y),
                    pos2(c.x - r * 0.2, c.y + r * 0.55),
                    pos2(c.x + r * 0.75, c.y - r * 0.6),
                ],
                Stroke::new(2.0, theme::ok()),
            ));
        }
        CheckStatus::Fail => {
            let s = Stroke::new(2.0, theme::error());
            let d = r * 0.6;
            painter.line_segment([pos2(c.x - d, c.y - d), pos2(c.x + d, c.y + d)], s);
            painter.line_segment([pos2(c.x - d, c.y + d), pos2(c.x + d, c.y - d)], s);
        }
        CheckStatus::Warn => {
            let points = vec![
                pos2(c.x, c.y - r * 0.85),
                pos2(c.x + r * 0.85, c.y + r * 0.7),
                pos2(c.x - r * 0.85, c.y + r * 0.7),
            ];
            painter.add(Shape::convex_polygon(points, theme::warning(), Stroke::NONE));
            painter.line_segment(
                [pos2(c.x, c.y - r * 0.3), pos2(c.x, c.y + r * 0.2)],
                Stroke::new(1.5, theme::ink()),
            );
            painter.circle_filled(pos2(c.x, c.y + r * 0.45), 0.9, theme::ink());
        }
        CheckStatus::Watching => {
            painter.circle_stroke(c, r * 0.55, Stroke::new(1.5, theme::accent()));
        }
        CheckStatus::Skipped => {
            painter.line_segment(
                [pos2(c.x - r * 0.5, c.y), pos2(c.x + r * 0.5, c.y)],
                Stroke::new(1.5, theme::text_faint()),
            );
        }
        CheckStatus::Pending | CheckStatus::Unknown => {
            painter.circle_filled(c, 2.0, theme::text_faint());
        }
    }
}

/// Значок итога в строке текста.
pub fn mark(ui: &mut Ui, status: CheckStatus) {
    let side = ui.text_style_height(&egui::TextStyle::Body);
    let (rect, _) = ui.allocate_exact_size(vec2(side, side), Sense::hover());
    check_mark(ui.painter(), rect, status);
}

/// Как сказать итог словами: для экранного диктора и тестов.
pub fn status_word(status: CheckStatus) -> &'static str {
    match status {
        CheckStatus::Ok => "выполнено",
        CheckStatus::Fail => "не выполнено",
        CheckStatus::Warn => "с замечанием",
        CheckStatus::Watching => "проверяется",
        CheckStatus::Skipped => "пропущено",
        CheckStatus::Pending | CheckStatus::Unknown => "ещё не началось",
    }
}

/// Нарисовать панель шага. Возвращает файл теории, который попросили открыть.
pub fn show(ui: &mut Ui, session: &Session) -> Option<String> {
    let active = usize::try_from(session.active_step).ok();
    let step = active.and_then(|i| session.steps.get(i));
    let previous = match active {
        Some(i) if i > 0 => session.steps.get(i - 1),
        None if session.finished() => session.steps.last(),
        _ => None,
    };
    let Some(shown) = step.or(previous) else {
        // вне шагов: до первого, между шагами или после последнего
        let next = session.steps.iter().find(|s| s.from > session.pos);
        let head = if !session.steps.iter().any(|s| s.to <= session.pos) {
            "Ждём начала"
        } else if next.is_some() {
            "Между шагами"
        } else {
            "Все шаги позади"
        };
        ui.label(RichText::new(head).font(theme::strong(18.0)));
        ui.add_space(4.0);
        ui.label(
            RichText::new(format!("Позиция {} — вне шагов урока.", mmss(session.pos)))
                .color(theme::text_dim()),
        );
        if let Some(next) = next {
            ui.add_space(8.0);
            ui.label(
                RichText::new(format!("Дальше: {} с {}", next.title, mmss(next.from)))
                    .color(theme::text_faint()),
            );
        }
        return None;
    };
    let number = session
        .steps
        .iter()
        .position(|s| s.id == shown.id)
        .map_or(0, |i| i + 1);
    let next = match (active, step) {
        (Some(i), Some(_)) => session.steps.get(i + 1),
        _ => None,
    };
    if ui.available_width() < crate::lesson::STEP_TWO_COLUMNS {
        head(ui, session, shown, number);
        let theory = checks(ui, session, shown);
        next_line(ui, next);
        return theory;
    }
    // широкая плитка: что сделать — слева, проверки — справа
    let gap = 24.0;
    let left = ((ui.available_width() - gap) * 0.46).floor();
    let spacing = ui.spacing().item_spacing.x;
    let mut theory = None;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        let height = ui.available_height();
        ui.allocate_ui_with_layout(
            vec2(left, height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(left);
                ui.spacing_mut().item_spacing.x = spacing;
                head(ui, session, shown, number);
                next_line(ui, next);
            },
        );
        let right = ui.available_width();
        ui.allocate_ui_with_layout(
            vec2(right, height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(right);
                ui.spacing_mut().item_spacing.x = spacing;
                theory = checks(ui, session, shown);
            },
        );
    });
    theory
}

/// Начало шага: номер и время, название, что сделать.
fn head(ui: &mut Ui, session: &Session, shown: &SessionStep, number: usize) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.label(
            RichText::new(format!(
                "Шаг {number} из {} · {}–{}",
                session.steps.len(),
                mmss(shown.from),
                mmss(shown.to)
            ))
            .color(theme::text_dim()),
        );
        if shown.attempt > 1 {
            ui.label(RichText::new(format!(" · попытка {}", shown.attempt)).color(theme::warning()));
        }
    });
    ui.add_space(2.0);
    ui.label(RichText::new(&shown.title).font(theme::strong(19.0)));
    ui.add_space(6.0);
    if !shown.text.trim().is_empty() {
        markdown::show(ui, &shown.text);
        ui.add_space(10.0);
    }
}

/// Проверки шага. Возвращает файл теории, который попросили открыть.
fn checks(ui: &mut Ui, session: &Session, shown: &SessionStep) -> Option<String> {
    let mut theory = None;
    for check in session.checks_of(&shown.id) {
        if let Some(file) = check_row(ui, check) {
            theory = Some(file);
        }
        ui.add_space(4.0);
    }
    theory
}

/// «Дальше: …» — следующий шаг, если он есть.
fn next_line(ui: &mut Ui, next: Option<&SessionStep>) {
    if let Some(next) = next {
        ui.add_space(8.0);
        ui.label(
            RichText::new(format!("Дальше: {} с {}", next.title, mmss(next.from))).color(theme::text_faint()),
        );
    }
}

/// Шаг, который идёт сейчас, одной строкой — «Шаг 3 из 7 · Срежь низ» — и итоги его проверок:
/// для панели канала, которая на время встаёт на место шагов. Вне шагов — `None`.
pub fn brief(session: &Session) -> Option<(String, Vec<CheckStatus>)> {
    let i = usize::try_from(session.active_step).ok()?;
    let step = session.steps.get(i)?;
    let marks = session.checks_of(&step.id).map(|c| c.status).collect();
    Some((
        format!("Шаг {} из {} · {}", i + 1, session.steps.len(), step.title),
        marks,
    ))
}

/// Плашка строки проверки — мягкая, цвета её итога: зелёная, красная, жёлтая или серая.
fn row_colors(status: CheckStatus) -> (Color32, Color32) {
    match status {
        CheckStatus::Ok => (theme::ok_fill(), theme::ok_edge()),
        CheckStatus::Fail => (theme::bad_fill(), theme::bad_edge()),
        CheckStatus::Warn => (theme::warn_fill(), theme::warn_edge()),
        _ => (theme::window(), theme::border()),
    }
}

/// Что нужно и что есть одной строкой: «−10…−4 дБ · −6,5 дБ», у реакции — за сколько.
fn detail_text(check: &Check) -> String {
    let reaction = match (check.kind.as_str(), check.reaction) {
        ("reaction", Some(seconds)) => format!("реакция {seconds:.1} с"),
        _ => String::new(),
    };
    [&check.target, &reaction, &check.value, &check.detail]
        .into_iter()
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Строка проверки в отчёте конца урока: значок и что проверялось слева, что нужно и что было —
/// справа, одной строкой; у невыполненной — «Теория».
pub(crate) fn report_row(ui: &mut Ui, check: &Check) -> Option<String> {
    let mut theory = None;
    let (fill, edge) = row_colors(check.status);
    let detail = detail_text(check);
    theme::notice_frame(fill, edge)
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::containers::Sides::new().shrink_left().wrap().show(
                ui,
                |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    mark(ui, check.status);
                    let message = ui.label(&check.message);
                    message.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::Label,
                            true,
                            format!("{}: {}", check.message, status_word(check.status)),
                        )
                    });
                    if check.soft() {
                        ui.label(RichText::new("мягкая").color(theme::text_faint()));
                    }
                    let failed = matches!(check.status, CheckStatus::Fail | CheckStatus::Warn);
                    if let (Some(file), true) = (&check.theory, failed) {
                        if ui
                            .link(RichText::new("Теория").color(theme::accent()))
                            .on_hover_text("Что это и как сделать — откроется здесь же")
                            .clicked()
                        {
                            theory = Some(file.clone());
                        }
                    }
                },
                |ui| {
                    if !detail.is_empty() {
                        ui.label(
                            RichText::new(&detail)
                                .color(theme::text_dim())
                                .size(theme::body_size(ui.style()) - 1.5),
                        );
                    }
                },
            );
        });
    theory
}

/// Строка проверки: значок, что нужно, что есть; у невыполненной — ссылка на теорию.
pub(crate) fn check_row(ui: &mut Ui, check: &Check) -> Option<String> {
    let mut theory = None;
    let (fill, edge) = row_colors(check.status);
    theme::notice_frame(fill, edge)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                mark(ui, check.status);
                ui.vertical(|ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        let message = ui.label(&check.message);
                        // для экранного диктора и тестов итог проверки — словами
                        message.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::Role::Label,
                                true,
                                format!("{}: {}", check.message, status_word(check.status)),
                            )
                        });
                        if check.soft() {
                            ui.label(RichText::new(" · мягкая").color(theme::text_faint()));
                        }
                    });
                    // что нужно, что есть; у проверки реакции — за сколько среагировали
                    let detail = detail_text(check);
                    if !detail.is_empty() {
                        ui.label(
                            RichText::new(detail)
                                .color(theme::text_dim())
                                .size(theme::body_size(ui.style()) - 1.0),
                        );
                    }
                    let failed = matches!(check.status, CheckStatus::Fail | CheckStatus::Warn);
                    if let (Some(file), true) = (&check.theory, failed) {
                        if ui
                            .link(RichText::new("Теория").color(theme::accent()))
                            .on_hover_text("Что это и как сделать — откроется здесь же")
                            .clicked()
                        {
                            theory = Some(file.clone());
                        }
                    }
                });
            });
        });
    theory
}

/// Цвет числа итогов на экране конца урока.
pub fn tally_color(status: CheckStatus) -> Color32 {
    match status {
        CheckStatus::Ok => theme::ok(),
        CheckStatus::Fail => theme::error(),
        CheckStatus::Warn => theme::warning(),
        _ => theme::text_dim(),
    }
}
