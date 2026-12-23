//! Курс «Звукоредактор» в окне: стартовый экран курса, как у страницы ученика (`EditorHome.tsx`
//! программы MixPilot). Уроки курса идут в MixPilot Studio, своём редакторе MixPilot; здесь — кто
//! занимается, урок, режим, на месте ли редактор и раздел преподавателя. «Начать урок» открывает
//! урок в окне MixPilot Studio, а здесь остаётся строка об открытом уроке.

use crate::app::{Action, LessonList, StudentApp};
use crate::courses::hhmm;
use crate::model::{LessonListItem, Status};
use crate::prefs::Regime;
use crate::screens::{muted, notice, small, tinted};
use crate::{account, courses, journal, rf, screens};
use egui::{vec2, Button, Color32, Label, RichText, Ui};
use mixpilot_ui::theme;

/// Что окно знает о курсе «Звукоредактор» сверх того, что говорит программа.
#[derive(Debug, Default)]
pub(crate) struct Board {
    /// Раздел «Преподаватель» открыт.
    pub(crate) teacher: bool,
    /// Когда открылось окно урока, которое было до «Начать урок». Новое окно — урок открылся,
    /// «Открываем MixPilot Studio…» больше не нужно.
    pub(crate) seen_run: Option<f64>,
    /// Ученик попросил вести курс на странице в браузере: окно отдаёт его ей до следующего
    /// запуска MixPilot.
    pub(crate) to_browser: bool,
}

/// Строка из мелких кусков с переносом: текст, ссылка.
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

/// Урок курса «Звукоредактор» из списка, выбранный на экране.
fn chosen(app: &StudentApp) -> Option<LessonListItem> {
    app.lessons
        .all()
        .iter()
        .find(|l| l.for_editor() && l.id == app.form.editor_lesson)
        .cloned()
}

/// Строка состояния курса: на месте ли MixPilot Studio и что с окном урока.
fn state_line(ui: &mut Ui, status: &Status) {
    let size = theme::body_size(ui.style()) - 1.5;
    let colored = |ui: &mut Ui, text: &str, color: Color32| {
        ui.add(Label::new(RichText::new(text).color(color).size(size)).wrap())
    };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        let exe = status.editor_exe.clone().unwrap_or_default();
        let response = if exe.found {
            colored(ui, "MixPilot Studio на месте", theme::ok())
        } else {
            colored(ui, "программы MixPilot Studio нет", theme::error())
        };
        if !exe.path.is_empty() {
            response.on_hover_text(&exe.path);
        }
        let Some(run) = &status.editor_run else {
            return;
        };
        if let Some(error) = &run.error {
            colored(
                ui,
                &format!("MixPilot Studio не запустился: {error}"),
                theme::error(),
            );
        } else if run.open() {
            let since = hhmm(run.started_at);
            colored(
                ui,
                &format!("открыт урок «{}» · {} · с {since}", run.title, run.student),
                theme::ok(),
            );
        } else {
            let at = hhmm(run.exited_at.unwrap_or(f64::NAN));
            colored(
                ui,
                &format!("окно урока «{}» ({}) закрыто в {at}", run.title, run.student),
                theme::text_faint(),
            );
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
/// задания из курсов, справа ученик, MixPilot Studio, «Преподаватель» и проверка.
pub(crate) fn start(app: &mut StudentApp, ui: &mut Ui, status: &Status, actions: &mut Vec<Action>) {
    let gate = status.sign_in().cloned();
    screens::page(ui, |ui| {
        journal::notice_box(app, ui, actions);
        screens::screen_head(
            ui,
            "MixPilot · Звукоредактор",
            "Монтаж, запись и сведение в MixPilot Studio, своём редакторе MixPilot. Задание, проверки и \
             подсказки — прямо в его окне.",
        );
        if let Some(exe) = status.editor_exe.as_ref().filter(|e| !e.found) {
            notice(ui, theme::warning(), |ui| {
                ui.add(
                    Label::new(format!(
                        "Программы MixPilot Studio нет: {}. Она ставится вместе с MixPilot: запусти установщик \
                         MixPilot ещё раз.",
                        exe.path
                    ))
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
            screens::tile(ui, "Редактор", |ui| state_line(ui, status));
            tools(app, ui, status, actions);
        });
    });
}

/// Плитка «Урок»: урок курса, решение преподавателя, режим и крупная «Начать урок».
fn lesson_tile(app: &mut StudentApp, ui: &mut Ui, status: &Status, signed: bool, actions: &mut Vec<Action>) {
    let open = status.editor_open();
    let exe_found = status.editor_exe.as_ref().is_some_and(|e| e.found);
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
            if lesson.own_reference {
                tinted(
                    ui,
                    "Решение преподавателя записано: проверки «как у преподавателя» считаются, «Показать \
                     решение» рисует его на ленте.",
                    theme::text_faint(),
                );
            } else {
                tinted(
                    ui,
                    "Решения преподавателя нет: проверки «как у преподавателя» не посчитаются, и «Обучение» на \
                     них остановится. Преподаватель записывает его в MixPilot Studio (как — в разделе \
                     «Преподаватель» справа).",
                    theme::warning(),
                );
            }
        }
        ui.add_space(8.0);
        regime_choice(app, ui);
        ui.add_space(10.0);
        let name = app.student_name();
        let usable = lesson.as_ref().is_some_and(|l| l.error.is_none());
        let (connected, busy, saving) = (app.connected, app.busy, app.saving);
        let can_start = connected && !busy && !saving && !name.is_empty() && usable && exe_found && !open;
        let text = if busy {
            "Открываем MixPilot Studio…"
        } else if signed && name.is_empty() {
            "Сначала войди через MChat"
        } else {
            "Начать урок"
        };
        let under = match status.editor_run.as_ref().filter(|_| open) {
            Some(run) => format!(
                "MixPilot Studio уже открыт с уроком «{}»: закончи урок в нём и закрой окно, потом начинай \
                 новый.",
                run.title
            ),
            None => "Урок откроется в окне MixPilot Studio: задание, галочки и «Проверить» — там. Проект \
                     ученика и отчёт MixPilot Studio сохранит сам."
                .to_string(),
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

/// Правая колонка под «Редактор»: свёрнутый «Преподаватель», проверка компьютера и радиосистемы,
/// страница в браузере и журнал.
fn tools(app: &mut StudentApp, ui: &mut Ui, status: &Status, actions: &mut Vec<Action>) {
    let connected = app.connected;
    let busy = app.busy;
    // раздел для преподавателя — свёрнутая плитка, пока её не открыли
    let teacher = app.editor.teacher;
    if screens::fold_tile(ui, "Преподаватель", teacher, |ui| {
        teacher_panel(ui, status)
    }) {
        app.editor.teacher = !teacher;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        if ui
            .add_enabled(
                connected && !busy,
                Button::new("Проверить компьютер").min_size(vec2(0.0, 30.0)),
            )
            .on_hover_text("MixPilot Studio, папка учеников, уроки")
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

/// Раздел «Преподаватель»: как записать решение урока в самом MixPilot Studio.
fn teacher_panel(ui: &mut Ui, status: &Status) {
    ui.vertical(|ui| {
        ui.label(RichText::new("Решение преподавателя").font(theme::strong(14.0)));
        let mut text = "Решение записывают в самом MixPilot Studio. Начни урок в режиме «Практика» и сделай \
                        задание так, как должно получиться у ученика. На последнем шаге нажми «Проверить», \
                        затем открой меню «Урок» → «Преподавателю: записать решение…». Studio положит \
                        reference.mixproj и reference.wav в папку урока: с этого момента проверки «как у \
                        преподавателя» считаются, а «Показать решение» рисует решение на ленте."
            .to_string();
        if status.teacher_pin {
            text.push_str(" Studio спросит PIN преподавателя.");
        }
        small(ui, text);
    });
}
