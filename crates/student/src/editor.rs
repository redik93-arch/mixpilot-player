//! Курс «Звукоредактор» в окне: стартовый экран курса, как у страницы ученика (`EditorHome.tsx`
//! программы MixPilot). Ученик работает в MixPilot Studio, своём редакторе MixPilot, или в REAPER;
//! здесь — кто занимается, урок, режим, состояние редактора или инспектора REAPER, раздел
//! преподавателя и пробы стенда. В MixPilot Studio «Начать урок» открывает урок в его окне, а
//! здесь остаётся строка об открытом уроке.

use crate::app::{Action, LessonList, StudentApp, Theory};
use crate::courses::hhmm;
use crate::link::EditorCall;
use crate::model::{LessonListItem, Setting, Status};
use crate::prefs::Regime;
use crate::screens::{muted, notice, primary, small, tinted};
use crate::{account, courses, journal, rf, screens};
use egui::{pos2, vec2, Button, Color32, Key, Label, RichText, Sense, Ui};
use mixpilot_ui::theme;
use serde::Deserialize;
use serde_json::Value;

/// Что окно знает о курсе «Звукоредактор» сверх того, что говорит программа.
#[derive(Debug, Default)]
pub(crate) struct Board {
    /// Раздел «Преподаватель» открыт.
    pub(crate) teacher: bool,
    /// «Пробы стенда» открыты.
    pub(crate) probes: bool,
    /// PIN преподавателя, который ввели в этот запуск окна. Сверяет его программа: не подошёл —
    /// окно его забывает.
    pub(crate) pin: Option<String>,
    /// Окно спрашивает PIN: что сделать, когда его введут.
    pub(crate) asking: Option<Teacher>,
    /// Что набрано в поле PIN.
    pub(crate) typed: String,
    /// Поле PIN только что открылось: курсор — в него.
    pub(crate) pin_focus: bool,
    /// Окно спрашивает, записать ли эталон урока.
    pub(crate) confirm: Option<Reference>,
    /// Какая кнопка ждёт ответа программы.
    pub(crate) working: Option<EditorCall>,
    /// Что не вышло у кнопки курса.
    pub(crate) error: Option<String>,
    /// Что программа сделала, записывая эталон.
    pub(crate) notes: Option<Vec<String>>,
    /// Итог рендер-пробы.
    pub(crate) probe: Option<RenderProbe>,
    /// MixPilot Studio: когда открылось окно урока, которое было до «Начать урок». Новое окно —
    /// урок открылся, «Открываем MixPilot Studio…» больше не нужно.
    pub(crate) seen_run: Option<f64>,
    /// Ученик попросил вести курс на странице в браузере: окно отдаёт его ей до следующего
    /// запуска MixPilot.
    pub(crate) to_browser: bool,
}

/// Действие преподавателя: с PIN, если программа его требует.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Teacher {
    /// Открыть раздел «Преподаватель».
    Panel,
    /// «Сохранить как эталон»: сначала PIN, потом вопрос, записать ли.
    Reference(Reference),
    /// Пропустить шаг урока (на последнем шаге — закончить урок).
    Skip,
    /// Показать решение сразу, не дожидаясь неудач.
    SolutionNow,
}

/// Какой урок получит эталон.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reference {
    pub(crate) lesson: String,
    pub(crate) title: String,
    /// Эталон у урока уже есть и будет заменён.
    pub(crate) replaces: bool,
}

/// Итог рендер-пробы: измерения REAPER и анализатора MixPilot рядом.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct RenderProbe {
    pub(crate) reaper: ProbeReaper,
    pub(crate) ours: Option<ProbeOurs>,
    pub(crate) total_ms: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct ProbeReaper {
    pub(crate) ok: bool,
    pub(crate) error: Option<String>,
    pub(crate) path: Option<String>,
    pub(crate) exists: Option<bool>,
    pub(crate) ms: Option<f64>,
    pub(crate) action: Option<f64>,
    pub(crate) action_text: Option<String>,
    pub(crate) measure: Option<ProbeMeasure>,
    pub(crate) measure_error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct ProbeMeasure {
    pub(crate) lufs_i: Option<f64>,
    pub(crate) true_peak: Option<f64>,
    pub(crate) peak: Option<f64>,
    pub(crate) lufs_smax: Option<f64>,
    pub(crate) duration: Option<f64>,
    pub(crate) note: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct ProbeOurs {
    pub(crate) lufs_integrated: f64,
    pub(crate) true_peak_db: f64,
    pub(crate) sample_peak_db: f64,
    pub(crate) clip_runs: f64,
    pub(crate) clipped_samples: f64,
    pub(crate) leading_silence: f64,
    pub(crate) trailing_silence: f64,
    pub(crate) noise_floor_db: f64,
    pub(crate) loudness_range: f64,
    pub(crate) lufs_short_term_max: f64,
    pub(crate) format: ProbeFormat,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub(crate) struct ProbeFormat {
    pub(crate) duration: f64,
}

/// Число с одним знаком после запятой и минусом-тире; ниже −150 — −∞; нет — прочерк.
pub(crate) fn fmt_db(value: Option<f64>, unit: &str) -> String {
    match value {
        None => "—".into(),
        Some(v) if !v.is_finite() => "—".into(),
        Some(v) if v <= -150.0 => "−∞".into(),
        Some(v) => format!("{v:.1}{unit}").replace('-', "−"),
    }
}

/// Строка из мелких кусков с переносом: текст, выделенное слово, ссылка.
fn flow(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        add(ui);
    });
}

fn part(ui: &mut Ui, text: impl Into<String>) {
    let size = theme::body_size(ui.style()) - 1.5;
    ui.label(RichText::new(text.into()).color(theme::text_faint()).size(size));
}

fn bold(ui: &mut Ui, text: impl Into<String>) {
    let size = theme::body_size(ui.style()) - 1.5;
    ui.label(RichText::new(text.into()).font(theme::strong(size)));
}

/// Ссылка цвета ссылок: у `Link` с `RichText` без цвета текст выходит белым. Ссылка не
/// переносится посреди себя, а целиком уходит на следующую строку: у перенесённой ссылки
/// прямоугольник накрывает обе строки, и щелчок по его середине может прийтись мимо текста.
fn link(ui: &mut Ui, text: &str, enabled: bool) -> bool {
    let size = theme::body_size(ui.style()) - 1.5;
    let text = RichText::new(text).size(size).color(theme::accent());
    let wrap = ui.style().wrap_mode;
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
    let clicked = ui.add_enabled(enabled, egui::Link::new(text)).clicked();
    ui.style_mut().wrap_mode = wrap;
    clicked
}

/// Ссылка обычного размера, которая открывает или закрывает раздел, с треугольником перед ней:
/// вправо — раздел закрыт, вниз — открыт. Треугольник рисуется: в шрифтах окна его нет.
pub(crate) fn toggle(ui: &mut Ui, text: &str, open: bool) -> bool {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let (rect, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
        let (c, r) = (rect.center(), 4.0);
        let points = if open {
            vec![
                pos2(c.x - r, c.y - r * 0.6),
                pos2(c.x + r, c.y - r * 0.6),
                pos2(c.x, c.y + r * 0.7),
            ]
        } else {
            vec![
                pos2(c.x - r * 0.6, c.y - r),
                pos2(c.x + r * 0.7, c.y),
                pos2(c.x - r * 0.6, c.y + r),
            ]
        };
        ui.painter().add(egui::Shape::convex_polygon(
            points,
            theme::accent(),
            egui::Stroke::NONE,
        ));
        ui.add(egui::Link::new(RichText::new(text).color(theme::accent())))
            .clicked()
    })
    .inner
}

/// Урок курса «Звукоредактор» из списка, выбранный на экране.
fn chosen(app: &StudentApp) -> Option<LessonListItem> {
    app.lessons
        .all()
        .iter()
        .find(|l| l.for_editor() && l.id == app.form.editor_lesson)
        .cloned()
}

/// Строка «Работаем в: MixPilot Studio · вернуть REAPER»: в чём ученик работает, меняется здесь
/// же, как на странице. Пока урок открыт в MixPilot Studio, переключать нельзя.
fn app_line(app: &StudentApp, ui: &mut Ui, open: bool, actions: &mut Vec<Action>) {
    let native = app.shown(Setting::EditorApp) == Some("native");
    let enabled = app.connected && !app.busy && !app.saving && !open;
    flow(ui, |ui| {
        part(ui, "Работаем в: ");
        bold(ui, if native { "MixPilot Studio" } else { "REAPER" });
        if app.saving && app.wanted.contains_key(&Setting::EditorApp) {
            part(ui, " · переключаю…");
            return;
        }
        part(ui, " · ");
        let (text, other) = if native {
            ("вернуть REAPER", "reaper")
        } else {
            ("работать в MixPilot Studio", "native")
        };
        if link(ui, text, enabled) {
            actions.push(Action::Setting(Setting::EditorApp, other.into()));
        }
    });
}

/// Строка состояния курса под выбором редактора: есть ли MixPilot Studio и что с окном урока, а у
/// REAPER — отвечает ли он и пишет ли инспектор снимки проекта.
fn state_line(ui: &mut Ui, status: &Status) {
    let size = theme::body_size(ui.style()) - 1.5;
    let colored = |ui: &mut Ui, text: String, color: Color32| {
        ui.add(Label::new(RichText::new(text).color(color).size(size)).wrap());
    };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        if status.own_editor() {
            let exe = status.editor_exe.clone().unwrap_or_default();
            let response = ui.add(
                Label::new(
                    RichText::new(if exe.found {
                        "свой редактор на месте"
                    } else {
                        "программы своего редактора нет"
                    })
                    .color(if exe.found { theme::ok() } else { theme::error() })
                    .size(size),
                )
                .wrap(),
            );
            if !exe.path.is_empty() {
                response.on_hover_text(&exe.path);
            }
            if let Some(run) = &status.editor_run {
                if let Some(error) = &run.error {
                    colored(ui, format!("редактор не запустился: {error}"), theme::error());
                } else if run.open() {
                    colored(
                        ui,
                        format!(
                            "открыт урок «{}» · {} · с {}",
                            run.title,
                            run.student,
                            hhmm(run.started_at)
                        ),
                        theme::ok(),
                    );
                } else {
                    colored(
                        ui,
                        format!(
                            "окно урока «{}» ({}) закрыто в {}",
                            run.title,
                            run.student,
                            hhmm(run.exited_at.unwrap_or(f64::NAN))
                        ),
                        theme::text_faint(),
                    );
                }
            }
            return;
        }
        let (text, color) = if status.player {
            ("REAPER по OSC отвечает", theme::ok())
        } else {
            ("REAPER по OSC не отвечает", theme::error())
        };
        colored(ui, text.into(), color);
        let inspector = status.inspector.clone().unwrap_or_default();
        let text = if inspector.alive {
            let age = inspector.age_seconds.unwrap_or(0.0);
            let when = if age < 1.0 {
                "только что".to_string()
            } else {
                format!("{} с назад", age.round())
            };
            let build = inspector
                .build_ms
                .map(|ms| format!(", сборка {} мс", ms.round()))
                .unwrap_or_default();
            format!(
                "инспектор проекта работает · снимок № {}, {when}{build}",
                inspector.seq.unwrap_or(0)
            )
        } else if let Some(age) = inspector.age_seconds {
            format!("инспектор проекта молчит {} с", age.round())
        } else {
            "инспектор проекта не отвечает".to_string()
        };
        let response = ui.add(
            Label::new(
                RichText::new(text)
                    .color(if inspector.alive {
                        theme::ok()
                    } else {
                        theme::error()
                    })
                    .size(size),
            )
            .wrap(),
        );
        if let Some(file) = &inspector.file {
            response.on_hover_text(file);
        }
        if let Some(version) = &inspector.reaper {
            colored(ui, format!("REAPER {version}"), theme::text_faint());
        }
    });
}

/// Список «Урок»: уроки курса с модулем; урок с ошибкой выбрать нельзя.
fn lesson_list(app: &mut StudentApp, ui: &mut Ui) {
    let list: Vec<LessonListItem> = app
        .lessons
        .all()
        .iter()
        .filter(|l| l.for_editor())
        .cloned()
        .collect();
    match &app.lessons {
        LessonList::Ready(_) if !list.is_empty() => {
            let shown = chosen(app).map_or_else(|| "выбери урок".to_string(), |l| l.full_title());
            egui::ComboBox::from_id_salt("editor-lesson")
                .width(ui.available_width())
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    for lesson in list {
                        if lesson.error.is_some() {
                            ui.add_enabled(
                                false,
                                Button::selectable(
                                    false,
                                    format!("{} — ошибка в уроке", lesson.full_title()),
                                ),
                            );
                        } else {
                            ui.selectable_value(
                                &mut app.form.editor_lesson,
                                lesson.id.clone(),
                                lesson.full_title(),
                            );
                        }
                    }
                });
        }
        LessonList::Ready(_) => {
            muted(ui, "уроков курса нет");
        }
        LessonList::Loading => {
            ui.horizontal(|ui| {
                ui.spinner();
                muted(ui, "Загружаю уроки…");
            });
        }
        LessonList::Failed(why) => {
            ui.add(Label::new(RichText::new(why).color(theme::error())).wrap());
        }
        LessonList::Unknown => {
            muted(ui, "Уроки появятся, когда будет связь с программой.");
        }
    }
}

/// Режим урока: обучение, практика, экзамен — переключателем, как «Пульт при старте» у
/// звукооператора, и что это за режим строкой под ним. Выбор запоминается.
fn regime_choice(app: &mut StudentApp, ui: &mut Ui) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        // строка высотой с переключатель: подписи стоят по его середине
        ui.spacing_mut().interact_size.y = 32.0;
        ui.label(RichText::new("Режим").font(theme::strong(theme::body_size(ui.style()))));
        let options: Vec<(Regime, &str)> = Regime::ALL.iter().map(|r| (*r, r.title())).collect();
        screens::segmented(ui, &mut app.form.regime, &options, true);
    });
    // что это за режим — строкой под переключателем: рядом длинная строка переносится посреди
    small(ui, app.form.regime.about());
}

/// Стартовый экран курса «Звукоредактор» — на том же каркасе, что у звукооператора: слева «Урок» и
/// задания из курсов, справа ученик, где работаем, проверка, «Преподаватель» и пробы стенда.
pub(crate) fn start(app: &mut StudentApp, ui: &mut Ui, status: &Status, actions: &mut Vec<Action>) {
    let own = status.own_editor();
    let ready = status.inspector.as_ref().is_some_and(|i| i.alive);
    let gate = status.sign_in().cloned();
    screens::page(ui, |ui| {
        journal::notice_box(app, ui, actions);
        screens::screen_head(
            ui,
            "MixPilot · Звукоредактор",
            if own {
                "Монтаж, запись и сведение в MixPilot Studio, своём редакторе MixPilot. Задание, проверки и \
                 подсказки — прямо в его окне."
            } else {
                "Монтаж, запись и сведение в REAPER. Работаешь в самом REAPER, приложение видит проект, \
                 проверяет результат и подсказывает."
            },
        );
        if own && status.editor_exe.as_ref().is_some_and(|e| !e.found) {
            let path = status
                .editor_exe
                .as_ref()
                .map(|e| e.path.clone())
                .unwrap_or_default();
            notice(ui, theme::warning(), |ui| {
                ui.add(
                    Label::new(format!(
                        "Программы MixPilot Studio нет: {path}. Она ставится вместе с MixPilot 0.7.0 и новее. \
                         Пока её нет, курс идёт в REAPER: «вернуть REAPER» в плитке «Где работаем»."
                    ))
                    .wrap(),
                );
            });
            ui.add_space(screens::GAP);
        }
        if !own && !ready {
            notice(ui, theme::warning(), |ui| {
                ui.label(RichText::new("Снимков проекта нет.").font(theme::strong(14.0)));
                ui.add(
                    Label::new(
                        "Инспектор стартует вместе с REAPER (Scripts\\__startup.lua). Если REAPER уже открыт — \
                         перезапусти его или запусти действие «MixPilot_Inspector» в Actions; «Проверить \
                         компьютер» покажет, что именно не так.",
                    )
                    .wrap(),
                );
            });
            ui.add_space(screens::GAP);
        }
        screens::columns(ui, 0.6, |ui, column| {
            if column == 0 {
                lesson_tile(app, ui, status, gate.is_some(), actions);
                if gate.is_some() {
                    let before = ui.cursor().top();
                    courses::card(app, ui, Some("editor"), actions);
                    if ui.cursor().top() > before + 1.0 {
                        ui.add_space(screens::GAP - ui.spacing().item_spacing.y);
                    }
                }
                return;
            }
            // вход через MChat обязателен: ученик — тот, кто вошёл; вход не нужен только в пробном
            // режиме без адреса MChat
            match &gate {
                Some(account) => {
                    account::panel(app, ui, account, actions);
                    ui.add_space(screens::GAP - ui.spacing().item_spacing.y);
                }
                None => screens::tile(ui, "Ученик", |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut app.form.student)
                            .hint_text("Имя")
                            .desired_width(f32::INFINITY),
                    );
                }),
            }
            let open = own && status.editor_open();
            screens::tile(ui, "Где работаем", |ui| {
                app_line(app, ui, open, actions);
                ui.add_space(2.0);
                state_line(ui, status);
            });
            tools(app, ui, status, ready, actions);
        });
    });
}

/// Плитка «Урок»: урок курса, решение преподавателя, режим и крупная «Начать урок».
fn lesson_tile(app: &mut StudentApp, ui: &mut Ui, status: &Status, signed: bool, actions: &mut Vec<Action>) {
    let own = status.own_editor();
    let open = own && status.editor_open();
    let exe_found = status.editor_exe.as_ref().is_some_and(|e| e.found);
    let ready = status.inspector.as_ref().is_some_and(|i| i.alive);
    screens::tile(ui, "Урок", |ui| {
        // поле выбора урока — крупное, во всю ширину плитки, как у звукооператора
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = 34.0;
            ui.spacing_mut().button_padding = vec2(12.0, 7.0);
            lesson_list(app, ui);
        });
        let lesson = chosen(app);
        if let Some(error) = lesson.as_ref().and_then(|l| l.error.as_deref()) {
            ui.add(Label::new(RichText::new(error).color(theme::error()).monospace()).wrap());
        }
        if let Some(lesson) = lesson.as_ref().filter(|l| l.error.is_none()) {
            ui.add_space(2.0);
            let (text, color) = match (own, own && lesson.own_reference, lesson.reference) {
                (true, true, _) => (
                    "Решение преподавателя записано: проверки «как у преподавателя» считаются, «Показать \
                     решение» рисует его на ленте.",
                    theme::text_faint(),
                ),
                (true, false, _) => (
                    "Решения преподавателя для своего редактора нет: проверки «как у преподавателя» не \
                     посчитаются, и «Обучение» на них остановится. Преподаватель записывает его в самом \
                     редакторе (как — в разделе «Преподаватель» справа).",
                    theme::warning(),
                ),
                (false, _, true) => (
                    "Эталон преподавателя записан — проверки сравнивают с ним, «Показать решение» откроет его \
                     рядом.",
                    theme::text_faint(),
                ),
                (false, _, false) => (
                    "Эталон этого урока не записан: проверки «±… от эталона» не будут считаться, «Показать \
                     решение» выключено. Преподаватель записывает его в разделе «Преподаватель» справа.",
                    theme::warning(),
                ),
            };
            tinted(ui, text, color);
        }
        ui.add_space(8.0);
        regime_choice(app, ui);
        ui.add_space(10.0);
        let name = app.student_name();
        let usable = lesson.as_ref().is_some_and(|l| l.error.is_none());
        let (connected, busy, saving) = (app.connected, app.busy, app.saving);
        let can_start =
            connected && !busy && !saving && !name.is_empty() && usable && (!own || (exe_found && !open));
        let text = if busy {
            if own {
                "Открываем MixPilot Studio…"
            } else {
                "Открываем проект…"
            }
        } else if signed && name.is_empty() {
            "Сначала войди через MChat"
        } else {
            "Начать урок"
        };
        let under = if own {
            if open {
                let title = status
                    .editor_run
                    .as_ref()
                    .map(|r| r.title.clone())
                    .unwrap_or_default();
                format!(
                    "MixPilot Studio уже открыт с уроком «{title}»: закончи урок в нём и закрой окно, потом \
                     начинай новый."
                )
            } else {
                "Урок откроется в окне MixPilot Studio: задание, галочки и «Проверить» — там. Проект \
                 ученика и отчёт MixPilot Studio сохранит сам."
                    .to_string()
            }
        } else {
            let mut text = "Приложение скопирует шаблон урока в твою папку и откроет его в REAPER. Дальше \
                            работаешь в REAPER, а здесь — задание, галочки и «Проверить»."
                .to_string();
            if !ready {
                text.push_str(" Без инспектора галочки не обновятся — сначала подними REAPER.");
            }
            text
        };
        // кнопка и пояснение к ней рядом, как у звукооператора
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            let button = theme::primary_button(RichText::new(text).font(theme::strong(15.0)))
                .min_size(vec2(170.0, 40.0));
            if ui.add_enabled(can_start, button).clicked() {
                actions.push(Action::Start);
            }
            small(ui, under);
        });
    });
}

/// Правая колонка под «Где работаем»: свёрнутые «Преподаватель» и «Пробы стенда», проверка
/// компьютера и радиосистемы, страница в браузере и журнал.
fn tools(app: &mut StudentApp, ui: &mut Ui, status: &Status, ready: bool, actions: &mut Vec<Action>) {
    let own = status.own_editor();
    let connected = app.connected;
    let busy = app.busy;
    let working = app.editor.working.is_some();
    // разделы для преподавателя и проб — свёрнутые плитки, пока их не открыли
    let pin = if status.teacher_pin { " (PIN)" } else { "" };
    let lesson = chosen(app);
    let teacher = app.editor.teacher;
    let clicked = screens::fold_tile(ui, &format!("Преподаватель{pin}"), teacher, |ui| {
        teacher_panel(app, ui, status, lesson.as_ref(), ready, actions);
    });
    if clicked {
        if app.editor.teacher {
            app.editor.teacher = false;
        } else if own {
            // в своём редакторе раздел только объясняет, как записать решение: PIN спросит
            // сам редактор
            app.editor.teacher = true;
        } else {
            actions.push(Action::Teacher(Teacher::Panel));
        }
    }
    if !own {
        let probes = app.editor.probes;
        if screens::fold_tile(ui, "Пробы стенда", probes, |ui| {
            probes_panel(app, ui, ready, actions);
        }) {
            app.editor.probes = !app.editor.probes;
        }
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        let checks = if own {
            "свой редактор, папка учеников, уроки"
        } else {
            "REAPER, инспектор, настройки, уроки"
        };
        if ui
            .add_enabled(
                connected && !busy && !working,
                Button::new("Проверить компьютер").min_size(vec2(0.0, 30.0)),
            )
            .on_hover_text(checks)
            .clicked()
        {
            actions.push(Action::OpenCheck);
        }
        if ui
            .add_enabled(
                connected,
                egui::Link::new("Радиосистемы — тренажёр радиомикрофонов"),
            )
            .on_hover_text("тренажёр настройки радиомикрофонов Sennheiser ew 500 G3")
            .clicked()
        {
            actions.push(Action::Rf(rf::Call::Open));
        }
    });
    if let Some(error) = &app.editor.error {
        ui.add_space(4.0);
        tinted(ui, error.clone(), theme::error());
    }
    ui.add_space(12.0);
    flow(ui, |ui| {
        part(
            ui,
            "Курс «Звукоредактор» теперь в окне MixPilot. Если что-то не так, ",
        );
        if link(ui, "открой его на странице в браузере", connected && !busy) {
            actions.push(Action::ToBrowser);
        }
        part(
            ui,
            ": это окно закроется, а в следующий запуск MixPilot откроет его снова.",
        );
    });
    ui.add_space(6.0);
    journal::line(app, ui, actions, false);
}

/// Раздел «Преподаватель»: в MixPilot Studio — как записать решение в самом редакторе, в REAPER —
/// «Сохранить как эталон».
fn teacher_panel(
    app: &StudentApp,
    ui: &mut Ui,
    status: &Status,
    lesson: Option<&LessonListItem>,
    ready: bool,
    actions: &mut Vec<Action>,
) {
    let own = status.own_editor();
    ui.vertical(|ui| {
        if own {
            ui.label(RichText::new("Решение преподавателя").font(theme::strong(14.0)));
            let mut text = "В своём редакторе решение записывают в самом редакторе. Начни урок в режиме \
                            «Практика» и сделай задание так, как должно получиться у ученика. На последнем \
                            шаге нажми «Проверить», затем открой меню «Урок» → «Преподавателю: записать \
                            решение…». Редактор положит reference.mixproj и reference.wav в папку урока: с \
                            этого момента проверки «как у преподавателя» считаются, а «Показать решение» \
                            рисует решение на ленте."
                .to_string();
            if status.teacher_pin {
                text.push_str(" Редактор спросит тот же PIN преподавателя.");
            }
            small(ui, text);
            return;
        }
        ui.label(RichText::new("Эталон урока").font(theme::strong(14.0)));
        small(
            ui,
            "Сделай задание сам в REAPER (открой шаблон урока или свой проект), сохрани его и нажми кнопку: \
             проект уйдёт в папку урока как reference.rpp, рядом — снимок состояния и рендер с измерением. \
             С этого момента проверки «±… от эталона» считаются, а «Показать решение» открывает эталон во \
             вкладке.",
        );
        ui.add_space(6.0);
        let usable = lesson.filter(|l| l.error.is_none());
        let recording = matches!(app.editor.working, Some(EditorCall::Reference { .. }));
        let text = if recording {
            "Записываем эталон…".to_string()
        } else {
            match usable {
                Some(l) if l.reference => format!("Перезаписать эталон «{}»", l.title),
                Some(l) => format!("Сохранить как эталон «{}»", l.title),
                None => "Сохранить как эталон «…»".to_string(),
            }
        };
        let enabled = app.connected && app.editor.working.is_none() && ready && usable.is_some();
        if ui.add_enabled(enabled, Button::new(text)).clicked() {
            if let Some(l) = usable {
                actions.push(Action::Teacher(Teacher::Reference(Reference {
                    lesson: l.id.clone(),
                    title: l.title.clone(),
                    replaces: l.reference,
                })));
            }
        }
        notes(app, ui);
    });
}

/// Что программа сделала, записывая эталон.
pub(crate) fn notes(app: &StudentApp, ui: &mut Ui) {
    if let Some(notes) = &app.editor.notes {
        ui.add_space(4.0);
        for note in notes {
            small(ui, format!("• {note}"));
        }
    }
}

/// «Пробы стенда» из первой части курса: снимок сейчас и рендер с измерением двумя способами.
fn probes_panel(app: &StudentApp, ui: &mut Ui, ready: bool, actions: &mut Vec<Action>) {
    ui.vertical(|ui| {
        small(
            ui,
            "Снимок — попросить инспектор записать состояние прямо сейчас. Рендер-проба — отрендерить \
             открытый проект в WAV (students\\_probe) и сравнить измерения REAPER и нашего анализатора: LUFS и \
             истинный пик должны сойтись в пределах ±0,2.",
        );
        ui.add_space(6.0);
        let free = app.connected && app.editor.working.is_none() && ready;
        ui.horizontal(|ui| {
            let snapping = app.editor.working == Some(EditorCall::Snapshot);
            if ui
                .add_enabled(
                    free,
                    Button::new(if snapping {
                        "Снимаем…"
                    } else {
                        "Снимок сейчас"
                    }),
                )
                .clicked()
            {
                actions.push(Action::Editor(EditorCall::Snapshot));
            }
            let rendering = app.editor.working == Some(EditorCall::Render);
            let text = if rendering {
                "Рендерим и измеряем…"
            } else {
                "Рендер-проба"
            };
            if ui.add_enabled(free, Button::new(text)).clicked() {
                actions.push(Action::Editor(EditorCall::Render));
            }
        });
        if let Some(probe) = &app.editor.probe {
            ui.add_space(6.0);
            probe_result(ui, probe);
        }
    });
}

/// Итог рендер-пробы: таблица REAPER против анализатора MixPilot.
fn probe_result(ui: &mut Ui, probe: &RenderProbe) {
    let reaper = &probe.reaper;
    if !reaper.ok {
        tinted(
            ui,
            reaper
                .error
                .clone()
                .unwrap_or_else(|| "рендер не получился".into()),
            theme::error(),
        );
        return;
    }
    let path = reaper.path.clone().unwrap_or_default();
    let action = reaper.action.map(|a| a.round().to_string()).unwrap_or_default();
    let action_text = reaper.action_text.clone().unwrap_or_default();
    if reaper.exists != Some(true) {
        let named = if action_text.is_empty() {
            String::new()
        } else {
            format!(" — {action_text}")
        };
        tinted(
            ui,
            format!("файл не появился: {path} (действие {action}{named})"),
            theme::error(),
        );
        return;
    }
    let ms = |v: Option<f64>| v.map(|v| v.round().to_string()).unwrap_or_else(|| "—".into());
    let named = if action_text.is_empty() {
        String::new()
    } else {
        format!(" «{action_text}»")
    };
    small(
        ui,
        format!(
            "{path} · рендер {} мс, всего {} мс · действие {action}{named}",
            ms(reaper.ms),
            ms(probe.total_ms)
        ),
    );
    let measure = reaper.measure.clone().unwrap_or_default();
    let ours = probe.ours.as_ref();
    let ours_db = |f: fn(&ProbeOurs) -> f64| fmt_db(ours.map(f), "");
    egui::Grid::new("render-probe")
        .striped(true)
        .spacing(vec2(16.0, 4.0))
        .show(ui, |ui| {
            ui.label("");
            ui.label(RichText::new("REAPER").color(theme::text_dim()))
                .on_hover_text("CalculateNormalization");
            ui.label(RichText::new("MixPilot").color(theme::text_dim()))
                .on_hover_text("анализатор WAV MixPilot");
            ui.end_row();
            let rows: [(&str, String, String); 5] = [
                (
                    "Громкость, LUFS-I",
                    fmt_db(measure.lufs_i, ""),
                    ours_db(|o| o.lufs_integrated),
                ),
                (
                    "Истинный пик, dBTP",
                    fmt_db(measure.true_peak, ""),
                    ours_db(|o| o.true_peak_db),
                ),
                (
                    "Пик отсчётов, дБFS",
                    fmt_db(measure.peak, ""),
                    ours_db(|o| o.sample_peak_db),
                ),
                (
                    "Макс. LUFS-S",
                    fmt_db(measure.lufs_smax, ""),
                    ours_db(|o| o.lufs_short_term_max),
                ),
                (
                    "Длительность, с",
                    fmt_db(measure.duration, ""),
                    ours_db(|o| o.format.duration),
                ),
            ];
            for (title, theirs, mine) in rows {
                ui.label(title);
                ui.label(theirs);
                ui.label(mine);
                ui.end_row();
            }
        });
    small(
        ui,
        "REAPER меряет своим CalculateNormalization, MixPilot — своим анализатором WAV.",
    );
    // остальное меряет только анализатор MixPilot: строкой под таблицей, чтобы таблица не
    // вылезала за колонку
    if let Some(o) = ours {
        small(
            ui,
            format!(
                "Клипы / тишина в начале и конце / фон / LRA по анализатору MixPilot: {} ({} отсч.) / {:.2} с \
                 и {:.2} с / {} / {:.1} LU",
                o.clip_runs.round(),
                o.clipped_samples.round(),
                o.leading_silence,
                o.trailing_silence,
                fmt_db(Some(o.noise_floor_db), " дБFS"),
                o.loudness_range
            ),
        );
    }
    if let Some(note) = &measure.note {
        small(ui, note.clone());
    }
    if let Some(error) = &reaper.measure_error {
        tinted(ui, error.clone(), theme::error());
    }
}

/// Программа ответила на кнопку курса: что показать.
pub(crate) fn done(app: &mut StudentApp, call: EditorCall, result: Result<Value, String>) {
    app.editor.working = None;
    match result {
        Ok(answer) => match call {
            EditorCall::Reference { .. } => {
                let notes = answer
                    .get("notes")
                    .and_then(Value::as_array)
                    .map(|n| n.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                    .unwrap_or_default();
                app.editor.notes = Some(notes);
                // у урока теперь есть эталон: список уроков говорит об этом заново
                app.lessons = LessonList::Unknown;
            }
            EditorCall::Render => {
                app.editor.probe = serde_json::from_value(answer).ok();
            }
            // подсказки кончились: теория шага или слова, что подсказать нечего
            EditorCall::Hint => {
                let result = answer.get("result").unwrap_or(&Value::Null);
                let text = result.get("text").and_then(Value::as_str).unwrap_or_default();
                match result.get("kind").and_then(Value::as_str) {
                    Some("theory") => {
                        let name = result.get("theory").and_then(Value::as_str).unwrap_or_default();
                        app.theory = Some(Theory {
                            file: name.trim_end_matches(".md").to_string(),
                            text: Some(text.to_string()),
                        });
                    }
                    Some("none") => app.desk.note = Some(text.to_string()),
                    _ => {}
                }
            }
            // что программа сделала: эталон открыт во вкладке рядом или почему нет
            EditorCall::Solution { .. } => {
                if let Some(text) = answer
                    .get("result")
                    .and_then(Value::as_str)
                    .filter(|t| !t.is_empty())
                {
                    app.desk.note = Some(text.to_string());
                }
            }
            _ => {}
        },
        Err(why) => {
            // неверный PIN: окно его забывает и спросит снова
            if why.contains("PIN") {
                app.editor.pin = None;
            }
            app.editor.error = Some(why);
        }
    }
}

/// Окно «PIN преподавателя» и вопрос, записать ли эталон, поверх экрана.
pub(crate) fn dialogs(app: &mut StudentApp, ctx: &egui::Context, actions: &mut Vec<Action>) {
    if app.editor.asking.is_some() {
        let mut answer: Option<Option<String>> = None;
        let modal = screens::dialog(
            ctx,
            "teacher-pin",
            380.0,
            "PIN преподавателя",
            "",
            |ui, part| match part {
                screens::Part::Body => {
                    small(
                        ui,
                        "Действия преподавателя закрыты PIN-кодом. Окно запомнит его до закрытия.",
                    );
                    ui.add_space(8.0);
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut app.editor.typed)
                            .password(true)
                            .hint_text("PIN")
                            .desired_width(f32::INFINITY),
                    );
                    if std::mem::take(&mut app.editor.pin_focus) {
                        field.request_focus();
                    }
                    let typed = app.editor.typed.trim().to_string();
                    if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !typed.is_empty() {
                        answer = Some(Some(typed));
                    }
                }
                screens::Part::Foot => {
                    let typed = app.editor.typed.trim().to_string();
                    if ui.add_enabled(!typed.is_empty(), primary("Ок")).clicked() {
                        answer = Some(Some(typed));
                    }
                    if ui.button("Отмена").clicked() {
                        answer = Some(None);
                    }
                }
            },
        );
        if answer.is_none() && modal.should_close() {
            answer = Some(None);
        }
        if let Some(pin) = answer {
            actions.push(Action::Pin(pin));
        }
    }
    if let Some(reference) = app.editor.confirm.clone() {
        let mut answer = None;
        let replaces = if reference.replaces {
            " Прежний эталон будет заменён."
        } else {
            ""
        };
        let modal = screens::dialog(
            ctx,
            "reference-confirm",
            460.0,
            "Записать эталон?",
            "",
            |ui, part| match part {
                screens::Part::Body => {
                    ui.add(
                        Label::new(format!(
                            "Записать проект, открытый сейчас в REAPER, как эталон урока «{}»?{replaces}",
                            reference.title
                        ))
                        .wrap(),
                    );
                }
                screens::Part::Foot => {
                    if ui.add(primary("Записать эталон")).clicked() {
                        answer = Some(true);
                    }
                    if ui.button("Отмена").clicked() {
                        answer = Some(false);
                    }
                }
            },
        );
        if answer.is_none() && modal.should_close() {
            answer = Some(false);
        }
        if let Some(yes) = answer {
            actions.push(Action::ConfirmReference(yes));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_as_on_the_page() {
        assert_eq!(fmt_db(Some(-14.04), ""), "−14.0");
        assert_eq!(fmt_db(Some(-200.0), ""), "−∞");
        assert_eq!(fmt_db(Some(1.25), " дБFS"), "1.2 дБFS");
        assert_eq!(fmt_db(None, ""), "—");
        assert_eq!(fmt_db(Some(f64::NAN), ""), "—");
    }

    #[test]
    fn a_render_probe_reads_as_the_program_sends_it() {
        let probe: RenderProbe = serde_json::from_value(serde_json::json!({
            "reaper": { "ok": true, "path": "C:/s/_probe/render.wav", "exists": true, "ms": 812, "action": 42230,
                "actionText": "Render project", "measure": { "lufsI": -16.2, "truePeak": -1.1, "duration": 30.5 } },
            "ours": { "lufsIntegrated": -16.25, "truePeakDb": -1.05, "samplePeakDb": -1.3, "clipRuns": 0,
                "clippedSamples": 0, "leadingSilence": 0.2, "trailingSilence": 0.4, "noiseFloorDb": -70,
                "loudnessRange": 5.5, "lufsShortTermMax": -12, "format": { "duration": 30.5, "sampleRate": 48000,
                "channels": 2, "bits": 24 } },
            "totalMs": 1500
        }))
        .unwrap();
        assert!(probe.reaper.ok);
        assert_eq!(probe.reaper.measure.as_ref().unwrap().lufs_i, Some(-16.2));
        assert_eq!(probe.ours.as_ref().unwrap().format.duration, 30.5);
        assert_eq!(probe.total_ms, Some(1500.0));
    }
}
