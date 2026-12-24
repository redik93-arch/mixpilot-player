//! «Проверить стенд»: программа проверяет пульт, свою программу звука, уроки и папки и шлёт строки
//! по мере проверки, а окно добавляет своё — само окно, задержку до программы и открывается ли
//! видео урока. Как экран проверки у страницы ученика (`SelfCheck.tsx` программы MixPilot), только
//! вместо раздела «Браузер» — раздел «Окно».

use crate::app::{Action, StudentApp};
use crate::link::{CheckEvent, VideoOpener};
use crate::model::{CheckItem, CheckResult, CheckStatus, LessonListItem};
use crate::screens::{self, plural};
use crate::steps;
use egui::{vec2, Label, RichText, Ui};
use mixpilot_ui::os::Os;
use mixpilot_ui::theme;
use serde_json::{json, Value};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

/// Проверок у самого окна: окно, задержка, видео.
pub(crate) const WINDOW_CHECKS: u32 = 3;
/// Раздел проверок окна.
const GROUP: &str = "Окно";
/// Сколько ждать, пока откроется видео урока.
const VIDEO_WAIT: Duration = Duration::from_secs(8);
/// Разделы по порядку, как на странице: остальные — в конце.
const ORDER: [&str; 7] = ["Пульт", "Плеер", "Редактор", "Звук", "Уроки", "Приложение", GROUP];

/// Проверка: идёт или прошла.
#[derive(Debug, Default)]
pub(crate) struct Board {
    /// Экран проверки открыт.
    pub(crate) open: bool,
    /// Проверка идёт: программа ещё не сказала итог или окно не досчитало своё.
    pub(crate) running: bool,
    /// Сколько проверок у программы; пока она не сказала — как обычно.
    pub(crate) total: u32,
    /// Что программа проверяет сейчас.
    pub(crate) stage: String,
    /// Строки программы по мере проверки, а в конце — из её итога.
    pub(crate) live: Vec<CheckItem>,
    /// Строки окна.
    pub(crate) window: Vec<CheckItem>,
    pub(crate) result: Option<CheckResult>,
    /// Проверка у программы не прошла до конца.
    pub(crate) error: Option<String>,
    /// Видео урока проверяется в своём потоке: сюда он кладёт итог.
    pub(crate) video: Option<Arc<Mutex<Option<CheckItem>>>>,
}

impl Board {
    /// Начать заново: строки прошлой проверки уходят.
    pub(crate) fn restart(&mut self) {
        *self = Board {
            open: true,
            running: true,
            total: 12,
            stage: "начинаем…".into(),
            ..Board::default()
        };
    }

    /// Программа прислала ход проверки.
    pub(crate) fn take(&mut self, event: CheckEvent) {
        match event {
            CheckEvent::Total(n) => self.total = n,
            CheckEvent::Stage(stage) => self.stage = stage,
            CheckEvent::Item(item) => self.live.push(item),
            CheckEvent::Done(result) => {
                self.live = result.items.clone();
                self.result = Some(result);
            }
            CheckEvent::Failed(why) => self.error = Some(why),
        }
        self.settle();
    }

    /// Строка окна готова.
    pub(crate) fn add_window(&mut self, item: CheckItem) {
        self.window.retain(|i| i.id != item.id);
        self.window.push(item);
        self.settle();
    }

    /// Видео урока проверилось: забрать итог.
    pub(crate) fn poll_video(&mut self) {
        let ready = self
            .video
            .as_ref()
            .and_then(|slot| slot.lock().ok().and_then(|mut s| s.take()));
        if let Some(item) = ready {
            self.video = None;
            self.add_window(item);
        }
    }

    /// Всё сказано — проверка закончилась.
    fn settle(&mut self) {
        let program = self.result.is_some() || self.error.is_some();
        if program && self.window.len() as u32 >= WINDOW_CHECKS {
            self.running = false;
            self.stage.clear();
        }
    }

    /// Все строки: программы и окна.
    pub(crate) fn items(&self) -> Vec<CheckItem> {
        self.live.iter().chain(self.window.iter()).cloned().collect()
    }

    /// Сколько строк каждого итога: ok, warn, fail, skip.
    fn counts(&self) -> [usize; 4] {
        let mut counts = [0; 4];
        for item in self.live.iter().chain(self.window.iter()) {
            match item.status.as_str() {
                "ok" => counts[0] += 1,
                "warn" => counts[1] += 1,
                "fail" => counts[2] += 1,
                _ => counts[3] += 1,
            }
        }
        counts
    }

    /// Итог словами и его цвет — когда программа досчитала.
    pub(crate) fn verdict(&self) -> Option<(String, egui::Color32)> {
        self.result.as_ref()?;
        let [_, warn, fail, _] = self.counts();
        let fail = fail as u32;
        let warn = warn as u32;
        Some(if fail > 0 {
            (
                format!(
                    "{fail} {} — урок начинать рано",
                    plural(fail, "ошибка", "ошибки", "ошибок")
                ),
                theme::error(),
            )
        } else if warn > 0 {
            (
                format!(
                    "ошибок нет, {warn} {}",
                    plural(warn, "замечание", "замечания", "замечаний")
                ),
                theme::warning(),
            )
        } else {
            ("всё готово".into(), theme::ok())
        })
    }

    /// Итог проверки для обращения «Сообщить о проблеме»: то, что на экране.
    pub(crate) fn for_issue(&self) -> Option<Value> {
        let result = self.result.as_ref()?;
        let [ok, warn, fail, skip] = self.counts();
        Some(json!({
            "at": result.at,
            "ms": result.ms,
            "verdict": self.verdict().map(|(text, _)| text),
            "counts": { "ok": ok, "warn": warn, "fail": fail, "skip": skip },
            "items": serde_json::to_value(self.items()).unwrap_or(Value::Null),
        }))
    }
}

/// Строка проверки окна.
fn item(id: &str, title: &str, status: &str, detail: String, advice: Option<&str>) -> CheckItem {
    CheckItem {
        id: id.into(),
        group: GROUP.into(),
        title: title.into(),
        status: status.into(),
        detail,
        advice: advice.map(str::to_string),
    }
}

/// Само окно: версия и размер.
pub(crate) fn window_item(size: egui::Vec2) -> CheckItem {
    item(
        "window",
        "Окно MixPilot",
        "ok",
        format!(
            "окно ученика {} · {}×{}",
            env!("CARGO_PKG_VERSION"),
            size.x.round(),
            size.y.round()
        ),
        None,
    )
}

/// Задержка до программы: лучший из трёх запросов, мс; `None` — программа не ответила.
pub(crate) fn latency_item(ms: Option<f64>) -> CheckItem {
    match ms {
        None => item(
            "latency",
            "Задержка до программы",
            "fail",
            "программа не отвечает".into(),
            None,
        ),
        Some(ms) if ms < 50.0 => item(
            "latency",
            "Задержка до программы",
            "ok",
            format!("{ms:.0} мс"),
            None,
        ),
        Some(ms) => item(
            "latency",
            "Задержка до программы",
            "warn",
            format!("{ms:.0} мс"),
            Some("Больше 50 мс — окно лучше открывать на том же компьютере, где программа"),
        ),
    }
}

/// Открывается ли видео урока: первого урока без ошибок. Проверка идёт в своём
/// потоке, итог — в возвращённой ячейке; `wake` будит окно, когда он готов.
pub(crate) fn check_video(
    lessons: &[LessonListItem],
    opener: VideoOpener,
    wake: impl Fn() + Send + 'static,
) -> Arc<Mutex<Option<CheckItem>>> {
    const TITLE: &str = "Видео урока в окне";
    let Some(lesson) = lessons.iter().find(|l| l.error.is_none()) else {
        let skip = item(
            "video",
            TITLE,
            "skip",
            "уроков с видео нет — проверять нечего".into(),
            None,
        );
        return Arc::new(Mutex::new(Some(skip)));
    };
    let slot = Arc::new(Mutex::new(None));
    let out = slot.clone();
    let path = format!("/media/{}/video", lesson.id);
    let title = lesson.title.clone();
    std::thread::spawn(move || {
        let (tell, heard) = mpsc::channel();
        std::thread::spawn(move || {
            let opened = opener(&path).and_then(|mut source| {
                let (w, h) = source.size();
                let duration = source.duration();
                match source.next()? {
                    Some(_) => Ok((w, h, duration)),
                    None => Err("в видео нет ни одного кадра".to_string()),
                }
            });
            let _ = tell.send(opened);
        });
        let result = match heard.recv_timeout(VIDEO_WAIT) {
            Ok(Ok((w, h, duration))) => {
                let length = duration.map(|d| format!(", {} с", d.round())).unwrap_or_default();
                item("video", TITLE, "ok", format!("{title}: {w}×{h}{length}"), None)
            }
            Ok(Err(why)) => item(
                "video",
                TITLE,
                "fail",
                format!("окно не открыло видео ({why})"),
                Some(match Os::HERE {
                    Os::MacOs => "Нет записей урока на диске — скачай их",
                    _ => {
                        "Видео урока расшифровывает Windows. Нет записей урока на диске — скачай их; в выпусках \
                         Windows N нужен ещё «Пакет компонентов мультимедиа» (Media Feature Pack)"
                    }
                }),
            ),
            Err(_) => item("video", TITLE, "fail", "видео не открылось за 8 с".into(), None),
        };
        if let Ok(mut cell) = out.lock() {
            *cell = Some(result);
        }
        wake();
    });
    slot
}

/// Слово итога строки.
fn label(status: &str) -> &'static str {
    match status {
        "ok" => "ок",
        "warn" => "внимание",
        "fail" => "ошибка",
        _ => "пропущено",
    }
}

/// Значок итога строки.
fn mark(status: &str) -> CheckStatus {
    match status {
        "ok" => CheckStatus::Ok,
        "warn" => CheckStatus::Warn,
        "fail" => CheckStatus::Fail,
        _ => CheckStatus::Skipped,
    }
}

/// «14:05:33» по часам компьютера.
fn clock(iso: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(iso.trim())
        .map(|t| t.with_timezone(&chrono::Local).format("%H:%M:%S").to_string())
        .unwrap_or_default()
}

/// Экран проверки вместо стартового экрана: сверху «← Назад», название и кнопки, под ними итог
/// плашкой, потом «Исправить» — ошибки и замечания с советами — и «В порядке» сеткой в три
/// колонки.
pub(crate) fn screen(app: &StudentApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    let check = &app.check;
    // дома проверяется компьютер, со стендом — весь стенд
    let stand = app
        .status
        .as_ref()
        .is_some_and(|s| s.mode.as_deref() == Some("stand"));
    let title = if stand {
        "Проверка стенда"
    } else {
        "Проверка компьютера"
    };
    let items = check.items();
    let total = check.total + WINDOW_CHECKS;
    let note = match &check.result {
        _ if check.running => {
            let stage = if check.stage.is_empty() {
                "проверяем…"
            } else {
                check.stage.as_str()
            };
            format!("{stage} · {} из {total}", items.len())
        }
        Some(result) => {
            format!("проверено за {:.1} с · {}", result.ms / 1000.0, clock(&result.at)).replace('.', ",")
        }
        None => String::new(),
    };
    screens::page(ui, |ui| {
        let mut back = false;
        egui::containers::Sides::new()
            .height(36.0)
            .shrink_left()
            .truncate()
            .show(
                ui,
                |ui| {
                    ui.spacing_mut().interact_size.y = 30.0;
                    back = ui.button("← Назад").clicked();
                    ui.add_space(6.0);
                    ui.add(
                        Label::new(RichText::new(title).font(theme::heavy(screens::SCREEN_TITLE)))
                            .selectable(false),
                    );
                    ui.add_space(6.0);
                    ui.add(Label::new(RichText::new(&note).color(theme::text_dim())).truncate());
                },
                |ui| {
                    // справа налево: главная кнопка — с края
                    ui.spacing_mut().interact_size.y = 30.0;
                    ui.spacing_mut().button_padding = vec2(14.0, 5.0);
                    if ui
                        .add_enabled(
                            !check.running && app.connected,
                            screens::primary("Проверить ещё раз"),
                        )
                        .clicked()
                    {
                        actions.push(Action::RepeatCheck);
                    }
                    // что-то не так — обращение сразу с итогом этой проверки
                    let report = ui.button("Сообщить о проблеме").on_hover_text(
                        "написать о сбое: текст, журнал работы, логи и итог этой проверки уйдут в MChat",
                    );
                    report.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::Button,
                            true,
                            "Сообщить о проблеме с итогом проверки",
                        )
                    });
                    if report.clicked() {
                        actions.push(Action::OpenIssue(check.for_issue()));
                    }
                },
            );
        if back {
            actions.push(Action::CloseCheck);
        }
        ui.add_space(12.0);
        if check.running {
            let percent = (items.len() as u32 * 100 / total.max(1)).min(95);
            ui.add(egui::ProgressBar::new(percent as f32 / 100.0).desired_height(8.0));
            ui.add_space(12.0);
        }
        if let Some(error) = &check.error {
            screens::notice(ui, theme::error(), |ui| {
                ui.add(Label::new(RichText::new(error).color(theme::error())).wrap());
            });
            ui.add_space(12.0);
        }
        if let Some((text, color)) = check.verdict() {
            let status = if color == theme::error() {
                CheckStatus::Fail
            } else if color == theme::warning() {
                CheckStatus::Warn
            } else {
                CheckStatus::Ok
            };
            let tail = match status {
                CheckStatus::Fail => " — сначала исправь то, что ниже",
                CheckStatus::Warn => " — посмотри, что ниже",
                _ => " — можно начинать урок",
            };
            screens::notice(ui, color, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    steps::mark(ui, status);
                    ui.add_space(8.0);
                    ui.label(RichText::new(&text).font(theme::strong(15.0)));
                    ui.label(RichText::new(tail).color(theme::text_dim()));
                });
            });
            ui.add_space(14.0);
        }
        let ordered = ordered(&items);
        // сначала ошибки, потом замечания
        let mut fix: Vec<&CheckItem> = ordered
            .iter()
            .copied()
            .filter(|i| matches!(i.status.as_str(), "fail" | "warn"))
            .collect();
        fix.sort_by_key(|i| i.status != "fail");
        let fine: Vec<&CheckItem> = ordered
            .iter()
            .copied()
            .filter(|i| !matches!(i.status.as_str(), "fail" | "warn"))
            .collect();
        if !fix.is_empty() {
            screens::tile(ui, "Исправить", |ui| {
                ui.add_space(6.0);
                let name = (ui.available_width() * 0.22).clamp(150.0, 220.0);
                for (n, item) in fix.iter().enumerate() {
                    if n > 0 {
                        ui.add_space(6.0);
                        let y = ui.cursor().top();
                        ui.painter().hline(
                            ui.max_rect().x_range(),
                            y,
                            egui::Stroke::new(1.0, theme::border()),
                        );
                        ui.add_space(7.0);
                    }
                    if fix_row(ui, item, name) {
                        actions.push(Action::MediaDialog(true));
                    }
                }
            });
        }
        if !fine.is_empty() {
            let ok = fine.iter().filter(|i| i.status == "ok").count() as u32;
            screens::tile(ui, "", |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("В порядке").font(theme::strong(screens::TILE_TITLE)));
                    screens::small(
                        ui,
                        format!("{ok} {}", plural(ok, "проверка", "проверки", "проверок")),
                    );
                });
                ui.add_space(6.0);
                grid(ui, &fine);
            });
        }
    });
}

/// Строки по разделам, как на странице: пульт, плеер, звук, уроки, приложение, окно.
fn ordered(items: &[CheckItem]) -> Vec<&CheckItem> {
    let mut list: Vec<&CheckItem> = items.iter().collect();
    // сортировка устойчивая: внутри раздела строки идут, как пришли
    list.sort_by_key(|i| ORDER.iter().position(|o| *o == i.group).unwrap_or(ORDER.len()));
    list
}

/// Строка «Исправить»: значок, что проверили, подробности и совет; у записей уроков справа —
/// «Скачать записи уроков». `true` — эту кнопку нажали.
fn fix_row(ui: &mut Ui, item: &CheckItem, name: f32) -> bool {
    let mut download = false;
    egui::containers::Sides::new().shrink_left().wrap().show(
        ui,
        |ui| {
            let response = ui
                .horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    steps::mark(ui, mark(&item.status));
                    ui.allocate_ui_with_layout(
                        vec2(name, 0.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_width(name);
                            ui.add(Label::new(RichText::new(&item.title).font(theme::strong(13.5))).wrap());
                        },
                    );
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        if !item.detail.is_empty() {
                            ui.add(Label::new(RichText::new(&item.detail).color(theme::text_dim())).wrap());
                        }
                        if let Some(advice) = &item.advice {
                            let color = if item.status == "fail" {
                                theme::error()
                            } else {
                                theme::warning()
                            };
                            ui.add(Label::new(RichText::new(format!("→ {advice}")).color(color)).wrap());
                        }
                    });
                })
                .response;
            response.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::Role::Label,
                    true,
                    format!("{}: {} — {}", item.title, label(&item.status), item.detail),
                )
            });
        },
        |ui| {
            if item.id == "media"
                && ui
                    .add(screens::primary("Скачать записи уроков").min_size(vec2(0.0, 30.0)))
                    .clicked()
            {
                download = true;
            }
        },
    );
    download
}

/// «В порядке» сеткой: три колонки в широком окне, две или одна — в узком.
fn grid(ui: &mut Ui, items: &[&CheckItem]) {
    let gap = 10.0;
    let width = ui.available_width();
    let columns = if width >= 860.0 {
        3
    } else if width >= 520.0 {
        2
    } else {
        1
    };
    let cell = ((width - gap * (columns - 1) as f32) / columns as f32).floor();
    for row in items.chunks(columns) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for item in row {
                cell_tile(ui, item, cell);
            }
        });
        ui.add_space(gap - ui.spacing().item_spacing.y);
    }
}

/// Клетка сетки «В порядке»: значок, название, подробности мелко.
fn cell_tile(ui: &mut Ui, item: &CheckItem, width: f32) {
    let response = egui::Frame::NONE
        .fill(theme::window())
        .corner_radius(theme::RADIUS)
        .inner_margin(egui::Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_width(width - 24.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                steps::mark(ui, mark(&item.status));
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.add(Label::new(RichText::new(&item.title).font(theme::strong(13.5))).wrap());
                    if !item.detail.is_empty() {
                        screens::small(ui, item.detail.as_str());
                    }
                    if let Some(advice) = &item.advice {
                        screens::small(ui, format!("→ {advice}"));
                    }
                });
            });
        })
        .response;
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Label,
            true,
            format!("{}: {} — {}", item.title, label(&item.status), item.detail),
        )
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(id: &str, status: &str) -> CheckItem {
        CheckItem {
            id: id.into(),
            group: "Пульт".into(),
            title: id.into(),
            status: status.into(),
            ..CheckItem::default()
        }
    }

    #[test]
    fn the_check_ends_when_the_program_and_the_window_are_done() {
        let mut board = Board::default();
        board.restart();
        board.take(CheckEvent::Total(10));
        board.take(CheckEvent::Item(line("mixer", "ok")));
        board.add_window(latency_item(Some(3.0)));
        board.add_window(window_item(egui::vec2(1280.0, 760.0)));
        assert!(board.running);
        board.take(CheckEvent::Done(CheckResult {
            at: "2026-12-07T10:00:00Z".into(),
            ms: 1500.0,
            items: vec![line("mixer", "ok"), line("sound", "warn")],
        }));
        assert!(board.running, "видео окна ещё не проверено");
        board.add_window(latency_item(Some(5.0)));
        assert!(board.running, "та же строка дважды — не новая проверка");
        board.add_window(item("video", "Видео", "skip", String::new(), None));
        assert!(!board.running);
        assert_eq!(board.verdict().unwrap().0, "ошибок нет, 1 замечание");
        assert_eq!(board.items().len(), 5);
        let issue = board.for_issue().unwrap();
        assert_eq!(issue["counts"]["warn"], 1);
        assert_eq!(issue["counts"]["skip"], 1);
        assert_eq!(issue["items"].as_array().unwrap().len(), 5);
    }

    #[test]
    fn latency_in_words() {
        assert_eq!(latency_item(Some(3.4)).detail, "3 мс");
        assert_eq!(latency_item(Some(80.0)).status, "warn");
        assert_eq!(latency_item(None).status, "fail");
    }
}
