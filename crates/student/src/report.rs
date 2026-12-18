//! Экран «Урок закончен»: слева итоги — счёт проверок, что разобрать, итог в MChat и кнопки,
//! справа отчёт вкладками — проверки по шагам, уровни по метрам и пульт в конце урока. Раньше
//! отчёт открывался только страницей в браузере.
//!
//! Шаги и проверки окно берёт из хода урока, уровни и пульт — из сводки, которую программа пишет
//! рядом с отчётом (`GET /api/report/summary`). Файл отчёта для печати остаётся: его открывает
//! кнопка «Отчёт в браузере».

use crate::app::{Action, Report, StudentApp};
use crate::mirror::db_text;
use crate::model::{Check, CheckStatus, LevelRow, Levels, Session, StandSnapshot, Summary};
use crate::timeline::mmss;
use crate::{account, screens, steps};
use egui::{vec2, Margin, Rect, RichText, Role, Stroke, Ui, UiBuilder, WidgetInfo};
use mixpilot_ui::theme;

/// Уже этого или ниже [`TWO_COLUMNS_HEIGHT`] — итоги над отчётом, одной прокруткой; шире — итоги
/// слева, отчёт справа, у каждого своя прокрутка, кнопки всегда видны.
pub(crate) const TWO_COLUMNS: f32 = 960.0;
pub(crate) const TWO_COLUMNS_HEIGHT: f32 = 460.0;
/// Доля итогов в ширине (и её пределы).
const RESULTS_SHARE: f32 = 0.38;
const RESULTS_LEAST: f32 = 340.0;
const RESULTS_MOST: f32 = 520.0;
/// На сколько полоса прокрутки плитки правее её содержимого (поля плитки — 20 и 24).
const SCROLL_GUTTER: f32 = 10.0;

/// Вкладка отчёта.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Tab {
    #[default]
    Steps,
    Levels,
    Mixer,
}

/// Экран «Урок закончен».
pub(crate) fn screen(app: &StudentApp, ui: &mut Ui, session: &Session, actions: &mut Vec<Action>) {
    // сводка — только этого отчёта: у прошлого урока она своя
    let summary = app
        .report
        .as_ref()
        .filter(|r| session.report_file.as_ref() == Some(&r.file));
    let room = ui.available_rect_before_wrap();
    if room.width() < TWO_COLUMNS || room.height() < TWO_COLUMNS_HEIGHT {
        screens::page(ui, |ui| {
            screens::tile(ui, "", |ui| {
                results(ui, session, summary, actions);
                ui.add_space(16.0);
                foot(app, ui, session, actions);
            });
            screens::tile(ui, "", |ui| {
                let tab = tabs(ui, summary);
                ui.add_space(12.0);
                if let Some(file) = tab_content(ui, tab, session, summary) {
                    actions.push(Action::Theory(file));
                }
                ui.add_space(12.0);
                saved(ui, session, summary);
            });
        });
        return;
    }
    let margin = if room.width() >= screens::TWO_COLUMNS + 48.0 {
        24.0
    } else {
        16.0
    };
    let area = Rect::from_min_max(room.min + vec2(margin, 14.0), room.max - vec2(margin, 16.0));
    let left = ((area.width() - screens::GAP) * RESULTS_SHARE)
        .clamp(RESULTS_LEAST, RESULTS_MOST)
        .floor();
    let left = Rect::from_min_size(area.min, vec2(left, area.height()));
    let right = Rect::from_min_max(egui::pos2(left.right() + screens::GAP, area.top()), area.max);
    // плитки — своими кусками окна: тень плитки не обрезается краем панели
    let mut column = ui.new_child(UiBuilder::new().max_rect(left));
    theme::tile_frame()
        .inner_margin(Margin::symmetric(24, 20))
        .show(&mut column, |ui| {
            ui.set_min_size(ui.available_size());
            // кнопки и итог в MChat — внизу плитки, всегда на виду
            egui::Panel::bottom("report-foot")
                .resizable(false)
                .show_separator_line(false)
                .default_size(80.0)
                .frame(egui::Frame::NONE.inner_margin(Margin {
                    top: 12,
                    ..Margin::ZERO
                }))
                .show(ui, |ui| foot(app, ui, session, actions));
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ui, |ui| {
                    scrolled(ui, "report-results", |ui| results(ui, session, summary, actions));
                });
        });
    let mut column = ui.new_child(UiBuilder::new().max_rect(right));
    theme::tile_frame()
        .inner_margin(Margin::symmetric(20, 16))
        .show(&mut column, |ui| {
            ui.set_min_size(ui.available_size());
            let mut tab = Tab::Steps;
            egui::Panel::top("report-tabs")
                .resizable(false)
                .show_separator_line(false)
                .frame(egui::Frame::NONE.inner_margin(Margin {
                    bottom: 12,
                    ..Margin::ZERO
                }))
                .show(ui, |ui| tab = tabs(ui, summary));
            egui::Panel::bottom("report-saved")
                .resizable(false)
                .show_separator_line(false)
                .frame(egui::Frame::NONE.inner_margin(Margin {
                    top: 10,
                    ..Margin::ZERO
                }))
                .show(ui, |ui| saved(ui, session, summary));
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ui, |ui| {
                    scrolled(ui, "report-tab", |ui| {
                        if let Some(file) = tab_content(ui, tab, session, summary) {
                            actions.push(Action::Theory(file));
                        }
                    });
                });
        });
    ui.advance_cursor_after_rect(area);
}

/// Прокрутка середины плитки. Полоса прокрутки — в поле плитки, на [`SCROLL_GUTTER`] правее
/// содержимого: так она не ложится на текст и на края строк проверок.
fn scrolled(ui: &mut Ui, id: &str, add: impl FnOnce(&mut Ui)) {
    let room = ui.available_rect_before_wrap();
    let mut wide = ui.new_child(UiBuilder::new().max_rect(room.with_max_x(room.right() + SCROLL_GUTTER)));
    // середина плитки обрезает всё, что шире неё: полосе в поле плитки нужно место
    let mut clip = ui.clip_rect();
    clip.max.x += SCROLL_GUTTER;
    wide.set_clip_rect(clip);
    egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, false])
        .show(&mut wide, |ui| {
            ui.set_width(room.width());
            add(ui);
        });
    ui.advance_cursor_after_rect(room);
}

/// Итоги: заголовок, счёт проверок, что разобрать.
fn results(ui: &mut Ui, session: &Session, summary: Option<&Report>, actions: &mut Vec<Action>) {
    ui.add(
        egui::Label::new(RichText::new("Урок закончен").font(theme::heavy(screens::SCREEN_TITLE)))
            .selectable(false),
    );
    ui.add_space(2.0);
    ui.add(
        egui::Label::new(
            RichText::new(format!("{} · {}", session.student, session.lesson_title)).color(theme::text_dim()),
        )
        .wrap(),
    );
    ui.add_space(14.0);
    tally(ui, session);
    ui.add_space(6.0);
    let count = |status: CheckStatus| session.checks.iter().filter(|c| c.status == status).count();
    let skipped = count(CheckStatus::Skipped);
    let mut rest = if skipped > 0 {
        format!("{skipped} пропущено, всего проверок {}", session.checks.len())
    } else {
        format!("всего проверок {}", session.checks.len())
    };
    if let Some(changes) = changes(summary) {
        rest.push_str(&format!(" · движений на пульте {changes}"));
    }
    screens::small(ui, rest);
    ui.add_space(20.0);
    heading(ui, "Что разобрать");
    let failures = failures(session);
    if failures.is_empty() {
        ui.label(RichText::new("Ошибок нет.").color(theme::ok()));
    }
    for check in failures {
        if let Some(file) = failure_row(ui, check) {
            actions.push(Action::Theory(file));
        }
        ui.add_space(4.0);
    }
}

/// Счёт проверок тремя плашками: выполнено, не выполнено, с замечанием.
fn tally(ui: &mut Ui, session: &Session) {
    let count = |status: CheckStatus| session.checks.iter().filter(|c| c.status == status).count();
    tally_cards(
        ui,
        [
            count(CheckStatus::Ok),
            count(CheckStatus::Fail),
            count(CheckStatus::Warn),
        ],
    );
}

/// Три плашки счёта: выполнено, не выполнено, с замечанием (`counts` — в этом порядке). Пустая
/// — серая. Тот же счёт в конце урока звукооператора и урока «Звукоредактора».
pub(crate) fn tally_cards(ui: &mut Ui, counts: [usize; 3]) {
    let gap = 8.0;
    // в одной колонке узкого окна плашки не растягиваются на всю ширину
    let width = ((ui.available_width().min(480.0) - 2.0 * gap) / 3.0).floor();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for ((status, word), n) in [
            (CheckStatus::Ok, "выполнено"),
            (CheckStatus::Fail, "не выполнено"),
            (CheckStatus::Warn, "с замечанием"),
        ]
        .into_iter()
        .zip(counts)
        {
            let (fill, edge, color) = match status {
                _ if n == 0 => (theme::window(), theme::border(), theme::text_faint()),
                CheckStatus::Ok => (theme::ok_fill(), theme::ok_edge(), theme::ok()),
                CheckStatus::Fail => (theme::bad_fill(), theme::bad_edge(), theme::error()),
                _ => (theme::warn_fill(), theme::warn_edge(), theme::warning()),
            };
            let response = egui::Frame::NONE
                .fill(fill)
                .stroke(Stroke::new(1.0, edge))
                .corner_radius(theme::RADIUS)
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    // поля плашки и её кайма — внутри её доли ширины
                    ui.set_width(width - 26.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.add(
                            egui::Label::new(
                                RichText::new(n.to_string())
                                    .font(theme::strong(26.0))
                                    .color(color),
                            )
                            .selectable(false),
                        );
                        ui.add(
                            egui::Label::new(RichText::new(word).color(theme::text_dim()).size(12.5))
                                .truncate()
                                .selectable(false),
                        );
                    });
                })
                .response;
            response.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{word}: {n}")));
        }
    });
}

/// Внизу итогов: что с итогом для MChat и кнопки «Отчёт в браузере» и «Новый урок» справа.
fn foot(app: &StudentApp, ui: &mut Ui, session: &Session, actions: &mut Vec<Action>) {
    if let Some(status) = &app.status {
        account::result_line(ui, status.result.as_ref(), status.outbox.as_ref());
        if status.result.is_some() {
            ui.add_space(10.0);
        }
    }
    egui::containers::Sides::new().height(34.0).show(
        ui,
        |_| {},
        |ui| {
            // правая часть строки идёт справа налево: главная кнопка — с краю
            if ui
                .add(screens::primary("Новый урок").min_size(vec2(0.0, 34.0)))
                .clicked()
            {
                actions.push(Action::Reset);
            }
            if session.report_file.is_some()
                && ui
                    .add(egui::Button::new("Отчёт в браузере").min_size(vec2(0.0, 34.0)))
                    .on_hover_text("Тот же отчёт страницей: распечатать или переслать")
                    .clicked()
            {
                actions.push(Action::Open("/api/report/latest".into()));
            }
        },
    );
}

/// Сводка отчёта, когда она пришла и в ней есть пульт: уровни и пульт в конце урока.
fn stand(summary: Option<&Report>) -> Option<&StandSnapshot> {
    match summary?.summary.as_ref()? {
        Ok(summary) => summary.stand.as_ref(),
        Err(_) => None,
    }
}

/// Вкладки отчёта. Уровней и пульта нет (сводка не пришла или в ней их нет) — одна вкладка,
/// вместо переключателя — заголовок.
fn tabs(ui: &mut Ui, summary: Option<&Report>) -> Tab {
    let id = ui.make_persistent_id("report-tab");
    let mut tab: Tab = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let mut options = vec![(Tab::Steps, "Проверки по шагам")];
    if let Some(stand) = stand(summary) {
        if stand.levels.is_some() {
            options.push((Tab::Levels, "Уровни по метрам"));
        }
        options.push((Tab::Mixer, "Пульт в конце урока"));
    }
    if !options.iter().any(|(t, _)| *t == tab) {
        tab = Tab::Steps;
    }
    if options.len() > 1 {
        ui.horizontal_wrapped(|ui| screens::segmented(ui, &mut tab, &options, true));
    } else {
        ui.label(RichText::new("Проверки по шагам").font(theme::strong(screens::TILE_TITLE)));
    }
    ui.data_mut(|d| d.insert_temp(id, tab));
    tab
}

/// Что на вкладке. Возвращает файл теории, который попросили открыть.
fn tab_content(ui: &mut Ui, tab: Tab, session: &Session, summary: Option<&Report>) -> Option<String> {
    match (tab, stand(summary)) {
        (Tab::Levels, Some(stand)) => {
            if let Some(levels) = &stand.levels {
                levels_table(ui, levels);
            }
            None
        }
        (Tab::Mixer, Some(stand)) => {
            mixer_table(ui, stand);
            None
        }
        _ => step_checks(ui, session),
    }
}

/// Проверки по шагам: шаг, его время, проверки строками.
fn step_checks(ui: &mut Ui, session: &Session) -> Option<String> {
    let mut theory = None;
    for (n, step) in session.steps.iter().enumerate() {
        if n > 0 {
            ui.add_space(12.0);
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(&step.title).font(theme::strong(15.5)));
            ui.label(
                RichText::new(format!("{}–{}", mmss(step.from), mmss(step.to))).color(theme::text_faint()),
            );
        });
        ui.add_space(2.0);
        let mut any = false;
        for check in session.checks_of(&step.id) {
            any = true;
            if let Some(file) = steps::report_row(ui, check) {
                theory = Some(file);
            }
            ui.add_space(2.0);
        }
        if !any {
            ui.label(RichText::new("без проверок").color(theme::text_faint()));
        }
    }
    theory
}

/// Под отчётом: ждём ли уровни и пульт, где они, если окно их не покажет, и где файл отчёта.
fn saved(ui: &mut Ui, session: &Session, summary: Option<&Report>) {
    match summary.and_then(|r| r.summary.as_ref()) {
        // отчёт не записался: сводки не будет
        None if session.report_file.is_none() => {}
        None => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Загружаю уровни и пульт в конце урока…").color(theme::text_dim()));
            });
        }
        Some(Err(_)) => {
            screens::small(
                ui,
                "Уровни по метрам и пульт в конце урока — в отчёте в браузере.",
            );
        }
        Some(Ok(_)) => {}
    }
    if let Some(file) = &session.report_file {
        screens::small(ui, format!("Отчёт и лог сохранены: {file}"));
    }
}

/// Сколько раз ученик трогал пульт: строкой к итогам, когда сводка пришла.
pub fn changes(report: Option<&Report>) -> Option<u32> {
    match report?.summary.as_ref()? {
        Ok(Summary { changes, .. }) => Some(*changes),
        Err(_) => None,
    }
}

/// Невыполненные и с замечанием — по времени, когда решились, как в отчёте.
pub fn failures(session: &Session) -> Vec<&Check> {
    let mut list: Vec<&Check> = session
        .checks
        .iter()
        .filter(|c| matches!(c.status, CheckStatus::Fail | CheckStatus::Warn))
        .collect();
    list.sort_by(|a, b| {
        let at = |c: &Check| c.decided_at.unwrap_or(0.0);
        at(a).total_cmp(&at(b))
    });
    list
}

fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(theme::strong(17.0)));
    ui.add_space(4.0);
}

/// «0:52 ✗ Музыка не громче голоса (−6,5 дБ) Теория»: время — серой плашкой слева.
fn failure_row(ui: &mut Ui, check: &Check) -> Option<String> {
    let mut theory = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        egui::Frame::NONE
            .fill(theme::well())
            .corner_radius(5)
            .inner_margin(Margin::symmetric(5, 1))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(mmss(check.decided_at.unwrap_or(0.0)))
                        .monospace()
                        .size(12.0)
                        .color(theme::text_dim()),
                )
            });
        steps::mark(ui, check.status);
        ui.spacing_mut().item_spacing.x = 4.0;
        let message = ui.label(&check.message);
        message.widget_info(|| {
            WidgetInfo::labeled(
                Role::Label,
                true,
                format!(
                    "Разобрать: {}: {}",
                    check.message,
                    steps::status_word(check.status)
                ),
            )
        });
        if !check.value.is_empty() {
            ui.label(RichText::new(format!("({})", check.value)).color(theme::text_dim()));
        }
        if let Some(file) = &check.theory {
            if ui
                .link(RichText::new("Теория").color(theme::accent()))
                .on_hover_text("Что это и как сделать — откроется здесь же")
                .clicked()
            {
                theory = Some(file.clone());
            }
        }
    });
    theory
}

/// «раз» или «раза» после числа: 1 раз, 2 раза, 5 раз, 22 раза.
fn times(n: u32) -> &'static str {
    match (n % 10, n % 100) {
        (2..=4, 12..=14) => "раз",
        (2..=4, _) => "раза",
        _ => "раз",
    }
}

/// Уровень для таблицы: «−12.5 дБFS»; без сигнала — «—».
fn level_text(row: &LevelRow, db: f64) -> String {
    if row.signal {
        format!("{} дБFS", db_text(db))
    } else {
        "—".into()
    }
}

/// Уровни за урок по метрам: пик, среднее при сигнале, клипы и совет по гейну.
fn levels_table(ui: &mut Ui, levels: &Levels) {
    let rows: Vec<&LevelRow> = levels
        .channels
        .iter()
        .chain(std::iter::once(&levels.master))
        .collect();
    let overloads: Vec<String> = rows
        .iter()
        .filter(|r| r.clips > 0)
        .map(|r| {
            format!(
                "{} — {} {}, пик {} дБFS",
                r.name,
                r.clips,
                times(r.clips),
                db_text(r.peak)
            )
        })
        .collect();
    if !overloads.is_empty() {
        ui.add(
            egui::Label::new(
                RichText::new(format!("Перегруз: {}.", overloads.join("; "))).color(theme::error()),
            )
            .wrap(),
        );
        ui.add_space(6.0);
    }
    egui::Grid::new("report-levels")
        .striped(true)
        .num_columns(5)
        .spacing([18.0, 6.0])
        .show(ui, |ui| {
            for title in ["канал", "пик", "в среднем", "клипов", ""] {
                ui.label(RichText::new(title).color(theme::text_faint()).size(12.5));
            }
            ui.end_row();
            for row in rows {
                let tint = if row.clips > 0 {
                    theme::error()
                } else if row.advice().is_some() {
                    theme::warning()
                } else {
                    theme::text()
                };
                let name = ui.label(&row.name);
                let words = format!(
                    "{}: пик {}, в среднем {}, клипов {}{}",
                    row.name,
                    level_text(row, row.peak),
                    if row.signal {
                        level_text(row, row.avg)
                    } else {
                        "сигнала не было".into()
                    },
                    row.clips,
                    row.advice().map(|a| format!(", {a}")).unwrap_or_default()
                );
                name.widget_info(|| WidgetInfo::labeled(Role::Row, true, words.clone()));
                ui.label(RichText::new(level_text(row, row.peak)).monospace());
                if row.signal {
                    ui.label(RichText::new(level_text(row, row.avg)).monospace());
                } else {
                    ui.label(RichText::new("сигнала не было").color(theme::text_faint()));
                }
                ui.label(if row.clips > 0 {
                    RichText::new(row.clips.to_string()).color(theme::error())
                } else {
                    RichText::new(if row.signal { "—" } else { "" }).color(theme::text_faint())
                });
                match row.advice() {
                    Some(advice) => ui.label(RichText::new(advice).color(tint)),
                    None if row.signal => ui.label(RichText::new("в норме").color(theme::ok())),
                    None => ui.label(""),
                };
                ui.end_row();
            }
        });
}

/// Как оставили пульт: фейдеры, MUTE, HPF, гейн каналов урока, возвраты эффектов, мастер — и
/// сколько раз ученик трогал каждый.
fn mixer_table(ui: &mut Ui, stand: &StandSnapshot) {
    let db = |v: f64| format!("{} дБ", db_text(v));
    let faint = |ui: &mut Ui, text: &str| {
        ui.label(RichText::new(text).color(theme::text_faint()));
    };
    let moves = |ui: &mut Ui, n: u32| {
        if n > 0 {
            ui.label(n.to_string());
        } else {
            ui.label("");
        }
    };
    let mute = |ui: &mut Ui, on: bool| {
        if on {
            ui.label(RichText::new("MUTE").color(theme::error()).size(12.0));
        } else {
            ui.label("");
        }
    };
    egui::Grid::new("report-mixer")
        .striped(true)
        .num_columns(6)
        .spacing([18.0, 6.0])
        .show(ui, |ui| {
            for title in ["канал", "фейдер", "", "HPF", "гейн", "движений"] {
                ui.label(RichText::new(title).color(theme::text_faint()).size(12.5));
            }
            ui.end_row();
            for ch in &stand.channels {
                let name = format!("{} {}", ch.index, ch.name);
                let row = ui.label(&name);
                let hpf = if ch.hpf > 0.0 {
                    format!("{} Гц", ch.hpf.round())
                } else {
                    "—".into()
                };
                let gain = ch.gain.map_or("—".to_string(), db);
                let words = format!(
                    "{name}: фейдер {}{}, HPF {hpf}, гейн {gain}, движений {}",
                    db(ch.fader),
                    if ch.mute { ", MUTE" } else { "" },
                    ch.changes
                );
                row.widget_info(|| WidgetInfo::labeled(Role::Row, true, words.clone()));
                ui.label(RichText::new(db(ch.fader)).monospace());
                mute(ui, ch.mute);
                ui.label(RichText::new(hpf).monospace());
                ui.label(RichText::new(gain).monospace());
                moves(ui, ch.changes);
                ui.end_row();
            }
            for fx in &stand.fx {
                let name = if fx.preset.is_empty() {
                    format!("FX {}", fx.index)
                } else {
                    format!("FX {} · {}", fx.index, fx.preset)
                };
                ui.label(name);
                ui.label(RichText::new(db(fx.fader)).monospace());
                mute(ui, fx.mute);
                faint(ui, "—");
                faint(ui, "—");
                moves(ui, fx.changes);
                ui.end_row();
            }
            ui.label("мастер");
            ui.label(RichText::new(db(stand.master.fader)).monospace());
            ui.label("");
            faint(ui, "—");
            faint(ui, "—");
            moves(ui, stand.master.changes);
            ui.end_row();
        });
}

#[cfg(test)]
mod tests {
    use super::times;

    #[test]
    fn times_agree_with_the_number() {
        for (n, word) in [
            (1, "раз"),
            (2, "раза"),
            (4, "раза"),
            (5, "раз"),
            (11, "раз"),
            (12, "раз"),
            (22, "раза"),
            (101, "раз"),
        ] {
            assert_eq!(times(n), word, "{n}");
        }
    }
}
