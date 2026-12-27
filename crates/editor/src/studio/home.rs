//! Начальный экран: уроки курса слева, свои проекты и задания из MChat справа.
//!
//! Экран ничего не хранит и не решает: показывает то, что ему дали ([`View`]), и возвращает, что
//! нажали ([`Act`]).

use super::course::{Course, Entry, Solution};
use super::recent::Project;
use super::results::{Attempt, Results};
use super::shell::{Act, Window};
use super::windows;
use crate::autosave::Leftover;
use mixpilot_editor_lesson::session::Regime;
use mixpilot_mchat::account::Current;
use mixpilot_mchat::courses::{self, TaskState};
use mixpilot_mchat::media::{Media, Phase as Loading};
use mixpilot_mchat::outbox::Queue;
use mixpilot_mchat::text;
use mixpilot_mchat::update::Update;
use mixpilot_mchat::upload::Sending;
use mixpilot_ui::page::{
    columns, large, muted, notice, page, plural, primary, progress_line, screen_head, segmented, small, tile,
    tinted,
};
use mixpilot_ui::{markdown, people, theme};

use egui::text::{LayoutJob, TextWrapping};
use egui::{
    pos2, vec2, Button, Color32, Frame, Label, Margin, Rect, Response, RichText, Role, Sense, Stroke, Ui,
    WidgetInfo,
};
use std::path::Path;

/// Доля ширины экрана под уроки.
const LESSONS_SHARE: f32 = 0.6;
/// Высота строки урока и строки проекта.
const LESSON_ROW: f32 = 30.0;
const PROJECT_ROW: f32 = 44.0;
/// Главная кнопка раскрытого урока.
const LARGE: egui::Vec2 = vec2(150.0, 34.0);
/// Место под отметку «пройдено» в начале строки урока.
const MARK: f32 = 18.0;

/// Что экран показывает.
pub(super) struct View<'a> {
    pub person: &'a Current,
    pub course: &'a Course,
    pub results: &'a Results,
    /// Урок, который раскрыт в списке.
    pub chosen: Option<&'a str>,
    pub regime: Regime,
    /// Записи раскрытого урока, которых на этом компьютере нет.
    pub absent: &'a [String],
    /// Папка решений преподавателя, записанных на этом компьютере.
    pub solutions: &'a Path,
    pub media: &'a Media,
    /// Последние проекты человека.
    pub recent: &'a [Project],
    /// Проект без файла, который остался после сбоя.
    pub leftover: Option<&'a Leftover>,
    /// Курсы из MChat. `None` — сайт ещё не сказал.
    pub courses: Option<&'a [courses::Course]>,
    /// Раздел «Обучение» человеку закрыт.
    pub closed: bool,
    pub sending: &'a Sending,
    /// Что журнал знает о чате с ИИ, если он человеку открыт.
    pub chat: Option<&'a str>,
    pub queue: &'a Queue,
    pub update: &'a Update,
    /// Что не вышло в прошлый раз: урок не начался, проект не открылся.
    pub trouble: Option<&'a str>,
    pub about: &'a str,
    pub theme: theme::Choice,
}

/// Отметка урока в списке.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    /// Не начинали.
    Empty,
    /// Занимались, но до конца не дошли или остались ошибки.
    Tried,
    Passed,
    /// Урок курса ещё закрыт.
    Locked,
}

pub(super) fn show(ui: &mut Ui, view: &View, acts: &mut Vec<Act>) {
    windows::bar(ui, |ui| {
        windows::help(ui, view.about, acts);
        look(ui, view.theme, acts);
        person(ui, view.person, acts);
        waiting(ui, view.queue);
        windows::update_button(ui, view.update, acts);
    });
    egui::CentralPanel::default()
        .frame(Frame::NONE.fill(theme::window()))
        .show(ui, |ui| {
            page(ui, |ui| {
                let name = view.person.display_name.split_whitespace().next().unwrap_or_default();
                screen_head(ui, &format!("Здравствуйте, {name}!"), "Урок курса или свой проект");
                if let Some(trouble) = view.trouble {
                    windows::trouble(ui, trouble, acts);
                }
                if view.closed {
                    notice(ui, theme::warning(), |ui| {
                        ui.add(
                            Label::new(
                                "В MChat вам закрыт раздел «Обучение». Заниматься можно, но сайт не примет итоги \
                                 уроков. Попросите преподавателя открыть доступ.",
                            )
                            .wrap(),
                        );
                    });
                    ui.add_space(10.0);
                }
                windows::updated_notice(ui, view.update, acts);
                windows::journal_notice(ui, view.sending, view.chat, acts);
                columns(ui, LESSONS_SHARE, |ui, side| {
                    if side == 0 {
                        lessons(ui, view, acts);
                    } else {
                        projects(ui, view, acts);
                        tasks(ui, view, acts);
                        recordings(ui, view, acts);
                    }
                });
            });
        });
}

// ---------------------------------------------------------------- верхняя строка

/// Тема окна: одна на все окна MixPilot.
fn look(ui: &mut Ui, now: theme::Choice, acts: &mut Vec<Act>) {
    ui.menu_button("Оформление", |ui| {
        for choice in theme::Choice::ALL {
            if theme::radio(ui, now == choice, choice.title()).clicked() {
                ui.close();
                acts.push(Act::Theme(choice));
            }
        }
    });
}

/// Кто занимается: имя с меню «сменить» и «выйти и забыть».
fn person(ui: &mut Ui, person: &Current, acts: &mut Vec<Act>) {
    ui.menu_button(&person.display_name, |ui| {
        if let Some(nick) = &person.username {
            small(ui, format!("@{nick} в MChat"));
        }
        if ui.button("Сменить человека").clicked() {
            ui.close();
            acts.push(Act::SignOut);
        }
        if ui.button("Выйти и забыть на этом компьютере…").clicked() {
            ui.close();
            acts.push(Act::Show(Window::Forget {
                user: person.user_id.clone(),
                name: person.display_name.clone(),
            }));
        }
    });
    people::avatar(ui, &person.display_name, 26.0);
}

/// Итоги, которые ещё не ушли в MChat.
fn waiting(ui: &mut Ui, queue: &Queue) {
    if queue.pending == 0 || (queue.offline.is_empty() && queue.waiting == 0) {
        return;
    }
    let why = if queue.waiting > 0 {
        "Итоги ждут, пока их человек войдёт через MChat заново: этот компьютер отключили от него на сайте."
            .into()
    } else {
        format!("Итоги ждут связи с MChat и уйдут сами: {}.", queue.offline)
    };
    ui.label(RichText::new(format!("Ждёт отправки: {}", queue.pending)).color(theme::warning()))
        .on_hover_text(why);
}

// ---------------------------------------------------------------- уроки

/// Задания курсов, которые закрывает урок.
fn tasks_of<'a>(
    courses: Option<&'a [courses::Course]>,
    lesson: &'a str,
) -> impl Iterator<Item = &'a courses::Task> {
    courses
        .unwrap_or_default()
        .iter()
        .flat_map(|course| &course.tasks)
        .filter(move |task| task.lesson == lesson)
}

/// Урок пройден: на этом компьютере или, по словам сайта, где-то ещё.
pub(super) fn passed(results: &Results, courses: Option<&[courses::Course]>, lesson: &str) -> bool {
    results.passed(lesson) || tasks_of(courses, lesson).any(|task| task.state == TaskState::Passed)
}

fn mark_of(view: &View, lesson: &str) -> Mark {
    let mut tasks = tasks_of(view.courses, lesson).peekable();
    let locked = tasks.peek().is_some() && tasks.all(|task| task.state == TaskState::Locked);
    if passed(view.results, view.courses, lesson) {
        Mark::Passed
    } else if view.results.last(lesson).is_some() {
        Mark::Tried
    } else if locked {
        Mark::Locked
    } else {
        Mark::Empty
    }
}

fn lessons(ui: &mut Ui, view: &View, acts: &mut Vec<Act>) {
    tile(ui, "Курс «Звукоредактор»", |ui| {
        if let Some(problem) = &view.course.problem {
            tinted(ui, problem, theme::error());
            small(
                ui,
                "Уроки ставятся вместе с программой. Установите Studio заново: скачанный установщик вернёт их на место.",
            );
            return;
        }
        let total = view.course.entries.len();
        let passed = view
            .course
            .entries
            .iter()
            .filter(|entry| mark_of(view, &entry.id) == Mark::Passed)
            .count();
        let word = plural(total, "урока", "уроков", "уроков");
        muted(ui, format!("Пройдено {passed} из {total} {word}"));
        ui.add_space(2.0);
        let part = passed as f32 / total.max(1) as f32;
        progress_line(ui, part, theme::ok(), "Пройдено уроков");
        for (module, entries) in view.course.modules() {
            ui.add_space(10.0);
            if !module.is_empty() {
                ui.label(
                    RichText::new(module)
                        .font(theme::strong(14.0))
                        .color(theme::text_dim()),
                );
            }
            for entry in entries {
                lesson(ui, view, entry, acts);
            }
        }
    });
}

/// Урок в списке. Раскрытый показывает описание, режим и «Начать урок».
fn lesson(ui: &mut Ui, view: &View, entry: &Entry, acts: &mut Vec<Act>) {
    let open = view.chosen == Some(entry.id.as_str());
    let (fill, edge) = if open {
        (theme::accent_tint(), Stroke::new(1.0, theme::accent()))
    } else {
        (Color32::TRANSPARENT, Stroke::new(1.0, Color32::TRANSPARENT))
    };
    Frame::NONE
        .fill(fill)
        .stroke(edge)
        .corner_radius(theme::RADIUS)
        .inner_margin(Margin::symmetric(10, if open { 8 } else { 2 }))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mark = mark_of(view, &entry.id);
            if lesson_row(ui, entry, mark, view.results.last(&entry.id), open).clicked() {
                acts.push(Act::Choose(entry.id.clone()));
            }
            if open {
                Frame::NONE
                    .inner_margin(Margin {
                        left: (MARK + 10.0) as i8,
                        right: 6,
                        top: 2,
                        bottom: 4,
                    })
                    .show(ui, |ui| details(ui, view, entry, acts));
            }
        });
}

/// Строка урока: отметка, номер и название, справа — чем кончилось прошлое занятие.
fn lesson_row(ui: &mut Ui, entry: &Entry, mark: Mark, last: Option<&Attempt>, open: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), LESSON_ROW), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, open, &entry.title));
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = ui.painter();
    if response.hovered() && !open {
        painter.rect_filled(
            rect.expand2(vec2(10.0, 0.0)),
            theme::RADIUS,
            theme::button_hover(),
        );
    }
    if response.has_focus() {
        painter.rect_stroke(
            rect.expand2(vec2(10.0, 0.0)),
            theme::RADIUS,
            Stroke::new(2.0, theme::accent()),
            egui::StrokeKind::Inside,
        );
    }
    paint_mark(painter, pos2(rect.left() + MARK / 2.0, rect.center().y), mark);
    let (note, color) = match (mark, last) {
        (Mark::Passed, _) => ("пройден", theme::ok()),
        (Mark::Tried, Some(last)) if last.completed => ("есть ошибки", theme::warning()),
        (Mark::Tried, _) => ("не до конца", theme::warning()),
        (Mark::Locked, _) => ("в курсе ещё закрыт", theme::text_faint()),
        (Mark::Empty, _) if entry.trouble.is_some() => ("не открывается", theme::error()),
        (Mark::Empty, _) => ("", theme::text_faint()),
    };
    let size = theme::body_size(ui.style());
    let note = painter.layout_no_wrap(note.into(), egui::FontId::proportional(size - 1.5), color);
    let right = rect.right() - note.size().x;
    let ink = if mark == Mark::Locked {
        theme::text_dim()
    } else {
        theme::text()
    };
    let mut left = rect.left() + MARK + 10.0;
    if entry.order < 1000.0 {
        let number = painter.layout_no_wrap(
            entry.order.to_string(),
            egui::FontId::proportional(size),
            theme::text_faint(),
        );
        let place = pos2(left, rect.center().y - number.size().y / 2.0);
        left += number.size().x.max(20.0) + 8.0;
        painter.galley(place, number, theme::text_faint());
    }
    let font = if open {
        theme::strong(size + 1.0)
    } else {
        egui::FontId::proportional(size + 0.5)
    };
    let title = one_line(ui, &entry.title, font, ink, right - left - 12.0);
    painter.galley(pos2(left, rect.center().y - title.size().y / 2.0), title, ink);
    painter.galley(pos2(right, rect.center().y - note.size().y / 2.0), note, color);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Текст в одну строку не шире `width`: что не влезло, заменяется многоточием.
fn one_line(
    ui: &Ui,
    text: &str,
    font: egui::FontId,
    color: Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = TextWrapping::truncate_at_width(width.max(40.0));
    ui.painter().layout_job(job)
}

/// Отметка урока, нарисованная линиями.
fn paint_mark(painter: &egui::Painter, center: egui::Pos2, mark: Mark) {
    let radius = 7.5;
    match mark {
        Mark::Passed => {
            painter.circle_filled(center, radius, theme::ok());
            let points = [vec2(-3.4, 0.2), vec2(-1.0, 2.7), vec2(3.6, -2.5)];
            let points = points.map(|shift| center + shift).to_vec();
            painter.line(points, Stroke::new(1.8, theme::tile()));
        }
        Mark::Tried => {
            painter.circle_stroke(center, radius - 0.75, Stroke::new(1.5, theme::warning()));
            painter.circle_filled(center, 3.0, theme::warning());
        }
        Mark::Empty => {
            painter.circle_stroke(center, radius - 0.75, Stroke::new(1.5, theme::field_edge()));
        }
        Mark::Locked => {
            // замок: дужка и корпус
            let ink = Stroke::new(1.5, theme::text_faint());
            let body = Rect::from_center_size(center + vec2(0.0, 2.5), vec2(10.0, 7.5));
            painter.rect_filled(body, 1.5, theme::text_faint());
            let arc: Vec<egui::Pos2> = (0..=12)
                .map(|step| {
                    let angle = std::f32::consts::PI * (1.0 + step as f32 / 12.0);
                    center + vec2(3.2 * angle.cos(), -2.0 + 3.6 * angle.sin())
                })
                .collect();
            painter.line(arc, ink);
        }
    }
}

/// Раскрытый урок: о чём он, как его проходить и чем кончилось прошлое занятие.
fn details(ui: &mut Ui, view: &View, entry: &Entry, acts: &mut Vec<Act>) {
    if let Some(trouble) = &entry.trouble {
        tinted(ui, trouble, theme::error());
        return;
    }
    if !entry.description.is_empty() {
        markdown::show(ui, &entry.description);
        ui.add_space(2.0);
    }
    small(ui, format!("Шагов: {}", entry.steps));
    if let Some(last) = view.results.last(&entry.id) {
        last_attempt(ui, last, acts);
    }
    ui.add_space(6.0);
    let mut regime = view.regime;
    let options = Regime::ALL.map(|regime| (regime, regime.title()));
    if segmented(ui, &mut regime, &options, true) {
        acts.push(Act::Regime(regime));
    }
    small(ui, regime.about());
    match entry.solution(Some(view.solutions)) {
        Solution::Fine => {}
        Solution::Missing(note) => {
            ui.add_space(4.0);
            tinted(ui, note, theme::warning());
        }
        Solution::Own => {
            ui.add_space(4.0);
            small(ui, "Решение преподавателя записано на этом компьютере.");
        }
    }
    ui.add_space(8.0);
    if view.absent.is_empty() {
        if ui.add(large("Начать урок", LARGE)).clicked() {
            acts.push(Act::Start(entry.id.clone()));
        }
    } else {
        fetch(ui, view, acts);
    }
}

/// Чем кончилось прошлое занятие, со ссылкой на его отчёт.
fn last_attempt(ui: &mut Ui, last: &Attempt, acts: &mut Vec<Act>) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let word = if last.passed {
            "пройден"
        } else if last.completed {
            "пройден до конца, но есть ошибки"
        } else {
            "пройден не до конца"
        };
        small(
            ui,
            format!(
                "Прошлое занятие {}: {word}, проверок выполнено {} из {}. ",
                text::when(last.started_ms),
                last.ok,
                last.total
            ),
        );
        if let Some(report) = &last.report {
            let words = RichText::new("Открыть отчёт").size(theme::body_size(ui.style()) - 1.5);
            if ui.link(words).clicked() {
                acts.push(Act::OpenFile(report.clone()));
            }
        }
    });
}

/// Записи к уроку ещё нет: скачать её.
fn fetch(ui: &mut Ui, view: &View, acts: &mut Vec<Act>) {
    let media = view.media;
    let absent = view.absent.len();
    let need = plural(absent, "нужна запись", "нужны записи", "нужны записи");
    if matches!(media.phase, Loading::Downloading | Loading::Stopping) {
        loading(ui, media, acts);
        return;
    }
    let missing = media.missing(Some(view.absent));
    if missing.files == absent {
        muted(ui, format!("К уроку {need}: {}.", text::size(missing.bytes)));
        if ui.add(large("Скачать запись", LARGE)).clicked() {
            acts.push(Act::Download(Some(view.absent.to_vec())));
        }
    } else if !media.enabled {
        tinted(
            ui,
            format!("К уроку {need}, а скачивание записей выключено в настройках (config.json: mediaUrl)."),
            theme::warning(),
        );
    } else if media.phase == Loading::Checking {
        ui.horizontal(|ui| {
            ui.spinner();
            muted(ui, format!("К уроку {need}. Узнаю её размер…"));
        });
    } else {
        let why = if media.check_error.is_empty() {
            "в хранилище её нет".to_string()
        } else {
            media.check_error.clone()
        };
        tinted(
            ui,
            format!("К уроку {need}, но скачать её сейчас нельзя: {why}."),
            theme::warning(),
        );
        if ui.button("Попробовать ещё раз").clicked() {
            acts.push(Act::CheckMedia);
        }
    }
    if !media.error.is_empty() {
        tinted(ui, &media.error, theme::error());
    }
}

/// Записи качаются: сколько уже, с какой скоростью, «Остановить».
fn loading(ui: &mut Ui, media: &Media, acts: &mut Vec<Act>) {
    let mut words = format!(
        "Скачиваю записи: {} из {}",
        text::size(media.done),
        text::size(media.need)
    );
    if !media.retry.is_empty() {
        words += &format!(" · связь прервалась, повтор через {}", media.retry);
    } else if media.speed > 0 {
        words += &format!(" · {}/с", text::size(media.speed));
    }
    muted(ui, words);
    progress_line(ui, media.progress(), theme::accent(), "Скачивание записей");
    ui.add_space(4.0);
    let stopping = media.phase == Loading::Stopping;
    let word = if stopping {
        "Останавливаю…"
    } else {
        "Остановить"
    };
    if ui.add_enabled(!stopping, Button::new(word)).clicked() {
        acts.push(Act::StopDownload);
    }
}

// ---------------------------------------------------------------- свои проекты

fn projects(ui: &mut Ui, view: &View, acts: &mut Vec<Act>) {
    tile(ui, "Свои проекты", |ui| {
        muted(ui, "Монтаж и обработка своих записей, без урока.");
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let least = vec2(0.0, 32.0);
            if ui.add(Button::new("Новый проект").min_size(least)).clicked() {
                acts.push(Act::NewProject);
            }
            if ui.add(Button::new("Открыть проект…").min_size(least)).clicked() {
                acts.push(Act::OpenProject(None));
            }
        });
        if let Some(copy) = view.leftover {
            ui.add_space(6.0);
            leftover(ui, copy, acts);
        }
        if view.recent.is_empty() {
            return;
        }
        ui.add_space(8.0);
        ui.label(
            RichText::new("Недавние")
                .font(theme::strong(13.5))
                .color(theme::text_dim()),
        );
        for project in view.recent {
            project_row(ui, project, acts);
        }
    });
}

/// После сбоя остался проект, который ни разу не сохраняли.
fn leftover(ui: &mut Ui, copy: &Leftover, acts: &mut Vec<Act>) {
    notice(ui, theme::warning(), |ui| {
        ui.add(
            Label::new(format!(
                "Studio в прошлый раз закрылась сама. Проект, который вы не успели сохранить, цел: копия от {}.",
                copy.when()
            ))
            .wrap(),
        );
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            if ui.add(primary("Вернуть проект")).clicked() {
                acts.push(Act::Restore);
            }
            if ui.button("Удалить копию").clicked() {
                acts.push(Act::DropCopy);
            }
        });
    });
}

/// Недавний проект: имя, где лежит и когда открывали. Крестик убирает его из списка.
fn project_row(ui: &mut Ui, project: &Project, acts: &mut Vec<Act>) {
    let name = project.name();
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), PROJECT_ROW), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Открыть проект «{name}»")));
    let painter = ui.painter().clone();
    if response.hovered() {
        painter.rect_filled(rect.expand2(vec2(8.0, 0.0)), theme::RADIUS, theme::button_hover());
    }
    let size = theme::body_size(ui.style());
    let cross = Rect::from_center_size(pos2(rect.right() - 12.0, rect.center().y), vec2(24.0, 24.0));
    let drop = ui.interact(cross, response.id.with("cross"), Sense::click());
    drop.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Убрать «{name}» из недавних")));
    if response.hovered() || drop.hovered() || drop.has_focus() {
        let ink = Stroke::new(
            1.5,
            if drop.hovered() {
                theme::text()
            } else {
                theme::text_faint()
            },
        );
        let (c, d) = (cross.center(), 4.0);
        painter.line_segment([c + vec2(-d, -d), c + vec2(d, d)], ink);
        painter.line_segment([c + vec2(-d, d), c + vec2(d, -d)], ink);
    }
    let when = painter.layout_no_wrap(
        text::when(project.at),
        egui::FontId::proportional(size - 1.5),
        theme::text_faint(),
    );
    let when_left = cross.left() - 8.0 - when.size().x;
    let title = one_line(
        ui,
        &name,
        theme::strong(size + 0.5),
        theme::text(),
        when_left - rect.left() - 12.0,
    );
    let folder = project
        .path
        .parent()
        .unwrap_or(Path::new(""))
        .display()
        .to_string();
    let place = one_line(
        ui,
        &folder,
        egui::FontId::proportional(size - 1.5),
        theme::text_dim(),
        cross.left() - rect.left() - 8.0,
    );
    let top = rect.center().y - (title.size().y + place.size().y) / 2.0;
    painter.galley(pos2(when_left, top + 1.0), when, theme::text_faint());
    let below = top + title.size().y;
    painter.galley(pos2(rect.left(), top), title, theme::text());
    painter.galley(pos2(rect.left(), below), place, theme::text_dim());
    if drop
        .on_hover_text("Убрать из списка. Файл проекта останется на диске.")
        .clicked()
    {
        acts.push(Act::ForgetProject(project.path.clone()));
    } else if response
        .on_hover_text(project.path.display().to_string())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        acts.push(Act::OpenProject(Some(project.path.clone())));
    }
}

// ---------------------------------------------------------------- задания из MChat и записи

/// Курсы MChat, в которых есть уроки этой программы.
fn tasks(ui: &mut Ui, view: &View, acts: &mut Vec<Act>) {
    let ours = |course: &&courses::Course| {
        course
            .tasks
            .iter()
            .any(|task| view.course.entry(&task.lesson).is_some())
    };
    let courses: Vec<&courses::Course> = view.courses.unwrap_or_default().iter().filter(ours).collect();
    if courses.is_empty() {
        return;
    }
    tile(ui, "Задания из курсов MChat", |ui| {
        for (number, course) in courses.iter().enumerate() {
            if number > 0 {
                ui.add_space(8.0);
            }
            ui.add(Label::new(RichText::new(&course.title).font(theme::strong(14.5))).wrap());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let state = if course.completed {
                    "Курс пройден. ".to_string()
                } else {
                    format!("Пройдено {} из {} уроков курса. ", course.done, course.total)
                };
                small(ui, state);
                if let Some(url) = &course.url {
                    let words = RichText::new("Открыть курс").size(theme::body_size(ui.style()) - 1.5);
                    if ui.link(words).clicked() {
                        acts.push(Act::OpenUrl(url.clone()));
                    }
                }
            });
            progress_line(ui, course.percent as f32 / 100.0, theme::ok(), "Пройдено в курсе");
            ui.add_space(4.0);
            for task in &course.tasks {
                let Some(entry) = view.course.entry(&task.lesson) else {
                    continue;
                };
                task_row(ui, task, entry, acts);
            }
        }
    });
}

/// Задание курса: какой урок пройти. Щелчок раскрывает урок в списке слева.
fn task_row(ui: &mut Ui, task: &courses::Task, entry: &Entry, acts: &mut Vec<Act>) {
    let mark = match task.state {
        TaskState::Passed => Mark::Passed,
        TaskState::Open => Mark::Empty,
        TaskState::Locked => Mark::Locked,
    };
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(MARK, 20.0), Sense::hover());
        paint_mark(ui.painter(), rect.center(), mark);
        let words = match task.state {
            TaskState::Passed => format!("{}: сдано", entry.title),
            TaskState::Open => entry.title.clone(),
            TaskState::Locked => format!("{}: урок курса ещё закрыт", entry.title),
        };
        let link = ui
            .add(egui::Link::new(words))
            .on_hover_text(format!("Закроет в курсе урок «{}»", task.course_lesson));
        if link.clicked() {
            acts.push(Act::Choose(entry.id.clone()));
        }
    });
}

/// Записи, которых ещё нет: скачать все заранее.
fn recordings(ui: &mut Ui, view: &View, acts: &mut Vec<Act>) {
    let media = view.media;
    let wanted: Vec<String> = view
        .course
        .entries
        .iter()
        .flat_map(|entry| entry.recordings.iter().cloned())
        .collect();
    let missing = media.missing(Some(&wanted));
    let busy = matches!(media.phase, Loading::Downloading | Loading::Stopping);
    if !media.enabled || (missing.files == 0 && !busy) {
        return;
    }
    tile(ui, "Записи к урокам", |ui| {
        if busy {
            loading(ui, media, acts);
            return;
        }
        let files = plural(missing.files, "запись", "записи", "записей");
        muted(
            ui,
            format!(
                "Не скачано: {} {files}, {}. Их можно качать перед каждым уроком или взять все сразу, пока есть интернет.",
                missing.files,
                text::size(missing.bytes)
            ),
        );
        if ui.button("Скачать все").clicked() {
            acts.push(Act::Download(Some(wanted)));
        }
        if !media.error.is_empty() {
            tinted(ui, &media.error, theme::error());
        }
    });
}
