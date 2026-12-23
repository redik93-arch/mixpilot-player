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

/// Где урок сейчас.
pub(crate) enum Now<'a> {
    /// Идёт шаг `number` (считая с единицы).
    Step {
        number: usize,
        step: &'a SessionStep,
        next: Option<&'a SessionStep>,
    },
    /// Вне шагов: до первого, между шагами или после последнего.
    Outside {
        head: &'static str,
        next: Option<&'a SessionStep>,
    },
}

/// Какой шаг идёт сейчас.
pub(crate) fn now(session: &Session) -> Now<'_> {
    let active = usize::try_from(session.active_step).ok();
    let step = active.and_then(|i| session.steps.get(i));
    let previous = match active {
        Some(i) if i > 0 => session.steps.get(i - 1),
        None if session.finished() => session.steps.last(),
        _ => None,
    };
    let Some(shown) = step.or(previous) else {
        let next = session.steps.iter().find(|s| s.from > session.pos);
        let head = if !session.steps.iter().any(|s| s.to <= session.pos) {
            "Ждём начала"
        } else if next.is_some() {
            "Между шагами"
        } else {
            "Все шаги позади"
        };
        return Now::Outside { head, next };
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
    Now::Step {
        number,
        step: shown,
        next,
    }
}

/// Нарисовать панель шага. Возвращает файл теории, который попросили открыть.
pub fn show(ui: &mut Ui, session: &Session) -> Option<String> {
    let (shown, number, next) = match now(session) {
        Now::Step { number, step, next } => (step, number, next),
        Now::Outside { head, next } => {
            outside(ui, session, head, next);
            return None;
        }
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

/// Вне шагов: где урок и что дальше.
fn outside(ui: &mut Ui, session: &Session, head: &str, next: Option<&SessionStep>) {
    ui.label(RichText::new(head).font(theme::strong(18.0)));
    ui.add_space(4.0);
    ui.label(
        RichText::new(format!("Позиция {} — вне шагов урока.", mmss(session.pos))).color(theme::text_dim()),
    );
    next_line(ui, next);
}

/// «Шаг 3 из 7 · 1:22–1:45».
pub(crate) fn number_text(session: &Session, shown: &SessionStep, number: usize) -> String {
    format!(
        "Шаг {number} из {} · {}–{}",
        session.steps.len(),
        mmss(shown.from),
        mmss(shown.to)
    )
}

/// Начало шага: номер и время, название, что сделать.
fn head(ui: &mut Ui, session: &Session, shown: &SessionStep, number: usize) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.label(RichText::new(number_text(session, shown, number)).color(theme::text_dim()));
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
pub(crate) fn row_colors(status: CheckStatus) -> (Color32, Color32) {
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
        // программа пишет время реакции и в пояснении: дважды его не повторяем
        ("reaction", Some(seconds)) if !check.detail.starts_with("реакция ") => {
            format!("реакция {seconds:.1} с")
        }
        _ => String::new(),
    };
    // к концу шага программа повторяет «что есть» в пояснении («не в норме: … · к концу шага не в
    // норме: …»): второй раз тот же перечень каналов не пишем
    let repeated = !check.value.is_empty()
        && check
            .detail
            .strip_suffix(check.value.as_str())
            .is_some_and(|before| before.is_empty() || before.ends_with(' '));
    let value = if repeated { "" } else { check.value.as_str() };
    [
        check.target.as_str(),
        reaction.as_str(),
        value,
        check.detail.as_str(),
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(" · ")
}

/// Что с проверкой сейчас, — для полосы под полным пультом, где места мало. Каналы проверки названы в
/// ней самой, а те, что не в норме, перечислены без слов «не в норме»: их место занимают сами каналы.
/// `needed` — ещё и чего ждём; без него — только то, что есть: чего ждём, тоже сказано в проверке.
pub(crate) fn now_text(check: &Check, needed: bool) -> String {
    let now = check.value.strip_prefix("не в норме: ").unwrap_or(&check.value);
    let decided = !matches!(check.status, CheckStatus::Pending | CheckStatus::Watching);
    // после решения в пояснении — почему так: «не сделано за 4 с», «в норме 43% времени»; у входов
    // там всегда то, что нужно
    let why = needed || now.is_empty() || (decided && check.kind != "input");
    let repeats = !now.is_empty()
        && (check.detail.ends_with(check.value.as_str()) || check.detail == "в норме к концу шага");
    let detail = if why && !repeats {
        check.detail.as_str()
    } else {
        ""
    };
    [now, detail]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Просвет между значком итога, проверкой, «мягкая» и «Теория» в строке отчёта.
const HEAD_GAP: f32 = 6.0;
/// Наименьший просвет между проверкой и пояснением справа от неё.
const DETAIL_GAP: f32 = 16.0;

/// Строка проверки в отчёте конца урока: значок, что проверялось, у невыполненной — «Теория»; что
/// нужно и что было — справа на той же строке, когда всё помещается в одну строку, иначе под
/// проверкой, с переносом по словам. У уроков на сцене пояснение длинное — перечень каналов; в
/// одной строке с проверкой оно забирало всю ширину, и проверка переносилась по букве.
pub(crate) fn report_row(ui: &mut Ui, check: &Check) -> Option<String> {
    let mut theory = None;
    let (fill, edge) = row_colors(check.status);
    let detail = detail_text(check);
    theme::notice_frame(fill, edge)
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing = vec2(HEAD_GAP, 0.0);
                // значок — по середине первой строки; всё остальное — правее него, и перенесённые
                // строки начинаются под текстом проверки, а не под значком
                let line = ui.spacing().interact_size.y;
                let side = ui.text_style_height(&egui::TextStyle::Body);
                let (place, _) = ui.allocate_exact_size(vec2(side, line), Sense::hover());
                check_mark(
                    ui.painter(),
                    Rect::from_center_size(place.center(), vec2(side, side)),
                    check.status,
                );
                let width = ui.available_width();
                ui.vertical(|ui| {
                    ui.set_width(width);
                    if detail.is_empty() {
                        ui.horizontal_wrapped(|ui| theory = report_head(ui, check));
                        return;
                    }
                    let mut font = egui::TextStyle::Body.resolve(ui.style());
                    font.size -= 1.5;
                    let text = RichText::new(&detail).color(theme::text_dim()).size(font.size);
                    let wanted = text_width(ui, &detail, font);
                    if head_width(ui, check) + DETAIL_GAP + wanted <= width {
                        // всё в одну строку: пояснение — у правого края
                        ui.horizontal(|ui| {
                            theory = report_head(ui, check);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.add(egui::Label::new(text).extend());
                            });
                        });
                    } else {
                        ui.horizontal_wrapped(|ui| theory = report_head(ui, check));
                        ui.add(egui::Label::new(text).wrap());
                        ui.add_space(2.0);
                    }
                });
            });
        });
    theory
}

/// Ширина текста одной строкой, с точкой в запас на округление.
fn text_width(ui: &Ui, text: &str, font: egui::FontId) -> f32 {
    ui.painter()
        .layout_no_wrap(text.to_string(), font, theme::text())
        .size()
        .x
        .ceil()
        + 1.0
}

/// Сколько места просит начало строки отчёта одной строкой: проверка, «мягкая» и «Теория».
fn head_width(ui: &Ui, check: &Check) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let mut width = text_width(ui, &check.message, font.clone());
    if check.soft() {
        width += HEAD_GAP + text_width(ui, "мягкая", font.clone());
    }
    if theory_of(check).is_some() {
        width += HEAD_GAP + text_width(ui, "Теория", font);
    }
    width
}

/// Теория проверки, если её стоит открыть: проверка не выполнена или с замечанием.
pub(crate) fn theory_of(check: &Check) -> Option<&String> {
    let failed = matches!(check.status, CheckStatus::Fail | CheckStatus::Warn);
    check.theory.as_ref().filter(|_| failed)
}

/// Начало строки отчёта: что проверялось, «мягкая» и «Теория». Возвращает файл теории, который
/// попросили открыть.
fn report_head(ui: &mut Ui, check: &Check) -> Option<String> {
    let mut theory = None;
    ui.spacing_mut().item_spacing.x = HEAD_GAP;
    let message = ui.label(&check.message);
    message.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Label,
            true,
            format!("{}: {}", check.message, status_word(check.status)),
        )
    });
    // слово и ссылка не переносятся посреди себя, а целиком уходят на следующую строку
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
    if check.soft() {
        ui.label(RichText::new("мягкая").color(theme::text_faint()));
    }
    if let Some(file) = theory_of(check) {
        if ui
            .link(RichText::new("Теория").color(theme::accent()))
            .on_hover_text("Что это и как сделать — откроется здесь же")
            .clicked()
        {
            theory = Some(file.clone());
        }
    }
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

#[cfg(test)]
mod tests {
    use super::{detail_text, now_text};
    use crate::model::{Check, CheckStatus};

    fn check(kind: &str, target: &str, value: &str, detail: &str, reaction: Option<f64>) -> Check {
        Check {
            kind: kind.into(),
            target: target.into(),
            value: value.into(),
            detail: detail.into(),
            reaction,
            ..Check::default()
        }
    }

    #[test]
    fn the_detail_names_what_was_needed_and_what_was() {
        let fader = check("fader", "−10…−4 дБ", "−6,5 дБ", "", None);
        assert_eq!(detail_text(&fader), "−10…−4 дБ · −6,5 дБ");
        let fast = check("reaction", "6 Вокал 1", "-1.1 дБ", "", Some(0.62));
        assert_eq!(detail_text(&fast), "6 Вокал 1 · реакция 0.6 с · -1.1 дБ");
        let said = check("reaction", "6 Вокал 1", "-1.1 дБ", "реакция 0.6 с", Some(0.62));
        assert_eq!(detail_text(&said), "6 Вокал 1 · -1.1 дБ · реакция 0.6 с");
        let mostly = check(
            "param",
            "группа «запас»",
            "все в норме",
            "в норме 100% времени",
            None,
        );
        assert_eq!(
            detail_text(&mostly),
            "группа «запас» · все в норме · в норме 100% времени"
        );
        assert_eq!(detail_text(&check("forbidden", "", "", "", None)), "");
    }

    /// К концу шага программа пишет в пояснении то же, что в «что есть»: перечень каналов не
    /// повторяем.
    #[test]
    fn the_detail_does_not_repeat_the_value() {
        let value = "не в норме: 8 Вокал 3 -11.6 дБ, 9 Вокал 4 -12.6 дБ";
        let at_end = check(
            "param",
            "группа «запас»",
            value,
            &format!("к концу шага {value}"),
            None,
        );
        assert_eq!(
            detail_text(&at_end),
            "группа «запас» · к концу шага не в норме: 8 Вокал 3 -11.6 дБ, 9 Вокал 4 -12.6 дБ"
        );
        // случайное совпадение посреди пояснения — не повтор
        let late = check("reaction", "6 Вокал 1", "4", "не сделано за 4 с", None);
        assert_eq!(detail_text(&late), "6 Вокал 1 · 4 · не сделано за 4 с");
        let glued = check("param", "мастер", "выкл", "к концу шага всё выкл", None);
        assert_eq!(detail_text(&glued), "мастер · к концу шага всё выкл");
        let part = check("param", "мастер", "кл", "к концу шага выкл", None);
        assert_eq!(detail_text(&part), "мастер · кл · к концу шага выкл");
    }

    /// Полоса под полным пультом: что с проверкой сейчас, без повторов.
    #[test]
    fn under_the_mixer_a_check_says_what_is_there_now() {
        let now = |status: CheckStatus, kind: &str, value: &str, detail: &str| {
            let mut check = check(kind, "цель", value, detail, None);
            check.status = status;
            (now_text(&check, false), now_text(&check, true))
        };
        let same = |text: &str| (text.to_string(), text.to_string());
        use CheckStatus::{Fail, Ok, Watching};
        // пока шаг идёт: чего ждём — только подробно
        let closed = "не в норме: 8 Вокал 3 -11.6 дБ, 9 Вокал 4 -12.6 дБ";
        let channels = "8 Вокал 3 -11.6 дБ, 9 Вокал 4 -12.6 дБ";
        assert_eq!(
            now(Watching, "param", closed, "нужно до -30.0 дБ"),
            (channels.to_string(), format!("{channels} · нужно до -30.0 дБ"))
        );
        assert_eq!(
            now(Watching, "forbidden", "не трогали", "менять нельзя"),
            ("не трогали".into(), "не трогали · менять нельзя".into())
        );
        assert_eq!(
            now(Watching, "input", "", "метры недоступны"),
            same("метры недоступны")
        );
        // шаг кончился: почему так
        assert_eq!(
            now(Fail, "param", closed, &format!("к концу шага {closed}")),
            same(channels)
        );
        assert_eq!(
            now(Ok, "param", "все в норме", "в норме к концу шага"),
            same("все в норме")
        );
        assert_eq!(
            now(Fail, "reaction", "-12.0 дБ", "не сделано за 4 с"),
            same("-12.0 дБ · не сделано за 4 с")
        );
        assert_eq!(
            now(Ok, "input", "уровни в норме", "без перегруза"),
            ("уровни в норме".into(), "уровни в норме · без перегруза".into())
        );
    }
}
