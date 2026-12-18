//! Задания из курсов MChat на первом экране, как у страницы ученика (`Courses.tsx` программы
//! MixPilot). В уроке курса на сайте может стоять «Практика в MixPilot»: пройти урок программы до
//! конца без жёстких ошибок. Сайт присылает курсы вошедшего ученика, где такая практика есть, с
//! прогрессом: здесь — процент курса и задания по порядку курса. Зачёт ставит сайт, окно только
//! показывает его ответ. «Выбрать» ставит урок в список «Урок» ниже.

use crate::app::{Action, StudentApp};
use crate::model::CheckStatus;
use crate::model::{Course, CourseTask, CoursesReply, LessonListItem};
use crate::screens::{small, tinted};
use crate::steps;
use chrono::{DateTime, Datelike, Local, TimeZone, Timelike};
use egui::{vec2, Align, Button, Label, Layout, RichText, Role, Sense, Ui, WidgetInfo};
use mixpilot_ui::theme;

/// Что окно знает о заданиях: чьи и какого изменения спрошены, что ответила программа.
#[derive(Debug, Default)]
pub(crate) struct Board {
    /// Чьи задания и какого изменения спрошены: (ученик, номер изменения).
    pub(crate) asked: Option<(String, u64)>,
    pub(crate) reply: Option<CoursesReply>,
    /// «Обновить» не вышло.
    pub(crate) error: Option<String>,
}

const MONTHS: [&str; 12] = [
    "января",
    "февраля",
    "марта",
    "апреля",
    "мая",
    "июня",
    "июля",
    "августа",
    "сентября",
    "октября",
    "ноября",
    "декабря",
];

fn local(iso: &str) -> Option<DateTime<Local>> {
    DateTime::parse_from_rfc3339(iso.trim())
        .ok()
        .map(|t| t.with_timezone(&Local))
}

/// «5 декабря» по часам компьютера.
pub(crate) fn day_month(iso: &str) -> String {
    local(iso).map_or_else(String::new, |t| {
        format!("{} {}", t.day(), MONTHS[t.month0() as usize])
    })
}

/// «5 декабря, 14:05» по часам компьютера.
pub(crate) fn when(iso: &str) -> String {
    local(iso).map_or_else(
        || iso.to_string(),
        |t| {
            format!(
                "{} {}, {:02}:{:02}",
                t.day(),
                MONTHS[t.month0() as usize],
                t.hour(),
                t.minute()
            )
        },
    )
}

/// «14:05» — время по часам компьютера; `ms` — мс с 1970 года.
pub(crate) fn hhmm(ms: f64) -> String {
    if !ms.is_finite() {
        return String::new();
    }
    Local
        .timestamp_millis_opt(ms as i64)
        .single()
        .map_or_else(String::new, |t| format!("{:02}:{:02}", t.hour(), t.minute()))
}

/// Название курса урока программы.
fn course_name(kind: Option<&str>) -> Option<&'static str> {
    match kind {
        Some("editor") => Some("Звукоредактор"),
        Some("operator") => Some("Звукооператор"),
        _ => None,
    }
}

/// Карточка «Задания из курсов MChat». `kind` — курс этого экрана: «Выбрать» есть у его уроков;
/// `None` — первый экран, выбирать там нечего. Ничего не показывает, пока сайт не ответил и когда
/// курсов с практикой нет.
pub(crate) fn card(app: &StudentApp, ui: &mut Ui, kind: Option<&str>, actions: &mut Vec<Action>) {
    let Some(status) = &app.status else {
        return;
    };
    let Some((who, state)) = status
        .sign_in()
        .and_then(|a| Some((a.active.as_ref()?, a.courses?)))
    else {
        return;
    };
    let reply = app
        .courses
        .reply
        .as_ref()
        .filter(|r| r.user_id.as_deref() == Some(who.user_id.as_str()));
    let Some(list) = reply.and_then(|r| r.list.as_ref()) else {
        if state.checking && !state.known {
            ui.horizontal(|ui| {
                ui.spinner();
                small(ui, "Узнаю задания из курсов MChat…");
            });
            ui.add_space(8.0);
        }
        return;
    };
    if list.is_empty() {
        return;
    }
    let lessons = app.lessons.all();
    theme::tile_frame()
        .inner_margin(egui::Margin::symmetric(18, 16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Задания из курсов MChat").font(theme::strong(crate::screens::TILE_TITLE)),
                );
                let at = if state.checking {
                    "обновляю…".to_string()
                } else {
                    reply
                        .and_then(|r| r.at)
                        .map(|at| format!("на {}", hhmm(at)))
                        .unwrap_or_default()
                };
                small(ui, at);
                if ui
                    .add_enabled(app.connected && !state.checking, egui::Link::new("обновить"))
                    .on_hover_text("спросить MChat заново: тест или задание на сайте тоже закрывают уроки курса")
                    .clicked()
                {
                    actions.push(Action::RefreshCourses);
                }
            });
            for course in list {
                ui.add_space(6.0);
                course_block(app, ui, course, lessons, kind, actions);
            }
            ui.add_space(6.0);
            small(
                ui,
                "Задание сдано, когда урок MixPilot пройден до конца без жёстких ошибок, в любом режиме. Урок курса \
                 закрывается, когда сделано всё, что он требует: практика, а ещё тест или задание на сайте, если они \
                 там есть.",
            );
            if let Some(error) = &app.courses.error {
                tinted(ui, error, theme::error());
            }
        });
    ui.add_space(10.0);
}

/// Ссылка на страницу сайта, если она есть, а иначе просто текст.
fn site_link(ui: &mut Ui, text: RichText, url: Option<&str>, actions: &mut Vec<Action>) {
    match url {
        Some(url) => {
            if ui.link(text.color(theme::accent())).on_hover_text(url).clicked() {
                actions.push(Action::OpenSite(url.to_string()));
            }
        }
        None => {
            ui.label(text);
        }
    }
}

fn course_block(
    app: &StudentApp,
    ui: &mut Ui,
    course: &Course,
    lessons: &[LessonListItem],
    kind: Option<&str>,
    actions: &mut Vec<Action>,
) {
    let percent = course.progress.percent.clamp(0.0, 100.0);
    ui.horizontal_wrapped(|ui| {
        site_link(
            ui,
            RichText::new(&course.title).font(theme::strong(14.0)),
            course.url.as_deref(),
            actions,
        );
        if course.completed {
            steps::mark(ui, CheckStatus::Ok);
            tinted(ui, "курс пройден", theme::ok());
        } else {
            small(
                ui,
                format!(
                    "{} из {} уроков курса · {} %",
                    course.progress.done,
                    course.progress.total,
                    percent.round()
                ),
            );
        }
    });
    // полоска прогресса курса
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
    response.widget_info(|| {
        WidgetInfo::labeled(
            Role::ProgressIndicator,
            true,
            format!("Курс «{}»: пройдено {} %", course.title, percent.round()),
        )
    });
    ui.painter().rect_filled(rect, 3.0, theme::well());
    let mut done = rect;
    done.set_width(rect.width() * (percent / 100.0) as f32);
    ui.painter().rect_filled(
        done,
        3.0,
        if course.completed {
            theme::ok()
        } else {
            theme::accent()
        },
    );
    for task in &course.practice {
        task_row(app, ui, task, lessons, kind, actions);
    }
}

fn task_row(
    app: &StudentApp,
    ui: &mut Ui,
    task: &CourseTask,
    lessons: &[LessonListItem],
    kind: Option<&str>,
    actions: &mut Vec<Action>,
) {
    let local = lessons.iter().find(|l| l.id == task.lesson);
    let name = local
        .map(|l| l.title.clone())
        .or_else(|| task.title.clone())
        .unwrap_or_else(|| task.lesson.clone());
    ui.horizontal(|ui| {
        let mark = match task.state.as_str() {
            "passed" => CheckStatus::Ok,
            "locked" => CheckStatus::Pending,
            _ => CheckStatus::Watching,
        };
        steps::mark(ui, mark);
        ui.vertical(|ui| {
            ui.set_width((ui.available_width() - 190.0).max(160.0));
            ui.add(Label::new(RichText::new(&name).font(theme::strong(13.5))).wrap());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let size = theme::body_size(ui.style()) - 1.5;
                ui.label(
                    RichText::new("урок курса: ")
                        .color(theme::text_faint())
                        .size(size),
                );
                site_link(
                    ui,
                    RichText::new(&task.course_lesson.title).size(size),
                    task.course_lesson.url.as_deref(),
                    actions,
                );
                if task.state == "locked" {
                    ui.label(
                        RichText::new(" · он ещё закрыт, но практику можно сдать заранее")
                            .color(theme::text_faint())
                            .size(size),
                    );
                }
            });
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.set_max_width(190.0);
            if task.state == "passed" {
                let at = task
                    .passed_at
                    .as_deref()
                    .map(|at| format!(" {}", day_month(at)))
                    .unwrap_or_default();
                tinted(ui, format!("сдано{at}"), theme::ok());
                return;
            }
            let Some(local) = local else {
                tinted(
                    ui,
                    "этого урока нет в этой версии MixPilot — обнови программу",
                    theme::warning(),
                );
                return;
            };
            if local.error.is_some() {
                tinted(ui, "урок с ошибкой на этом компьютере", theme::warning());
            } else if kind.is_none() || local.kind.as_deref().unwrap_or("operator") != kind.unwrap_or("") {
                if let Some(course) = course_name(local.kind.as_deref().or(Some("operator"))) {
                    small(ui, format!("курс «{course}»"));
                }
            } else if local.id
                == *if local.for_editor() {
                    &app.form.editor_lesson
                } else {
                    &app.form.lesson
                }
            {
                small(ui, "выбран ниже");
            } else {
                let pick = ui.add_enabled(!app.busy, Button::new("Выбрать"));
                pick.widget_info(|| WidgetInfo::labeled(Role::Button, !app.busy, format!("Выбрать: {name}")));
                if pick.clicked() {
                    actions.push(Action::PickLesson(local.id.clone()));
                }
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_in_words() {
        // полдень по Гринвичу — тот же день в любом часовом поясе от −11 до +11
        assert_eq!(day_month("2026-12-05T12:00:00Z"), "5 декабря");
        assert_eq!(day_month("не дата"), "");
        assert!(when("2026-03-08T12:00:00.000Z").starts_with("8 марта, "));
        assert_eq!(when("вчера"), "вчера");
        assert_eq!(hhmm(f64::NAN), "");
        assert_eq!(hhmm(0.0).len(), 5);
    }
}
