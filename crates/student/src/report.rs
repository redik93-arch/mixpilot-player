//! Отчёт об уроке на экране «Урок закончен» — то, что раньше открывалось страницей в браузере:
//! что разобрать (ошибки по времени), проверки по шагам, уровни по метрам и пульт в конце урока.
//!
//! Шаги и проверки окно берёт из хода урока, уровни и пульт — из сводки, которую программа пишет
//! рядом с отчётом (`GET /api/report/summary`). Файл отчёта для печати остаётся: его открывает
//! кнопка «Отчёт в браузере».

use crate::app::Report;
use crate::mirror::db_text;
use crate::model::{Check, CheckStatus, LevelRow, Session, StandSnapshot, Summary};
use crate::steps;
use crate::timeline::mmss;
use egui::{RichText, Role, Ui, WidgetInfo};
use mixpilot_ui::theme;

/// Нарисовать отчёт под итогами урока. Возвращает файл теории, который попросили открыть.
pub fn show(ui: &mut Ui, session: &Session, report: Option<&Report>) -> Option<String> {
    let mut theory = None;
    heading(ui, "Что разобрать");
    let failures = failures(session);
    if failures.is_empty() {
        ui.label(RichText::new("Ошибок нет.").color(theme::ok()));
    }
    for (n, check) in failures.iter().enumerate() {
        if let Some(file) = failure_row(ui, n + 1, check) {
            theory = Some(file);
        }
    }

    for step in &session.steps {
        ui.add_space(14.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(&step.title).font(theme::strong(16.0)));
            ui.label(
                RichText::new(format!("{}–{}", mmss(step.from), mmss(step.to))).color(theme::text_faint()),
            );
        });
        ui.add_space(4.0);
        let mut any = false;
        for check in session.checks_of(&step.id) {
            any = true;
            if let Some(file) = steps::check_row(ui, check) {
                theory = Some(file);
            }
            ui.add_space(4.0);
        }
        if !any {
            ui.label(RichText::new("без проверок").color(theme::text_faint()));
        }
    }

    match report.and_then(|r| r.summary.as_ref()) {
        // отчёт не записался: сводки не будет
        None if session.report_file.is_none() => {}
        None => {
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Загружаю уровни и пульт в конце урока…").color(theme::text_dim()));
            });
        }
        Some(Err(_)) => {
            ui.add_space(14.0);
            ui.add(
                egui::Label::new(
                    RichText::new("Уровни по метрам и пульт в конце урока — в отчёте в браузере.")
                        .color(theme::text_faint()),
                )
                .wrap(),
            );
        }
        Some(Ok(summary)) => {
            if let Some(stand) = &summary.stand {
                if let Some(levels) = &stand.levels {
                    ui.add_space(18.0);
                    levels_table(ui, levels);
                }
                ui.add_space(18.0);
                mixer_table(ui, stand);
            }
        }
    }
    theory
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
    ui.label(RichText::new(text).font(theme::strong(18.0)));
    ui.add_space(6.0);
}

/// «1. 0:52 ✗ Музыка не громче голоса (−6,5 дБ) · Теория».
fn failure_row(ui: &mut Ui, n: usize, check: &Check) -> Option<String> {
    let mut theory = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label(RichText::new(format!("{n}.")).color(theme::text_dim()));
        ui.label(
            RichText::new(mmss(check.decided_at.unwrap_or(0.0)))
                .monospace()
                .color(theme::text_dim()),
        );
        steps::mark(ui, check.status);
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
fn levels_table(ui: &mut Ui, levels: &crate::model::Levels) {
    heading(ui, "Уровни по метрам");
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
    heading(ui, "Пульт в конце урока");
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
