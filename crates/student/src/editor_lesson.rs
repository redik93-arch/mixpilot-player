//! Урок курса «Звукоредактор» в REAPER, как `EditorLesson.tsx` страницы ученика. Ученик работает
//! в REAPER, а здесь — текущий шаг: экскурсия и задание, живые галочки по снимкам инспектора,
//! кнопки «Проверить» (снимок, рендер, измерение), «Подсказка», «Показать решение» и «Дальше»,
//! результат рядом с эталоном (таблица и прослушивание), раздел преподавателя; рядом — лента
//! проекта. В конце урока — тест, итог по шагам и отчёт.

use crate::app::{Action, StudentApp};
use crate::course::{EditorCheck, EditorLesson, EditorSession, Measure, ProjectState, Quiz, Target};
use crate::editor::{toggle, Reference, Teacher};
use crate::link::EditorCall;
use crate::listen::Clip;
use crate::model::{CheckStatus, Status};
use crate::ribbon::{self, mmss};
use crate::screens::{muted, primary, small, tinted};
use crate::{account, screens, slides, steps};
use egui::text::LayoutJob;
use egui::{vec2, Color32, FontId, Label, Margin, Rect, RichText, Sense, Stroke, TextFormat, Ui};
use mixpilot_ui::{markdown, theme};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Что окно помнит об уроке сверх того, что говорит программа.
#[derive(Debug, Default)]
pub(crate) struct Desk {
    /// Урок и шаг, к которым относится всё ниже: другой шаг — экскурсия с первой картинки, тест
    /// закрыт, заметка убрана.
    lesson: String,
    step: String,
    pub(crate) slide: usize,
    /// Мини-тест шага открыт: его открывает «Дальше».
    pub(crate) quiz_open: bool,
    /// Выбранные ответы: тест шага — по его id, тест после урока — по пустой строке.
    pub(crate) picks: HashMap<String, Vec<Option<usize>>>,
    /// Заметка под проверками: «подсказок больше нет», ответ «Показать решение».
    pub(crate) note: Option<String>,
    /// Какой путь скопирован и когда: «скопировано» видно две секунды.
    pub(crate) copied: Option<(&'static str, Instant)>,
    /// Призрак эталона на ленте выключен.
    pub(crate) hide_reference: bool,
    /// Лента проекта свёрнута.
    pub(crate) ribbon_closed: bool,
    /// «Дальше» с невыполненными проверками: окно спрашивает, идти ли.
    pub(crate) confirm_next: bool,
}

impl Desk {
    /// Урок или шаг сменился. Возвращает, сменился ли урок.
    fn follow(&mut self, session: &EditorSession) -> bool {
        let step = session.step().map(|s| s.id.clone()).unwrap_or_default();
        let new_lesson = self.lesson != session.lesson_id;
        if new_lesson {
            *self = Desk {
                lesson: session.lesson_id.clone(),
                hide_reference: self.hide_reference,
                ribbon_closed: self.ribbon_closed,
                ..Desk::default()
            };
        }
        if self.step != step {
            self.step = step;
            self.slide = 0;
            self.quiz_open = false;
            self.note = None;
        }
        new_lesson
    }
}

/// Урок, к которому относится ход урока: программа шлёт урок отдельно от хода.
fn lesson_of(app: &StudentApp, session: &EditorSession) -> Option<EditorLesson> {
    app.editor_lesson
        .as_ref()
        .filter(|l| l.id == session.lesson_id)
        .cloned()
}

/// «Дальше»: в «Практике» и на «Экзамене» с красными проверками окно сначала спрашивает; у шага
/// есть мини-тест — сначала он; потом следующий шаг (или конец урока).
/// Возвращает кнопку, которую нажать у программы.
pub(crate) fn advance(app: &mut StudentApp, confirmed: bool) -> Option<EditorCall> {
    let session = app.session.as_ref().and_then(|s| s.editor.as_deref())?;
    let step = session.step()?;
    let ask = !confirmed && !session.learn() && session.hard_red(&step.id);
    let quiz = step.quiz.as_ref().is_some_and(|q| !q.answered);
    app.desk.confirm_next = ask;
    if ask {
        return None;
    }
    if quiz {
        app.desk.quiz_open = true;
        return None;
    }
    Some(EditorCall::Next {
        force: false,
        pin: None,
    })
}

// --- оформление

/// Карточка: фон панели, рамка, скруглённые углы.
fn card(ui: &mut Ui, fill: Color32, edge: Color32, add: impl FnOnce(&mut Ui)) {
    // белая карточка на «земле» — плитка с тенью и без рамки, цветная — плашка с каймой
    let frame = if fill == theme::panel() {
        theme::tile_frame()
    } else {
        theme::notice_frame(fill, edge)
    };
    frame
        .corner_radius(theme::RADIUS_CARD)
        .inner_margin(Margin::symmetric(16, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

/// Сообщение с цветной полосой слева.
fn callout(ui: &mut Ui, fill: Color32, edge: Color32, add: impl FnOnce(&mut Ui)) {
    let response = egui::Frame::NONE
        .fill(fill)
        .corner_radius(8.0)
        .inner_margin(Margin {
            left: 16,
            right: 14,
            top: 10,
            bottom: 10,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        })
        .response;
    let bar = Rect::from_min_size(response.rect.min, vec2(4.0, response.rect.height()));
    ui.painter().rect_filled(
        bar,
        egui::CornerRadius {
            nw: 8,
            sw: 8,
            ne: 0,
            se: 0,
        },
        edge,
    );
}

/// Плашка над шагом: инспектор молчит, открыт чужой проект.
fn banner(ui: &mut Ui, fill: Color32, edge: Color32, add: impl FnOnce(&mut Ui)) {
    theme::notice_frame(fill, edge)
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(add);
        });
}

/// Число по-русски: запятая и длинный минус.
fn num(v: f64, digits: usize) -> String {
    format!("{v:.digits$}").replace('-', "−").replace('.', ",")
}

fn fmt_db(v: f64, unit: &str) -> String {
    if v < -150.0 {
        "−∞".into()
    } else {
        format!("{}{} {unit}", if v > 0.0 { "+" } else { "" }, num(v, 1))
    }
}

fn fmt_sec(v: f64) -> String {
    if v.abs() < 1.0 {
        format!("{} мс", (v * 1000.0).round())
    } else {
        format!("{} с", num(v, 2))
    }
}

/// Сколько минут на уроке: «45 с», «12 мин 5 с», «3 мин».
fn minutes(seconds: f64) -> String {
    let s = seconds.round() as u64;
    if s < 60 {
        format!("{s} с")
    } else if s.is_multiple_of(60) {
        format!("{} мин", s / 60)
    } else {
        format!("{} мин {} с", s / 60, s % 60)
    }
}

/// Строка таблицы результата: что, как показать, цель.
struct Row {
    title: &'static str,
    value: fn(&Measure) -> Option<f64>,
    fmt: fn(f64) -> String,
    target: Option<fn(&Target) -> Option<f64>>,
    /// Есть и в короткой таблице в конце урока.
    compact: bool,
}

const ROWS: [Row; 10] = [
    Row {
        title: "Громкость",
        value: |m| m.lufs,
        fmt: |v| fmt_db(v, "LUFS"),
        target: Some(|t| t.lufs),
        compact: true,
    },
    Row {
        title: "Истинный пик",
        value: |m| m.true_peak,
        fmt: |v| fmt_db(v, "dBTP"),
        target: Some(|t| t.true_peak),
        compact: true,
    },
    Row {
        title: "Пик по отсчётам",
        value: |m| m.peak,
        fmt: |v| fmt_db(v, "дБFS"),
        target: None,
        compact: false,
    },
    Row {
        title: "Клипов",
        value: |m| m.clips,
        fmt: |v| format!("{}", v.round()),
        target: None,
        compact: false,
    },
    Row {
        title: "Щелчков на стыках",
        value: |m| m.clicks,
        fmt: |v| format!("{}", v.round()),
        target: None,
        compact: false,
    },
    Row {
        title: "Тишина в начале",
        value: |m| m.leading_silence,
        fmt: fmt_sec,
        target: None,
        compact: true,
    },
    Row {
        title: "Тишина в конце",
        value: |m| m.trailing_silence,
        fmt: fmt_sec,
        target: None,
        compact: true,
    },
    Row {
        title: "Длительность",
        value: |m| m.duration,
        fmt: fmt_sec,
        target: None,
        compact: true,
    },
    Row {
        title: "Уровень фона",
        value: |m| m.noise_floor,
        fmt: |v| fmt_db(v, "дБFS"),
        target: None,
        compact: false,
    },
    Row {
        title: "Диапазон громкости",
        value: |m| m.lra,
        fmt: |v| format!("{} LU", num(v, 1)),
        target: None,
        compact: false,
    },
];

// --- экран урока

/// Урок идёт: шаг слева, лента проекта справа (в узком окне — под шагом).
pub(crate) fn screen(
    app: &mut StudentApp,
    ui: &mut Ui,
    status: &Status,
    session: &EditorSession,
    actions: &mut Vec<Action>,
) {
    if app.desk.follow(session) {
        app.pictures.clear();
        app.listen.reset();
    }
    let lesson = lesson_of(app, session);
    let ribbon = lesson.as_ref().is_none_or(EditorLesson::ribbon);
    let project = app.project.clone();
    egui::ScrollArea::vertical()
        .id_salt("editor-lesson")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let room = ui.available_width();
            let width = (room - 32.0).min(if ribbon { 1400.0 } else { 1560.0 }).max(300.0);
            let margin = ((room - width) / 2.0).max(16.0);
            let side_by_side = ribbon && room >= 1100.0;
            ui.add_space(14.0);
            ui.horizontal_top(|ui| {
                ui.add_space(margin);
                if side_by_side {
                    let left = (width * 0.5).clamp(420.0, 620.0);
                    ui.vertical(|ui| {
                        ui.set_width(left);
                        column(app, ui, status, session, lesson.as_ref(), false, actions);
                    });
                    ui.add_space(16.0);
                    ui.vertical(|ui| {
                        ui.set_width(width - left - 16.0);
                        side(app, ui, session, lesson.as_ref(), project.as_ref(), actions);
                    });
                } else {
                    ui.vertical(|ui| {
                        ui.set_width(width);
                        column(app, ui, status, session, lesson.as_ref(), !ribbon, actions);
                        ui.add_space(12.0);
                        if ribbon {
                            side(app, ui, session, lesson.as_ref(), project.as_ref(), actions);
                        } else {
                            paths(app, ui, session, lesson.as_ref());
                        }
                    });
                }
            });
            ui.add_space(24.0);
        });
}

/// Колонка задания: шаги, плашки, карточка шага, проверки, кнопки, подсказки, тест, результат,
/// преподаватель.
fn column(
    app: &mut StudentApp,
    ui: &mut Ui,
    status: &Status,
    session: &EditorSession,
    lesson: Option<&EditorLesson>,
    wide: bool,
    actions: &mut Vec<Action>,
) {
    let Some(step) = session.step() else {
        card(ui, theme::panel(), theme::border(), |ui| {
            ui.label(RichText::new("Урок без шагов").font(theme::strong(22.0)));
        });
        return;
    };
    let idx = session.active_step;
    let checks: Vec<&EditorCheck> = session.checks_of(&step.id).collect();
    let needs_render = checks.iter().any(|c| c.on_result());
    let last = session.last_step();
    let alive = session.project.alive;
    let foreign = session.foreign();
    let exam = session.exam();
    let hard_red = session.hard_red(&step.id);
    let working = app.editor.working.clone();
    let busy = working.is_some();
    let checking = session.checking || working == Some(EditorCall::Check);

    step_pills(ui, session);
    ui.add_space(12.0);

    if !alive {
        banner(ui, theme::bad_fill(), theme::bad_edge(), |ui| {
            ui.label(RichText::new("Инспектор проекта молчит.").strong());
            ui.label(
                "Снимков из REAPER нет — галочки не обновляются. Проверь, что REAPER открыт; если \
                 инспектор не стартовал — Actions → «MixPilot_Inspector».",
            );
        });
        ui.add_space(12.0);
    } else if foreign {
        banner(ui, theme::warn_fill(), theme::warn_edge(), |ui| {
            ui.label(RichText::new("В REAPER открыт другой проект").strong());
            ui.label(format!(
                "(«{}»). Галочки считаются по твоему проекту — вернись на его вкладку.",
                session.project.open_name
            ));
            if ui.add_enabled(!busy, egui::Button::new("Мой проект")).clicked() {
                actions.push(Action::Editor(EditorCall::Back));
            }
        });
        ui.add_space(12.0);
    }
    let open_yourself =
        !session.last_message.is_empty() && session.last_message.contains("Открой проект сам");
    if open_yourself && !session.checking {
        banner(ui, theme::warn_fill(), theme::warn_edge(), |ui| {
            ui.label(&session.last_message);
        });
        ui.add_space(12.0);
    }

    // шаг: задание, экскурсия, теория, скринкаст
    card(ui, theme::panel(), theme::border(), |ui| {
        let mut head = format!(
            "Шаг {} из {} · {}",
            idx + 1,
            session.steps.len(),
            session.regime_title()
        );
        if step.attempts > 0 {
            head.push_str(&format!(" · проверок {}", step.attempts));
        }
        if let Some(module) = lesson.map(|l| &l.module).filter(|m| !m.is_empty()) {
            head.push_str(&format!(" · {module}"));
        }
        small(ui, head);
        ui.add_space(4.0);
        ui.label(RichText::new(&step.title).font(theme::strong(22.0)));
        ui.add_space(8.0);
        if !step.slides.is_empty() {
            if let Some(slide) = slides::show(
                ui,
                &mut app.pictures,
                &session.lesson_id,
                &step.slides,
                app.desk.slide,
                wide,
            ) {
                app.desk.slide = slide;
            }
            ui.add_space(8.0);
        }
        if !step.text.is_empty() {
            markdown::show(ui, &step.text);
            ui.add_space(6.0);
        }
        let description = lesson
            .map(|l| l.description.as_str())
            .filter(|d| !d.is_empty() && idx == 0);
        if (step.theory.is_some() && !exam) || description.is_some() {
            ui.horizontal_wrapped(|ui| {
                if let Some(theory) = step.theory.as_ref().filter(|_| !exam) {
                    if ui.link("Теория к шагу").clicked() {
                        actions.push(Action::Theory(theory.clone()));
                    }
                }
                if let Some(description) = description {
                    muted(ui, description);
                }
            });
        }
        if let Some(url) = lesson.and_then(|l| l.screencast.as_ref()) {
            ui.add_space(6.0);
            let fragment = lesson
                .and_then(|l| l.steps.iter().find(|s| s.id == step.id))
                .and_then(|s| s.screencast)
                .or(step.screencast);
            let (text, address) = match fragment {
                Some(f) => (
                    format!("▶ фрагмент шага {}–{}", mmss(f.from), mmss(f.to)),
                    format!("{url}#t={},{}", f.from, f.to),
                ),
                None => ("▶ скринкаст с начала".to_string(), url.clone()),
            };
            if ui
                .button(text)
                .on_hover_text("скринкаст урока откроется в браузере")
                .clicked()
            {
                actions.push(Action::Open(address));
            }
        }
    });
    ui.add_space(12.0);

    // проверки шага
    checks_list(ui, &checks, exam, actions);
    ui.add_space(12.0);

    if !session.last_message.is_empty() && !open_yourself {
        let text = &session.last_message;
        let (fill, edge) = if ["Всё выполнено", "Шаг выполнен", "На этом шаге нечего"]
            .iter()
            .any(|p| text.starts_with(p))
        {
            (theme::ok_fill(), theme::ok())
        } else if text.starts_with("Пока не всё") {
            (theme::bad_fill(), theme::error())
        } else {
            (theme::warn_fill(), theme::warning())
        };
        callout(ui, fill, edge, |ui| {
            ui.label(text);
        });
        ui.add_space(12.0);
    }
    if let Some(note) = app.desk.note.clone() {
        callout(ui, theme::warn_fill(), theme::warning(), |ui| {
            ui.horizontal_top(|ui| {
                let width = ui.available_width() - 70.0;
                ui.vertical(|ui| {
                    ui.set_width(width.max(100.0));
                    ui.label(note);
                });
                if ui.link("закрыть").clicked() {
                    app.desk.note = None;
                }
            });
        });
        ui.add_space(12.0);
    }

    // кнопки шага
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        let text = if checking {
            if needs_render {
                "Рендерим и измеряем…"
            } else {
                "Проверяем…"
            }
        } else {
            "Проверить"
        };
        let hint = if needs_render {
            "снимок проекта, рендер в твою папку и измерение файла"
        } else {
            "свежий снимок проекта и вердикты по всем проверкам шага"
        };
        if ui
            .add_enabled(
                !busy && !session.checking && alive && !foreign,
                primary(text).min_size(vec2(120.0, 32.0)),
            )
            .on_hover_text(hint)
            .clicked()
        {
            actions.push(Action::Editor(EditorCall::Check));
        }
        if !exam {
            let left = step.hints_left();
            let text = if left > 0 {
                format!("Подсказка ({left})")
            } else {
                "Подсказка".into()
            };
            if ui
                .add_enabled(
                    !busy && !session.checking,
                    egui::Button::new(text).min_size(vec2(0.0, 32.0)),
                )
                .on_hover_text("следующая подсказка; когда они кончатся — теория")
                .clicked()
            {
                actions.push(Action::Editor(EditorCall::Hint));
            }
        }
        if lesson.is_some_and(|l| l.reference.rpp) && !exam {
            let hint = if session.can_show_solution {
                "открыть эталон преподавателя во вкладке REAPER рядом".to_string()
            } else {
                format!(
                    "после {} неудачных проверок (пока {})",
                    lesson.map_or(0, |l| l.solution_after),
                    step.failures
                )
            };
            if ui
                .add_enabled(
                    !busy && !session.checking && session.can_show_solution,
                    egui::Button::new("Показать решение").min_size(vec2(0.0, 32.0)),
                )
                .on_hover_text(&hint)
                .on_disabled_hover_text(&hint)
                .clicked()
            {
                actions.push(Action::Editor(EditorCall::Solution {
                    force: false,
                    pin: None,
                }));
            }
        }
        if session.solution_shown
            && session.project.file.is_some()
            && ui
                .add_enabled(!busy, egui::Button::new("Мой проект").min_size(vec2(0.0, 32.0)))
                .on_hover_text("вернуться на вкладку своего проекта")
                .clicked()
        {
            actions.push(Action::Editor(EditorCall::Back));
        }
        let text = if last {
            "Закончить урок ✓"
        } else {
            "Дальше →"
        };
        let button = if session.can_advance && !hard_red {
            primary(text)
        } else {
            egui::Button::new(text)
        };
        let hint = if !session.can_advance {
            "в режиме «Обучение» сначала жёсткие проверки шага должны стать зелёными"
        } else if hard_red {
            "есть невыполненные проверки — в этом режиме можно идти дальше, они пойдут в разбор"
        } else {
            "следующий шаг"
        };
        if ui
            .add_enabled(
                !busy && !session.checking && session.can_advance,
                button.min_size(vec2(0.0, 32.0)),
            )
            .on_hover_text(hint)
            .on_disabled_hover_text(hint)
            .clicked()
        {
            actions.push(Action::Advance(false));
        }
    });
    if let Some(error) = app.editor.error.clone() {
        ui.add_space(6.0);
        if tinted(ui, format!("{error} (закрыть)"), theme::error())
            .interact(Sense::click())
            .on_hover_text("Щёлкните, чтобы закрыть")
            .clicked()
        {
            app.editor.error = None;
        }
    }

    if !step.hints_shown.is_empty() {
        ui.add_space(12.0);
        egui::Frame::NONE
            .fill(theme::info_fill())
            .stroke(Stroke::new(1.0, theme::border()))
            .corner_radius(8.0)
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("Подсказки").strong());
                for (k, hint) in step.hints_shown.iter().enumerate() {
                    ui.horizontal_top(|ui| {
                        ui.label(RichText::new(format!("{}.", k + 1)).color(theme::text_dim()));
                        ui.vertical(|ui| {
                            markdown::show(ui, hint);
                        });
                    });
                }
            });
    }

    // мини-тест шага: по «Дальше»; после ответа — разбор и «Дальше» в его карточке
    if let Some(quiz) = step.quiz.as_ref().filter(|q| app.desk.quiz_open || q.answered) {
        ui.add_space(12.0);
        let title = if quiz.answered {
            format!("Мини-тест: {} из {}", quiz.correct, quiz.total)
        } else {
            "Мини-тест по шагу".into()
        };
        let intro = (!quiz.answered).then_some("Ответь — потом «Дальше». Разбор после ответа.");
        let picks = app.desk.picks.entry(step.id.clone()).or_default();
        let answered = quiz_form(
            ui,
            picks,
            quiz,
            &title,
            intro,
            theme::info_fill(),
            theme::info_edge(),
            |ui| {
                let text = if last {
                    "Закончить урок ✓"
                } else {
                    "Дальше →"
                };
                if ui
                    .add_enabled(!busy && !session.checking && session.can_advance, primary(text))
                    .clicked()
                {
                    actions.push(Action::Editor(EditorCall::Next {
                        force: false,
                        pin: None,
                    }));
                }
            },
        );
        if let Some(answers) = answered {
            actions.push(Action::Editor(EditorCall::Quiz {
                step: Some(step.id.clone()),
                answers,
            }));
        }
    }

    if let Some(block) = result_block(app, ui, session, lesson, false) {
        actions.extend(block);
    }

    ui.add_space(12.0);
    teacher(app, ui, status, session, lesson, last, actions);
}

/// Шаги урока строкой: где мы, что зачтено.
fn step_pills(ui: &mut Ui, session: &EditorSession) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for (k, s) in session.steps.iter().enumerate() {
            // поля плашки, кружок с номером, зазор, имя шага, рамка
            let text = ui
                .painter()
                .layout_no_wrap(s.title.clone(), egui::FontId::proportional(12.0), theme::text())
                .size()
                .x;
            wrap_before(ui, 6.0 + 18.0 + 6.0 + text + 10.0 + 4.0);
            let active = s.status == "active";
            let (mark, color, word) = if s.done() {
                if s.passed {
                    (Some(CheckStatus::Ok), theme::ok(), "зачтён")
                } else if s.forced {
                    (
                        Some(CheckStatus::Skipped),
                        theme::warning(),
                        "пропущен преподавателем",
                    )
                } else {
                    (Some(CheckStatus::Fail), theme::error(), "не зачтён")
                }
            } else if active {
                (None, theme::text(), "текущий шаг")
            } else {
                (None, theme::text_dim(), "впереди")
            };
            let edge = if active {
                theme::accent()
            } else if s.done() && s.passed {
                theme::ok_edge()
            } else {
                theme::border()
            };
            let response = egui::Frame::NONE
                .fill(if active { theme::tile() } else { theme::rail() })
                .stroke(Stroke::new(if active { 2.0 } else { 1.0 }, edge))
                .corner_radius(14.0)
                .inner_margin(Margin {
                    left: 6,
                    right: 10,
                    top: 4,
                    bottom: 4,
                })
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let (rect, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                        let fill = if active {
                            theme::accent()
                        } else {
                            theme::field_edge()
                        };
                        ui.painter().circle_filled(rect.center(), 9.0, fill);
                        match mark {
                            Some(mark) => steps::check_mark(ui.painter(), rect.shrink(3.0), mark),
                            None => {
                                ui.painter().text(
                                    rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    (k + 1).to_string(),
                                    theme::strong(11.0),
                                    if active {
                                        theme::on_accent()
                                    } else {
                                        theme::text_dim()
                                    },
                                );
                            }
                        }
                        ui.add(
                            egui::Label::new(RichText::new(&s.title).size(12.0).color(color))
                                .truncate()
                                .selectable(false),
                        );
                    });
                })
                .response;
            response.on_hover_text(format!("шаг {}: {word}", k + 1));
        }
    });
}

/// Проверки шага: значок, что нужно, что есть сейчас, ссылка на теорию.
fn checks_list(ui: &mut Ui, checks: &[&EditorCheck], exam: bool, actions: &mut Vec<Action>) {
    if checks.is_empty() {
        muted(ui, "На этом шаге проверок нет — прочитай и жми «Дальше».");
        return;
    }
    let size = theme::body_size(ui.style());
    for c in checks {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            steps::mark(ui, c.status);
            let theory = c.theory.as_ref().filter(|_| {
                !exam
                    && matches!(
                        c.status,
                        CheckStatus::Fail | CheckStatus::Warn | CheckStatus::Watching
                    )
            });
            let width = ui.available_width() - if theory.is_some() { 64.0 } else { 0.0 };
            ui.vertical(|ui| {
                ui.set_width(width.max(120.0));
                let mut job = LayoutJob::default();
                let plain = |color| TextFormat::simple(FontId::proportional(size), color);
                job.append(&c.message, 0.0, plain(theme::text()));
                if c.soft() {
                    job.append(" · мягкая", 0.0, plain(theme::text_dim()));
                }
                if c.on_result() {
                    job.append(" · по результату", 0.0, plain(theme::text_dim()));
                }
                ui.label(job);
                let small_size = size - 1.0;
                let dim = |color| TextFormat::simple(FontId::proportional(small_size), color);
                let mut job = LayoutJob::default();
                job.append(&c.target, 0.0, dim(theme::text_dim()));
                if !c.value.is_empty() {
                    job.append(" · ", 0.0, dim(theme::text_dim()));
                    job.append(
                        &c.value,
                        0.0,
                        TextFormat::simple(theme::strong(small_size), theme::text()),
                    );
                }
                if !c.detail.is_empty() {
                    job.append(&format!(" · {}", c.detail), 0.0, dim(theme::text_dim()));
                } else if c.on_result() && c.status == CheckStatus::Pending {
                    job.append(" · после «Проверить»", 0.0, dim(theme::text_dim()));
                }
                ui.label(job);
            });
            if let Some(theory) = theory {
                if ui.link("теория").clicked() {
                    actions.push(Action::Theory(theory.clone()));
                }
            }
        });
        ui.add_space(4.0);
    }
}

/// Тест (урока или шага): варианты и «Ответить»; после ответа — счёт, верные ответы, разбор и
/// `footer` (например, «Дальше»). Возвращает ответы, если нажали «Ответить».
#[allow(clippy::too_many_arguments)]
fn quiz_form(
    ui: &mut Ui,
    picks: &mut Vec<Option<usize>>,
    quiz: &Quiz,
    title: &str,
    intro: Option<&str>,
    fill: Color32,
    edge: Color32,
    footer: impl FnOnce(&mut Ui),
) -> Option<Vec<Option<usize>>> {
    if picks.len() != quiz.items.len() {
        *picks = vec![None; quiz.items.len()];
    }
    let mut submitted = None;
    card(ui, fill, edge, |ui| {
        ui.label(RichText::new(title).font(theme::strong(20.0)));
        if let Some(intro) = intro {
            small(ui, intro);
        }
        ui.add_space(6.0);
        for (k, item) in quiz.items.iter().enumerate() {
            ui.add_space(6.0);
            if quiz.answered {
                let correct = item.correct == Some(true);
                ui.horizontal_top(|ui| {
                    steps::mark(
                        ui,
                        if correct {
                            CheckStatus::Ok
                        } else {
                            CheckStatus::Fail
                        },
                    );
                    // в строке со значком текст сам не переносится: длинный вопрос раздвинул бы карточку
                    ui.add(egui::Label::new(RichText::new(format!("{}. {}", k + 1, item.q)).strong()).wrap());
                });
                let chosen = item
                    .chosen
                    .and_then(|c| item.options.get(c))
                    .map_or("без ответа".to_string(), |o| format!("ответ: {o}"));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.label(chosen);
                    if !correct {
                        if let Some(answer) = item.answer.and_then(|a| item.options.get(a)) {
                            ui.label(" · ");
                            ui.label(RichText::new(format!("верно: {answer}")).strong());
                        }
                    }
                });
                if !item.why.is_empty() {
                    small(ui, &item.why);
                }
            } else {
                ui.label(RichText::new(format!("{}. {}", k + 1, item.q)).strong());
                for (j, option) in item.options.iter().enumerate() {
                    if ui.radio(picks[k] == Some(j), option).clicked() {
                        picks[k] = Some(j);
                    }
                }
            }
        }
        ui.add_space(10.0);
        if quiz.answered {
            footer(ui);
        } else {
            let left = picks.iter().filter(|p| p.is_none()).count();
            ui.horizontal(|ui| {
                let hint = if left > 0 {
                    format!("ещё без ответа: {left}")
                } else {
                    "проверить ответы".into()
                };
                if ui
                    .add_enabled(left == 0, primary("Ответить"))
                    .on_hover_text(&hint)
                    .on_disabled_hover_text(&hint)
                    .clicked()
                {
                    submitted = Some(picks.clone());
                }
                if left > 0 {
                    muted(ui, format!("без ответа: {left}"));
                }
            });
        }
    });
    submitted
}

/// Результат ученика рядом с эталоном: таблица измерений и прослушивание. Возвращает, что
/// нажали у плееров.
fn result_block(
    app: &StudentApp,
    ui: &mut Ui,
    session: &EditorSession,
    lesson: Option<&EditorLesson>,
    compact: bool,
) -> Option<Vec<Action>> {
    let result = session.result.as_ref();
    let measure = result.and_then(|r| r.measure.as_ref());
    let reference = session.reference.measure.as_ref();
    if result.is_none() && reference.is_none() {
        return None;
    }
    let mut actions = Vec::new();
    ui.add_space(12.0);
    card(ui, theme::panel(), theme::border(), |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Результат").strong());
            if let Some(result) = result {
                let stale = if result.stale {
                    " · проект менялся после рендера — нажми «Проверить» ещё раз"
                } else {
                    ""
                };
                small(ui, format!("{}{stale}", result.name));
            }
        });
        if let Some(error) = result.and_then(|r| r.error.as_ref()) {
            tinted(ui, format!("Рендер не получился: {error}"), theme::error());
        }
        if measure.is_some() || reference.is_some() {
            ui.add_space(4.0);
            egui::Grid::new(("result-table", compact))
                .num_columns(4)
                .spacing(vec2(16.0, 4.0))
                .striped(true)
                .show(ui, |ui| {
                    ui.label("");
                    for head in ["ученик", "эталон", "цель"] {
                        ui.label(RichText::new(head).color(theme::text_dim()));
                    }
                    ui.end_row();
                    for row in ROWS.iter().filter(|r| !compact || r.compact) {
                        let cell = |m: Option<&Measure>| m.and_then(row.value).map_or("—".into(), row.fmt);
                        ui.label(row.title);
                        ui.label(cell(measure));
                        ui.label(cell(reference));
                        let target = session
                            .target
                            .as_ref()
                            .zip(row.target)
                            .and_then(|(t, f)| f(t))
                            .map_or(String::new(), row.fmt);
                        ui.label(RichText::new(target).color(theme::text_dim()));
                        ui.end_row();
                    }
                });
        }
        let mine = result.filter(|r| r.error.is_none());
        let wav = lesson.and_then(|l| l.reference.wav.as_ref());
        if mine.is_some() || wav.is_some() {
            ui.add_space(8.0);
        }
        if let Some(result) = mine {
            let clip = Clip::Result {
                at: result.at.clone(),
            };
            if let Some(ask) = app.listen.row(ui, "Твой файл", &clip) {
                actions.push(Action::Listen(ask));
            }
        }
        if let Some(path) = wav {
            let clip = Clip::Reference { path: path.clone() };
            if let Some(ask) = app.listen.row(ui, "Эталон преподавателя", &clip) {
                actions.push(Action::Listen(ask));
            }
        }
    });
    Some(actions)
}

/// Раздел преподавателя: пропустить шаг, решение сразу, записать эталон, закончить урок.
fn teacher(
    app: &mut StudentApp,
    ui: &mut Ui,
    status: &Status,
    session: &EditorSession,
    lesson: Option<&EditorLesson>,
    last: bool,
    actions: &mut Vec<Action>,
) {
    let title = if status.teacher_pin {
        "Преподаватель (PIN)"
    } else {
        "Преподаватель"
    };
    if toggle(ui, title, app.editor.teacher) {
        if app.editor.teacher {
            app.editor.teacher = false;
        } else {
            actions.push(Action::Teacher(Teacher::Panel));
        }
    }
    if !app.editor.teacher {
        return;
    }
    let busy = app.editor.working.is_some();
    ui.add_space(8.0);
    let response = egui::Frame::NONE
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                let skip = if last { "Закончить урок силой" } else { "Пропустить шаг" };
                if ui
                    .add_enabled(!busy, egui::Button::new(skip))
                    .on_hover_text("шаг помечается как пропущенный преподавателем")
                    .clicked()
                {
                    actions.push(Action::Teacher(Teacher::Skip));
                }
                if lesson.is_some_and(|l| l.reference.rpp)
                    && ui
                        .add_enabled(!busy, egui::Button::new("Показать решение сейчас"))
                        .clicked()
                {
                    actions.push(Action::Teacher(Teacher::SolutionNow));
                }
                if session.exam() {
                    muted(ui, "экзамен: у ученика нет подсказок, теории и решения");
                }
                if let Some(lesson) = lesson {
                    let recording = app
                        .editor
                        .working
                        .as_ref()
                        .is_some_and(|w| matches!(w, EditorCall::Reference { .. }));
                    let text = if recording {
                        "Записываем эталон…"
                    } else if lesson.reference.available {
                        "Перезаписать эталон"
                    } else {
                        "Сохранить как эталон"
                    };
                    if ui
                        .add_enabled(!busy && session.project.alive, egui::Button::new(text))
                        .on_hover_text(
                            "текущий проект в REAPER → reference.rpp, снимок, рендер и его измерение в папке урока",
                        )
                        .clicked()
                    {
                        actions.push(Action::Teacher(Teacher::Reference(Reference {
                            lesson: lesson.id.clone(),
                            title: lesson.title.clone(),
                            replaces: lesson.reference.available,
                        })));
                    }
                }
                if ui.add_enabled(!busy, egui::Button::new("Закончить урок")).clicked() {
                    actions.push(Action::Finish);
                }
            });
            ui.add_space(6.0);
            let reference = lesson.map(|l| &l.reference);
            let state = match reference {
                Some(r) if r.available && r.wav.is_some() => "записан, с рендером".to_string(),
                Some(r) if r.available => "записан, без рендера".to_string(),
                _ => "не записан — проверки «±… от эталона» не считаются, «Показать решение» выключено".to_string(),
            };
            small(
                ui,
                format!(
                    "Эталон: {state}. Чтобы записать: сделай задание сам в REAPER (в проекте ученика \
                     или в шаблоне), сохрани и нажми «Сохранить как эталон»."
                ),
            );
            if let Some(notes) = &app.editor.notes {
                for note in notes {
                    small(ui, format!("• {note}"));
                }
            }
        })
        .response;
    let rect = response.rect;
    ui.painter().extend(egui::Shape::dashed_line(
        &[
            rect.left_top(),
            rect.right_top(),
            rect.right_bottom(),
            rect.left_bottom(),
            rect.left_top(),
        ],
        Stroke::new(1.0, theme::border()),
        6.0,
        4.0,
    ));
}

/// Колонка рядом с заданием: лента проекта и пути.
fn side(
    app: &mut StudentApp,
    ui: &mut Ui,
    session: &EditorSession,
    lesson: Option<&EditorLesson>,
    project: Option<&Arc<ProjectState>>,
    actions: &mut Vec<Action>,
) {
    card(ui, theme::panel(), theme::border(), |ui| {
        let mut title = "Лента проекта".to_string();
        if let Some(project) = project {
            let name = if project.project.name.is_empty() {
                "без имени"
            } else {
                &project.project.name
            };
            title.push_str(&format!(" — {name}"));
        }
        if !session.project.alive {
            title.push_str(" (снимков нет)");
        }
        if toggle(ui, &title, !app.desk.ribbon_closed) {
            app.desk.ribbon_closed = !app.desk.ribbon_closed;
        }
        if app.desk.ribbon_closed {
            return;
        }
        ui.add_space(6.0);
        let Some(project) = project else {
            muted(ui, "Снимка проекта ещё нет.");
            return;
        };
        let step = session.step().map(|s| s.id.as_str()).unwrap_or_default();
        let tracks: Vec<_> = session
            .checks_of(step)
            .flat_map(|c| c.tracks.iter().cloned())
            .collect();
        let highlight = ribbon::highlighted(project, &tracks);
        let reference = lesson.and_then(|l| l.reference.view.as_ref());
        let mut shown = !app.desk.hide_reference;
        let mut transport = None;
        ribbon::show(ui, project, reference, &highlight, &mut shown, &mut transport);
        app.desk.hide_reference = !shown;
        if let Some(transport) = transport {
            actions.push(Action::Transport(transport));
        }
        if reference.is_some() {
            ui.add_space(4.0);
            small(
                ui,
                "Пунктир — элементы эталона преподавателя: где у него начало, конец и фейды. \
                 Щелчок по ленте — перемотка REAPER.",
            );
        }
    });
    ui.add_space(8.0);
    paths(app, ui, session, lesson);
}

/// Папка урока и запись урока: путь можно скопировать и вставить в окно REAPER.
fn paths(app: &mut StudentApp, ui: &mut Ui, session: &EditorSession, lesson: Option<&EditorLesson>) {
    let copied = app
        .desk
        .copied
        .filter(|(_, at)| at.elapsed() < Duration::from_secs(2))
        .map(|(what, _)| what);
    if let Some((_, at)) = app.desk.copied {
        if let Some(left) = Duration::from_secs(2).checked_sub(at.elapsed()) {
            ui.ctx().request_repaint_after(left);
        }
    }
    let mut copy = |ui: &mut Ui, what: &'static str, text: &str, hint: &str| {
        let word = if copied == Some(what) {
            "скопировано"
        } else {
            "копировать"
        };
        if ui
            .link(RichText::new(word).size(13.0))
            .on_hover_text(hint)
            .clicked()
        {
            ui.ctx().copy_text(text.to_string());
            app.desk.copied = Some((what, Instant::now()));
        }
    };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        small(ui, "Папка урока:");
        code(ui, &session.project.dir);
        copy(
            ui,
            "dir",
            &session.project.dir,
            "скопировать путь — вставить в окно сохранения REAPER",
        );
        match &session.project.file {
            Some(file) => {
                small(ui, "· проект");
                code(ui, file.rsplit(['/', '\\']).next().unwrap_or(file));
            }
            None => {
                small(ui, "· работаем в открытом проекте");
            }
        }
    });
    if let Some(material) = lesson.and_then(|l| l.material_path.as_ref()) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            small(ui, "Запись урока:");
            code(ui, material);
            copy(
                ui,
                "mat",
                material,
                "скопировать путь — вставить в окно Insert → Media file",
            );
        });
    }
}

/// Путь моноширинным на тёмном фоне.
fn code(ui: &mut Ui, text: &str) {
    let font = egui::FontId::monospace(12.0);
    let width = ui
        .painter()
        .layout_no_wrap(text.to_string(), font, theme::text())
        .size()
        .x;
    wrap_before(ui, width + 12.0);
    egui::Frame::NONE
        .fill(theme::code_fill())
        .corner_radius(4.0)
        .inner_margin(Margin::symmetric(5, 1))
        .show(ui, |ui| {
            // длинный путь переносится внутри плашки, а не уводит колонку за край окна
            ui.add(
                egui::Label::new(RichText::new(text).monospace().size(12.0).color(theme::text()))
                    .wrap_mode(egui::TextWrapMode::Wrap),
            );
        });
}

/// В строке с переносом рамка (плашка шага, путь) сама на новую строку не уходит, а сжимается
/// до остатка строки и вылезает за край колонки. Перенести её заранее, если не влезает.
fn wrap_before(ui: &mut Ui, width: f32) {
    let at_start = ui.cursor().min.x <= ui.max_rect().min.x + 0.5;
    if !at_start && width > ui.available_size_before_wrap().x {
        ui.end_row();
    }
}

// --- конец урока

/// Урок закончен: шаги, проверки, тест после урока, результат рядом с эталоном, отчёт.
pub(crate) fn finished(
    app: &mut StudentApp,
    ui: &mut Ui,
    status: &Status,
    session: &EditorSession,
    actions: &mut Vec<Action>,
) {
    if app.desk.follow(session) {
        app.pictures.clear();
        app.listen.reset();
    }
    let lesson = lesson_of(app, session);
    crate::screens::centered(ui, 680.0, |ui| {
        {
            ui.label(RichText::new("Урок закончен").font(theme::strong(26.0)));
            ui.add_space(4.0);
            let passed = session.steps.iter().filter(|s| s.passed).count();
            ui.label(
                RichText::new(format!("шагов зачтено {passed} из {}", session.steps.len()))
                    .font(theme::strong(20.0)),
            );
            let mut line = format!("{} · {}", session.student, session.regime_title());
            if let Some(module) = lesson.as_ref().map(|l| &l.module).filter(|m| !m.is_empty()) {
                line.push_str(&format!(" · {module}"));
            }
            muted(ui, line);
            ui.add_space(6.0);
            tally(ui, session);
        }
        ui.add_space(10.0);
        for s in &session.steps {
            ui.horizontal_top(|ui| {
                let (mark, color) = if s.passed {
                    (CheckStatus::Ok, theme::ok())
                } else if s.forced {
                    (CheckStatus::Skipped, theme::warning())
                } else {
                    (CheckStatus::Fail, theme::error())
                };
                steps::mark(ui, mark);
                let mut more = Vec::new();
                if s.attempts > 0 {
                    more.push(format!("проверок {}", s.attempts));
                }
                if !s.hints_shown.is_empty() {
                    more.push(format!("подсказок {}", s.hints_shown.len()));
                }
                if s.forced {
                    more.push("пропущен преподавателем".into());
                } else if !s.passed {
                    more.push("не зачтён".into());
                }
                let size = theme::body_size(ui.style());
                let mut job = LayoutJob::default();
                job.append(
                    &s.title,
                    0.0,
                    TextFormat::simple(FontId::proportional(size), color),
                );
                if !more.is_empty() {
                    job.append(
                        &format!(" · {}", more.join(" · ")),
                        0.0,
                        TextFormat::simple(FontId::proportional(size - 1.0), theme::text_dim()),
                    );
                }
                ui.add(egui::Label::new(job).wrap());
            });
        }
        if let Some(quiz) = &session.quiz {
            ui.add_space(14.0);
            let title = if quiz.answered {
                format!("Тест: {} из {}", quiz.correct, quiz.total)
            } else {
                "Небольшой тест по уроку".into()
            };
            let intro = format!(
                "{} {} · по одному верному ответу · разбор после ответа",
                quiz.total,
                crate::screens::plural(quiz.total, "вопрос", "вопроса", "вопросов")
            );
            let picks = app.desk.picks.entry(String::new()).or_default();
            let intro = (!quiz.answered).then_some(intro.as_str());
            if let Some(answers) = quiz_form(
                ui,
                picks,
                quiz,
                &title,
                intro,
                theme::panel(),
                theme::border(),
                |_| {},
            ) {
                actions.push(Action::Editor(EditorCall::Quiz { step: None, answers }));
            }
        }
        if let Some(block) = result_block(app, ui, session, lesson.as_ref(), true) {
            actions.extend(block);
        }
        ui.add_space(14.0);
        let quiz_first = session.quiz.as_ref().is_some_and(|q| !q.answered);
        ui.horizontal(|ui| {
            if quiz_first {
                muted(ui, "Сначала тест — потом отчёт.");
            }
            if ui
                .add_enabled(!quiz_first, primary("Открыть отчёт"))
                .on_hover_text("отчёт откроется в браузере")
                .clicked()
            {
                actions.push(Action::Open("/api/report/latest".into()));
            }
            if ui.button("Новый урок").clicked() {
                actions.push(Action::Reset);
            }
        });
        ui.add_space(8.0);
        account::result_line(ui, status.result.as_ref(), status.outbox.as_ref());
        if let Some(file) = &session.report_file {
            ui.add_space(8.0);
            small(ui, format!("Отчёт и лог сохранены: {file}"));
        }
    });
}

/// Итог проверок: значок и число по каждому итогу.
fn tally(ui: &mut Ui, session: &EditorSession) {
    let seconds: f64 = session.steps.iter().map(|s| s.seconds).sum();
    let skipped = session.count(CheckStatus::Skipped);
    let mut rest = String::new();
    if skipped > 0 {
        rest.push_str(&format!("– {skipped} пропущено · "));
    }
    rest.push_str(&format!("из {} проверок", session.checks.len()));
    if seconds > 0.0 {
        rest.push_str(&format!(" · {}", minutes(seconds)));
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (status, word) in [
            (CheckStatus::Ok, "выполнено"),
            (CheckStatus::Fail, "не выполнено"),
            (CheckStatus::Warn, "с замечанием"),
        ] {
            let n = session.count(status);
            steps::mark(ui, status);
            ui.label(
                RichText::new(n.to_string())
                    .strong()
                    .color(steps::tally_color(status)),
            )
            .on_hover_text(format!("{word}: {n}"));
            ui.add_space(8.0);
        }
        muted(ui, rest);
    });
}

/// Окна поверх урока: идти ли дальше с невыполненными проверками, картинка крупно.
pub(crate) fn dialogs(app: &mut StudentApp, ctx: &egui::Context, actions: &mut Vec<Action>) {
    slides::zoom(ctx, &mut app.pictures);
    if !app.desk.confirm_next {
        return;
    }
    let last = app
        .session
        .as_ref()
        .and_then(|s| s.editor.as_deref())
        .is_some_and(EditorSession::last_step);
    let mut answer = None;
    let modal = screens::dialog(
        ctx,
        "editor-next-confirm",
        440.0,
        "Есть невыполненные проверки",
        "",
        |ui, part| match part {
            screens::Part::Body => {
                ui.add(
                    Label::new(if last {
                        "Закончить урок? Невыполненные проверки пойдут в разбор как провалы."
                    } else {
                        "Идти дальше? Невыполненные проверки пойдут в разбор как провалы."
                    })
                    .wrap(),
                );
            }
            screens::Part::Foot => {
                if ui
                    .add(primary(if last {
                        "Закончить урок"
                    } else {
                        "Идти дальше"
                    }))
                    .clicked()
                {
                    answer = Some(true);
                }
                if ui.button("Остаться").clicked() {
                    answer = Some(false);
                }
            }
        },
    );
    if answer.is_none() && modal.should_close() {
        answer = Some(false);
    }
    match answer {
        Some(true) => actions.push(Action::Advance(true)),
        Some(false) => app.desk.confirm_next = false,
        None => {}
    }
}

/// Строка урока в строке состояния: режим, шаг, «закончить урок».
pub(crate) fn status_line(ui: &mut Ui, session: &EditorSession, actions: &mut Vec<Action>) {
    if session.status != "running" {
        return;
    }
    muted(
        ui,
        format!(
            "{} · шаг {} из {}",
            session.regime_title().to_lowercase(),
            session.active_step + 1,
            session.steps.len()
        ),
    );
    if ui
        .small_button("закончить урок")
        .on_hover_text("урок закончится досрочно, отчёт — по пройденному")
        .clicked()
    {
        actions.push(Action::Finish);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_as_the_page_writes_them() {
        assert_eq!(fmt_db(-16.04, "LUFS"), "−16,0 LUFS");
        assert_eq!(fmt_db(0.4, "dBTP"), "+0,4 dBTP");
        assert_eq!(fmt_db(-300.0, "дБFS"), "−∞");
        assert_eq!(fmt_sec(0.25), "250 мс");
        assert_eq!(fmt_sec(12.5), "12,50 с");
        assert_eq!(minutes(42.0), "42 с");
        assert_eq!(minutes(725.0), "12 мин 5 с");
        assert_eq!(minutes(180.0), "3 мин");
    }
}
