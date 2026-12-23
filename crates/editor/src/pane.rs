//! Панель урока: задание, проверки, «Проверить», подсказки, тесты, итог.
//!
//! Панель ничего не решает сама: она показывает занятие ([`LessonRun`]) и возвращает, что нажали.
//! Нажатия выполняет окно (`app.rs`): им нужен редактор, а некоторым и вопрос ученику.

use crate::editor::{db_text, Editor};
use crate::lesson::{without_solution, Awaiting, LessonRun, Queued, Stage, REFERENCE_BUSY};
use crate::outer::Delivery;
use crate::prefs::{self, LESSON_TEXT};
use crate::{markdown, theme};
use egui::{
    pos2, vec2, Align, Button, ColorImage, Layout, Response, RichText, Role, Sense, Stroke, TextureHandle,
    TextureOptions, Ui, WidgetInfo,
};
use mixpilot_editor_core::{format_clock, Time};
use mixpilot_editor_lesson::session::{
    failed_checks, CheckState, LessonSession, QuizState, Regime, ResultState, Status, StepState,
};
use mixpilot_editor_lesson::{fmt, ghost};
use mixpilot_editor_lesson::{Lesson, Severity};
use mixpilot_ui::page;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

mod chats;
mod tour;

pub use chats::HintKey;

/// Ширина, до которой уменьшается схема для панели. Экран уменьшает картинки грубо, поэтому
/// мелкая копия готовится заранее и плавно.
const SMALL_WIDTH: u32 = 880;

/// Что нажали на панели.
#[derive(Debug, Clone, PartialEq)]
pub enum PaneAction {
    Regime(Regime),
    Start,
    /// Урок подсказками: после объяснений шага на экране появилось его задание.
    OpenTask,
    Check,
    Hint,
    /// Показать решение преподавателя на ленте или убрать его.
    Solution(bool),
    Next,
    AnswerStepQuiz(Vec<Option<usize>>),
    AnswerQuiz(Vec<Option<usize>>),
    /// Закончить урок раньше последнего шага: окно сначала переспросит.
    Finish,
    /// Вернуться в проект урока, когда открыт другой.
    OpenProject,
    OpenReport,
    OpenFolder,
    Again,
    Close,
}

/// Схема шага: мелкая копия для панели и полная для отдельного окна.
struct Picture {
    small: TextureHandle,
    full: TextureHandle,
}

/// Размер текста урока: во сколько раз он крупнее текста остального окна.
#[derive(Debug, Clone, Copy, PartialEq)]
struct TextScale(f32);

impl Default for TextScale {
    fn default() -> TextScale {
        TextScale(prefs::LESSON_TEXT_DEFAULT)
    }
}

#[derive(Default)]
pub struct Pane {
    /// Шаг, к которому относится то, что выбрано ниже.
    step: Option<usize>,
    slide: usize,
    step_answers: Vec<Option<usize>>,
    quiz_answers: Vec<Option<usize>>,
    /// Мини-тест шага показан: «Дальше» нажали раньше, чем на него ответили.
    quiz_open: bool,
    /// Мини-тест только что открыли: панель прокручивается к нему.
    quiz_fresh: bool,
    /// Сколько подсказок шага уже показано: к новой панель прокручивается.
    hints_seen: usize,
    /// Решение преподавателя было показано в прошлом кадре: к только что показанному панель
    /// прокручивается.
    solution_seen: bool,
    /// Открытая теория: заголовок окна и текст.
    theory: Option<(String, String)>,
    /// Схема, открытая в полный размер.
    zoomed: Option<PathBuf>,
    pictures: HashMap<PathBuf, Option<Picture>>,
    /// Размер текста урока: кнопки «A−» и «A+» вверху панели.
    text: TextScale,
    /// Урок подсказками: какая подсказка шага всплыла — объяснение с этим номером или, когда
    /// объяснения кончились, задание.
    tour_at: usize,
    /// Урок подсказками: ученик убрал подсказку, чтобы она не мешала.
    tour_hidden: bool,
    /// Урок подсказками: где подсказка шага стояла на последнем кадре.
    tour_shown: Option<TourShown>,
    /// Урок подсказками: «Задать вопрос ИИ» внизу подсказок, у каждой свой разговор.
    chats: chats::Chats,
    /// Высота панели под верхом шага на последнем кадре: от неё считаются схема и задание.
    room: f32,
    /// Высота низа панели без задания на последнем кадре: кнопки шага, ответ на «Проверить»,
    /// строка ученика.
    buttons_height: f32,
    /// Вокруг редактора есть начальный экран: с урока возвращаются туда.
    home: bool,
    /// Что стало с итогом урока на пути в MChat: об этом знает программа вокруг редактора.
    delivery: Option<Delivery>,
}

/// Где на кадре стояла подсказка шага в уроке подсказками.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TourShown {
    /// Сама подсказка.
    pub bubble: egui::Rect,
    /// Место окна, о котором она. Нет места — подсказка посреди окна.
    pub place: Option<egui::Rect>,
    /// Окно вокруг места притемнено: идёт объяснение, а не задание.
    pub dimmed: bool,
}

fn dim(text: impl Into<String>) -> RichText {
    RichText::new(text).color(theme::text_dim())
}

fn small(text: impl Into<String>) -> RichText {
    RichText::new(text).small().color(theme::text_dim())
}

/// Кегль обычного текста панели: от него считаются заголовки, значки и тексты урока.
fn body(ui: &Ui) -> f32 {
    theme::body_size(ui.style())
}

/// Во сколько раз панель крупнее окна: значки и картинки растут вместе с текстом.
fn scale(ui: &Ui) -> f32 {
    body(ui) / theme::body_size(&ui.ctx().global_style())
}

fn caption(ui: &mut Ui, text: &str) {
    ui.add_space((body(ui) * 0.6).round());
    ui.label(
        RichText::new(text)
            .font(theme::strong(body(ui) * 1.05))
            .color(theme::text_dim()),
    );
}

/// Кружки выбора на панели рисуются с обводкой: без неё невыбранный кружок на тёмной панели
/// почти не виден.
fn choices<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.scope(|ui| {
        ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.2, theme::text_dim());
        add(ui)
    })
    .inner
}

/// Главная кнопка панели: её видно первой.
fn primary(text: &str) -> Button<'_> {
    theme::primary_button(text)
}

fn status_text(status: Status) -> &'static str {
    match status {
        Status::Ok => "выполнено",
        Status::Fail => "не выполнено",
        Status::Warn => "замечание",
        Status::Pending => "ждёт кнопки «Проверить»",
        Status::Watching => "ещё не выполнено",
        Status::Skipped => "пропущено",
    }
}

/// Значок состояния проверки, нарисованный линиями.
fn status_icon(ui: &mut Ui, status: Status) -> Response {
    let k = scale(ui);
    let (rect, response) = ui.allocate_exact_size((vec2(16.0, 18.0) * k).round(), Sense::hover());
    let painter = ui.painter();
    let (center, radius) = (rect.center(), 6.5 * k);
    let ink = Stroke::new(1.6 * k, theme::window());
    let vec2 = |x: f32, y: f32| vec2(x, y) * k;
    match status {
        Status::Ok => {
            painter.circle_filled(center, radius, theme::ok());
            painter.line(
                vec![
                    center + vec2(-3.0, 0.2),
                    center + vec2(-0.9, 2.4),
                    center + vec2(3.2, -2.2),
                ],
                ink,
            );
        }
        Status::Fail => {
            painter.circle_filled(center, radius, theme::error());
            painter.line_segment([center + vec2(-2.4, -2.4), center + vec2(2.4, 2.4)], ink);
            painter.line_segment([center + vec2(-2.4, 2.4), center + vec2(2.4, -2.4)], ink);
        }
        Status::Warn => {
            painter.circle_filled(center, radius, theme::warning());
            painter.line_segment([center + vec2(0.0, -3.4), center + vec2(0.0, 0.8)], ink);
            painter.circle_filled(center + vec2(0.0, 3.0), 0.9 * k, theme::window());
        }
        Status::Pending | Status::Watching => {
            painter.circle_stroke(
                center,
                radius - 0.75 * k,
                Stroke::new(1.5 * k, theme::text_faint()),
            );
        }
        Status::Skipped => {
            painter.circle_stroke(
                center,
                radius - 0.75 * k,
                Stroke::new(1.5 * k, theme::text_faint()),
            );
            painter.line_segment(
                [center + vec2(-2.6, 0.0), center + vec2(2.6, 0.0)],
                Stroke::new(1.5 * k, theme::text_faint()),
            );
        }
    }
    response.on_hover_text(status_text(status))
}

/// Что сказать под проверкой: что сейчас и что нужно.
fn check_note(check: &CheckState) -> String {
    let both = || {
        [check.value.as_str(), check.detail.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    };
    match check.status {
        // выполненная проверка говорит сама за себя, невыполненная до «Проверить» ошибкой не считается
        Status::Ok | Status::Watching => String::new(),
        Status::Fail | Status::Warn => both(),
        Status::Pending | Status::Skipped => check.detail.clone(),
    }
}

/// Итог занятия в числах.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub ok: usize,
    pub fail: usize,
    pub warn: usize,
    pub skipped: usize,
    pub total: usize,
}

pub fn counts(session: &LessonSession) -> Counts {
    let mut counts = Counts::default();
    for check in session.checks() {
        counts.total += 1;
        match check.status {
            Status::Ok => counts.ok += 1,
            Status::Fail => counts.fail += 1,
            Status::Warn => counts.warn += 1,
            Status::Skipped => counts.skipped += 1,
            Status::Pending | Status::Watching => {}
        }
    }
    counts
}

/// Чем кончился шаг, одним значком.
fn step_outcome(session: &LessonSession, step: &StepState) -> Status {
    let has = |status: Status| session.checks_of(&step.id).any(|check| check.status == status);
    if step.passed {
        Status::Ok
    } else if step.forced {
        Status::Warn
    } else if has(Status::Fail) {
        Status::Fail
    } else if has(Status::Skipped) {
        Status::Skipped
    } else {
        Status::Warn
    }
}

fn load_picture(ctx: &egui::Context, path: &Path) -> Option<Picture> {
    let full = image::load_from_memory(&std::fs::read(path).ok()?)
        .ok()?
        .to_rgba8();
    let texture = |image: &image::RgbaImage, name: String| {
        let size = [image.width() as usize, image.height() as usize];
        let pixels = ColorImage::from_rgba_unmultiplied(size, image.as_raw());
        ctx.load_texture(name, pixels, TextureOptions::LINEAR)
    };
    let name = path.display().to_string();
    let small = if full.width() > SMALL_WIDTH {
        let height = (full.height() as f64 * SMALL_WIDTH as f64 / full.width() as f64).round() as u32;
        let resized = image::imageops::resize(
            &full,
            SMALL_WIDTH,
            height.max(1),
            image::imageops::FilterType::Triangle,
        );
        texture(&resized, format!("{name} (мелко)"))
    } else {
        texture(&full, format!("{name} (мелко)"))
    };
    Some(Picture {
        small,
        full: texture(&full, name),
    })
}

impl Pane {
    /// Занятие начато заново: прежние ответы и открытые окна к нему не относятся.
    pub fn reset(&mut self) {
        *self = Pane {
            pictures: std::mem::take(&mut self.pictures),
            text: self.text,
            chats: self.chats.fresh(),
            home: self.home,
            ..Pane::default()
        };
    }

    /// Редактор работает внутри Studio с начальным экраном. `delivery` — что она знает об итоге
    /// законченного урока.
    pub(crate) fn set_outer(&mut self, delivery: Option<Delivery>) {
        self.home = true;
        self.delivery = delivery;
    }

    /// Кому слать вопросы ИИ из подсказок урока: без него окошка «Задать вопрос ИИ» нет.
    /// Прежние разговоры забываются.
    pub fn set_ask(&mut self, transport: Option<crate::ask::Transport>) {
        self.chats = chats::Chats::new(transport);
    }

    /// Разговор с ИИ у подсказки `key`: вопросы и ответы по порядку.
    pub fn chat(&self, key: HintKey) -> &[crate::ask::Turn] {
        self.chats.turns(key)
    }

    /// Ждёт ли вопрос ИИ ответа.
    pub fn asking(&self) -> bool {
        self.chats.waiting()
    }

    /// Размер текста урока: во сколько раз он крупнее текста окна.
    pub fn text_scale(&self) -> f32 {
        self.text.0
    }

    /// Поставить размер текста урока. Он остаётся в пределах [`LESSON_TEXT`].
    pub fn set_text_scale(&mut self, scale: f32) {
        let (low, high) = (LESSON_TEXT[0], LESSON_TEXT[LESSON_TEXT.len() - 1]);
        if scale.is_finite() {
            self.text = TextScale(scale.clamp(low, high));
        }
    }

    /// Открыть файл теории в отдельном окне.
    pub fn open_theory(&mut self, run: &LessonRun, file: &str) {
        let text = run.theory(file);
        let text = if text.trim().is_empty() {
            format!("Файл теории {file} не найден в папке урока.")
        } else {
            text
        };
        self.theory = Some((file.to_string(), text));
    }

    /// Открыта ли теория и какой файл.
    pub fn theory_open(&self) -> Option<&str> {
        self.theory.as_ref().map(|(file, _)| file.as_str())
    }

    /// Урок подсказками: где на последнем кадре стояла подсказка шага. Нет её — урок не идёт,
    /// подсказку убрали или вместо неё карточка урока.
    pub fn tour_shown(&self) -> Option<TourShown> {
        self.tour_shown
    }

    fn picture(&mut self, ctx: &egui::Context, path: &Path) -> Option<&Picture> {
        self.pictures
            .entry(path.to_path_buf())
            .or_insert_with(|| load_picture(ctx, path))
            .as_ref()
    }

    /// Нарисовать панель. Возвращает, что нажали.
    pub fn show(&mut self, ui: &mut Ui, run: &LessonRun, editor: &Editor) -> Vec<PaneAction> {
        let mut actions = Vec::new();
        theme::enlarge(ui.style_mut(), self.text.0);
        // ползунок прокрутки виден и без указателя над ним: объяснение и задание прокручиваются
        // отдельно, и это должно быть заметно
        ui.spacing_mut().scroll.dormant_handle_opacity = 0.45;
        egui::Panel::top("lesson-head").show(ui, |ui| self.head(ui, run));
        match run.stage() {
            Stage::Ready => {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.ready(ui, run, &mut actions));
            }
            Stage::Running => {
                let Some(session) = run.session() else {
                    return actions;
                };
                let fresh = self.step != Some(session.active());
                if fresh {
                    // новый шаг: слайды с начала, мини-тест закрыт
                    self.step = Some(session.active());
                    self.slide = 0;
                    self.quiz_open = false;
                    self.quiz_fresh = false;
                    self.hints_seen = session.step().hints_shown.len();
                    self.step_answers = vec![None; session.step().quiz.as_ref().map_or(0, QuizState::total)];
                }
                // вверху шаг и его объяснение, внизу закреплены задание, проверки и кнопки: что
                // делать и чем это проверить, видно при любой длине объяснения
                egui::Panel::top("lesson-step")
                    .show_separator_line(false)
                    .show(ui, |ui| self.step_head(ui, run, session, &mut actions));
                let room = ui.available_height();
                self.room = room;
                egui::Panel::bottom("lesson-footer")
                    .frame(egui::Frame::side_top_panel(ui.style()).fill(theme::master_panel()))
                    .show(ui, |ui| {
                        self.footer(ui, run, session, editor, room, fresh, &mut actions)
                    });
                // «Назад» и «Ещё» под объяснением тоже закреплены: листать можно, не прокручивая
                // объяснение до конца, и край прокрутки их не срезает
                let slides = session.step().slides.len();
                let mut turned = false;
                if pinned(session) && slides > 1 {
                    egui::Panel::bottom("lesson-slides")
                        .show_separator_line(false)
                        .show(ui, |ui| turned = self.slide_buttons(ui, slides));
                }
                let mut explain = egui::ScrollArea::vertical()
                    .id_salt("lesson-explain")
                    .auto_shrink([false, false]);
                if fresh || turned {
                    // новый шаг или другой слайд: объяснение с начала
                    explain = explain.vertical_scroll_offset(0.0);
                }
                explain.show(ui, |ui| self.running(ui, run, session, &mut actions));
            }
            Stage::Finished => {
                let Some(session) = run.session() else {
                    return actions;
                };
                let total = session.quiz().map_or(0, QuizState::total);
                if self.quiz_answers.len() != total {
                    self.quiz_answers = vec![None; total];
                }
                egui::Panel::bottom("lesson-finish")
                    .show(ui, |ui| finish_footer(ui, run, self.home, &mut actions));
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.finished(ui, run, session, &mut actions));
            }
        }
        actions
    }

    /// Окна панели: теория и схема в полный размер.
    pub fn windows(&mut self, ctx: &egui::Context) {
        if let Some((file, text)) = &self.theory {
            let mut open = true;
            let k = self.text.0;
            // теория — тот же текст урока: она крупная, как панель
            let room = ctx.content_rect().size() - vec2(80.0, 120.0);
            let size = vec2(520.0 * k, 480.0 * k)
                .min(room)
                .max(vec2(320.0, 240.0))
                .round();
            egui::Window::new(format!("Теория · {file}"))
                .id(egui::Id::unique("lesson-theory"))
                .open(&mut open)
                .collapsible(false)
                .default_size(size)
                .vscroll(true)
                .show(ctx, |ui| {
                    theme::enlarge(ui.style_mut(), k);
                    markdown::show(ui, text);
                });
            if !open {
                self.theory = None;
            }
        }
        if let Some(path) = self.zoomed.clone() {
            let mut open = true;
            let limit = ctx.content_rect().size() - vec2(80.0, 120.0);
            let full = self.picture(ctx, &path).map(|picture| picture.full.clone());
            egui::Window::new("Схема")
                .id(egui::Id::unique("lesson-picture"))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| match full {
                    Some(texture) => {
                        let size = texture.size_vec2();
                        let scale = (limit.x / size.x).min(limit.y / size.y).min(1.0);
                        ui.image((texture.id(), size * scale));
                    }
                    None => {
                        ui.label("Схема не открылась.");
                    }
                });
            if !open {
                self.zoomed = None;
            }
        }
    }

    // ---- верх панели ----

    /// Верх панели, который не прокручивается: название урока и размер его текста.
    fn head(&mut self, ui: &mut Ui, run: &LessonRun) {
        // на первом экране урок назван крупно ниже, а дальше его название стоит здесь
        let title = match run.stage() {
            Stage::Ready => String::new(),
            Stage::Running | Stage::Finished => run.lesson().full_title(),
        };
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.text_buttons(ui);
                if !title.is_empty() {
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(egui::Label::new(dim(title)).truncate());
                    });
                }
            });
        });
        ui.add_space(2.0);
    }

    /// Кнопки «A+» и «A−»: размер текста урока. Ставятся в строку справа налево.
    fn text_buttons(&mut self, ui: &mut Ui) {
        let at = prefs::nearest_lesson_text(self.text.0);
        let bigger = ui
            .add_enabled(
                at + 1 < LESSON_TEXT.len(),
                Button::new(RichText::new("A+").strong()),
            )
            .on_hover_text("Текст урока крупнее");
        bigger.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Текст урока крупнее"));
        if bigger.clicked() {
            self.text = TextScale(LESSON_TEXT[at + 1]);
        }
        let smaller = ui
            .add_enabled(at > 0, Button::new(RichText::new("A−").strong()))
            .on_hover_text("Текст урока мельче");
        smaller.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Текст урока мельче"));
        if smaller.clicked() {
            self.text = TextScale(LESSON_TEXT[at - 1]);
        }
    }

    // ---- первый экран ----

    fn ready(&mut self, ui: &mut Ui, run: &LessonRun, actions: &mut Vec<PaneAction>) {
        let lesson = run.lesson();
        let setup = run.setup();
        ui.add_space(4.0);
        if !lesson.module.is_empty() {
            ui.label(dim(&lesson.module));
        }
        ui.heading(&lesson.title);
        if !lesson.description.is_empty() {
            ui.add_space(2.0);
            markdown::show(ui, &lesson.description);
        }
        let checks: usize = lesson.steps.iter().map(|step| step.checks.len()).sum();
        ui.label(dim(format!("Шагов: {} · проверок: {checks}", lesson.steps.len())));
        ui.add_space(6.0);
        ui.separator();

        caption(ui, "Ученик");
        ui.label(&setup.student);

        caption(ui, "Режим");
        if run.regime_open() {
            choices(ui, |ui| {
                for regime in Regime::ALL {
                    let chosen = run.regime() == regime;
                    if ui.radio(chosen, regime.title()).clicked() && !chosen {
                        actions.push(PaneAction::Regime(regime));
                    }
                    ui.indent(("regime", regime.name()), |ui| ui.label(small(regime.about())));
                }
            });
        } else {
            ui.label(run.regime().title());
            ui.label(small(run.regime().about()));
        }

        let mut notes = Vec::new();
        if !run.has_reference() {
            notes.extend(without_solution(lesson).map(str::to_string));
        }
        let unchecked = lesson
            .steps
            .iter()
            .flat_map(|step| &step.checks)
            .filter(|check| check.unsupported().is_some())
            .count();
        if unchecked > 0 {
            notes.push(format!(
                "Проверок, которые Studio пока не умеет считать: {unchecked}. В счёт они не идут и показаны в \
                 отчёте отдельно."
            ));
        }
        if setup.mock {
            notes.push("Пробный режим: вход через MChat не нужен, итог урока никуда не отправляется.".into());
        }
        if !notes.is_empty() {
            ui.add_space(6.0);
            for note in notes {
                ui.label(RichText::new(note).small().color(theme::warning()));
            }
        }

        if let Some(problem) = run.start_problem() {
            ui.add_space(6.0);
            ui.label(RichText::new(format!("Урок не начался. {problem}")).color(theme::error()));
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let least = (vec2(140.0, 30.0) * scale(ui)).round();
            if ui.add(page::large("Начать урок", least)).clicked() {
                actions.push(PaneAction::Start);
            }
            if self.home
                && ui
                    .add(Button::new("К урокам").min_size(vec2(0.0, least.y)))
                    .clicked()
            {
                actions.push(PaneAction::Close);
            }
        });
        ui.add_space(4.0);
        ui.label(small(
            "Studio соберёт проект урока в папке ученика и откроет его. Несохранённое в открытом проекте она \
             сначала предложит сохранить.",
        ));
    }

    // ---- занятие идёт ----

    /// Верх шага, который не прокручивается: точки хода урока, номер шага, режим, теория и
    /// название шага.
    fn step_head(
        &mut self,
        ui: &mut Ui,
        run: &LessonRun,
        session: &LessonSession,
        actions: &mut Vec<PaneAction>,
    ) {
        let step = session.step();
        let exam = session.regime() == Regime::Exam;
        ui.add_space(4.0);
        let number = format!("Шаг {} из {}", session.active() + 1, session.steps().len());
        let theory = step.theory.as_ref().filter(|_| !exam);
        ui.horizontal_wrapped(|ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            // точки — только когда вся строка помещается с ними: без них она не переносится
            let mut words = vec![number.as_str(), "·", session.regime().title()];
            words.extend(theory.map(|_| "Теория шага"));
            let spacing = ui.spacing().item_spacing.x;
            let line: f32 = words
                .iter()
                .map(|word| text_width(ui, word, egui::TextStyle::Body) + spacing)
                .sum();
            progress_dots(ui, session, ui.available_width() - line);
            ui.label(dim(number.as_str()));
            ui.label(dim("·"));
            ui.label(dim(session.regime().title()))
                .on_hover_text(session.regime().about());
            if let Some(file) = theory {
                let text = "Теория шага";
                push_right(ui, text_width(ui, text, egui::TextStyle::Body));
                if ui.link(text).clicked() {
                    self.open_theory(run, file);
                }
            }
        });
        ui.heading(&step.title);
        project_note(ui, session, actions);
        ui.add_space(2.0);
    }

    /// Середина панели, которая прокручивается: объяснение шага, решение преподавателя и
    /// мини-тест. У шага без объяснения здесь же его задание.
    fn running(
        &mut self,
        ui: &mut Ui,
        run: &LessonRun,
        session: &LessonSession,
        actions: &mut Vec<PaneAction>,
    ) {
        if pinned(session) {
            self.slides(ui, run.lesson(), session);
        } else {
            self.task(ui, run, session);
        }
        self.more_blocks(ui, session, actions);
        ui.add_space(8.0);
    }

    /// «Назад», «k из n» и «Ещё» под объяснением, когда слайдов несколько. Перелистнули — true.
    fn slide_buttons(&mut self, ui: &mut Ui, total: usize) -> bool {
        self.slide = self.slide.min(total.saturating_sub(1));
        let mut turned = false;
        ui.horizontal(|ui| {
            if ui.add_enabled(self.slide > 0, Button::new("Назад")).clicked() {
                self.slide -= 1;
                turned = true;
            }
            ui.label(dim(format!("{} из {}", self.slide + 1, total)));
            if ui
                .add_enabled(self.slide + 1 < total, Button::new("Ещё"))
                .clicked()
            {
                self.slide += 1;
                turned = true;
            }
        });
        turned
    }

    /// Объяснение шага: схема и текст. Когда слайдов несколько, их листают кнопками под
    /// объяснением (`slide_buttons`).
    fn slides(&mut self, ui: &mut Ui, lesson: &Lesson, session: &LessonSession) {
        let step = session.step();
        if step.slides.is_empty() {
            return;
        }
        caption(ui, "Объяснение");
        self.slide = self.slide.min(step.slides.len() - 1);
        let slide = &step.slides[self.slide];
        if let Some(image) = &slide.image {
            // схема во всю ширину, но не выше половины видимой части объяснения (и не мельче
            // пятой части панели): под ней должно быть видно и объяснение; крупно она
            // открывается щелчком
            let tallest = (ui.clip_rect().height() * 0.55).max(self.room * 0.2);
            self.slide_picture(ui, lesson, image, tallest);
        }
        markdown::show(ui, &slide.text);
    }

    /// Задание шага, его проверки, готовый файл и подсказки.
    fn task(&mut self, ui: &mut Ui, run: &LessonRun, session: &LessonSession) {
        let step = session.step();
        if !step.text.trim().is_empty() {
            caption(ui, "Задание");
            markdown::show(ui, &step.text);
        }
        self.check_blocks(ui, run, session);
    }

    /// Схема к объяснению: во всю ширину, но не выше `tallest`. Щелчок открывает её крупно.
    fn slide_picture(&mut self, ui: &mut Ui, lesson: &Lesson, image: &str, tallest: f32) {
        let path = lesson.theory_dir.join(image);
        let width = ui.available_width();
        match self.picture(ui.ctx(), &path).map(|picture| picture.small.clone()) {
            Some(texture) => {
                let size = texture.size_vec2();
                let fit = (width / size.x).min(tallest / size.y).min(1.0);
                let shown = (size * fit).round();
                let response = ui
                    .add(egui::Image::new((texture.id(), shown)).sense(Sense::click()))
                    .on_hover_text("Открыть схему крупно");
                response.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Схема шага"));
                if response.clicked() {
                    self.zoomed = Some(path);
                }
            }
            None => {
                ui.label(small(format!("Схема {image} не открылась.")));
            }
        }
    }

    /// Проверки шага, итог готового файла, подсказки, решение преподавателя и мини-тест: всё,
    /// что под заданием, одним столбцом, как в подсказке урока.
    fn task_blocks(
        &mut self,
        ui: &mut Ui,
        run: &LessonRun,
        session: &LessonSession,
        actions: &mut Vec<PaneAction>,
    ) {
        self.check_blocks(ui, run, session);
        self.more_blocks(ui, session, actions);
        problems(ui, run);
        ui.add_space(8.0);
    }

    /// Проверки шага, итог готового файла и подсказки: то, что сразу под заданием.
    fn check_blocks(&mut self, ui: &mut Ui, run: &LessonRun, session: &LessonSession) {
        let step = session.step();
        let exam = session.regime() == Regime::Exam;
        if session.checks_of(&step.id).next().is_some() {
            caption(ui, "Проверки");
        }
        let mut theory = None;
        for check in session.checks_of(&step.id) {
            ui.horizontal_top(|ui| {
                status_icon(ui, check.status);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let color = match check.status {
                        Status::Pending | Status::Watching | Status::Skipped => theme::text_dim(),
                        _ => theme::text(),
                    };
                    ui.label(markdown::job(&check.message, body(ui), color));
                    let mut note = check_note(check);
                    if check.severity == Severity::Soft && check.status != Status::Ok {
                        note = if note.is_empty() {
                            "необязательная".to_string()
                        } else {
                            format!("необязательная · {note}")
                        };
                    }
                    let failed = matches!(check.status, Status::Fail | Status::Warn);
                    if !note.is_empty() || failed {
                        ui.horizontal_wrapped(|ui| {
                            if !note.is_empty() {
                                ui.label(small(note));
                            }
                            if let (Some(file), true, false) = (&check.theory, failed, exam) {
                                if ui.link(RichText::new("теория").small()).clicked() {
                                    theory = Some(file.clone());
                                }
                            }
                        });
                    }
                });
            });
        }
        if let Some(file) = theory {
            self.open_theory(run, &file);
        }

        if let Some(result) = session.result() {
            result_block(ui, result);
        }

        let mut newest = None;
        if !step.hints_shown.is_empty() {
            caption(ui, "Подсказки");
            for (number, hint) in step.hints_shown.iter().enumerate() {
                let row = ui.horizontal_top(|ui| {
                    ui.label(dim(format!("{}.", number + 1)));
                    ui.vertical(|ui| ui.label(markdown::job(hint, body(ui), theme::text())));
                });
                newest = Some(row.response.rect);
            }
        }
        if step.hints_shown.len() != self.hints_seen {
            // новая подсказка: её должно быть видно без прокрутки руками, а длинную — с начала
            self.hints_seen = step.hints_shown.len();
            if let Some(rect) = newest {
                ui.scroll_to_rect(rect, None);
            }
        }
    }

    /// Решение преподавателя, когда оно показано, и мини-тест шага, когда он открыт.
    fn more_blocks(&mut self, ui: &mut Ui, session: &LessonSession, actions: &mut Vec<PaneAction>) {
        let step = session.step();
        let solution = session.solution_shown();
        if solution {
            let top = ui.cursor().top();
            solution_block(ui, session);
            if !self.solution_seen {
                // решение только что показали: его описание должно быть видно без прокрутки
                // руками, а длинное — с начала
                let rect = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.cursor().top());
                ui.scroll_to_rect(rect, None);
            }
        }
        self.solution_seen = solution;

        if let Some(quiz) = &step.quiz {
            if quiz.answered || self.quiz_open {
                if std::mem::take(&mut self.quiz_fresh) {
                    // мини-тест только что открыли: он встаёт в начало панели
                    ui.scroll_to_cursor(Some(Align::TOP));
                }
                caption(ui, "Мини-тест");
                if quiz_block(ui, quiz, &mut self.step_answers, "step") {
                    actions.push(PaneAction::AnswerStepQuiz(self.step_answers.clone()));
                }
            }
        }
    }

    /// Низ панели, который не прокручивается вместе с объяснением: задание с проверками (когда у
    /// шага есть объяснение), ответ на последнее нажатие и кнопки шага. `room` — высота панели
    /// под верхом шага: задание занимает не больше её половины, а длинное прокручивается само.
    #[allow(clippy::too_many_arguments)]
    fn footer(
        &mut self,
        ui: &mut Ui,
        run: &LessonRun,
        session: &LessonSession,
        editor: &Editor,
        room: f32,
        fresh: bool,
        actions: &mut Vec<PaneAction>,
    ) {
        let top = ui.cursor().top();
        let mut task_height = 0.0;
        if pinned(session) {
            // задание — не больше 45 % панели, а объяснению над ним остаётся хотя бы 30 %:
            // кнопки под заданием (их высота — с прошлого кадра) тоже занимают место
            let most = (room * 0.45).min(room * 0.7 - self.buttons_height);
            let mut task = egui::ScrollArea::vertical()
                .id_salt("lesson-task")
                .max_height(most.round().max(90.0))
                .auto_shrink([false, true]);
            if fresh {
                task = task.vertical_scroll_offset(0.0);
            }
            task_height = task
                .show(ui, |ui| {
                    self.task(ui, run, session);
                    ui.add_space(2.0);
                })
                .inner_rect
                .height();
        }
        problems(ui, run);
        ui.add_space(6.0);
        self.step_buttons(ui, run, session, editor, actions, true);
        ui.horizontal(|ui| {
            ui.label(small(format!("Ученик: {}", session.student())));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let last = session.active() + 1 == session.steps().len();
                if !last && ui.link(RichText::new("Закончить раньше…").small()).clicked() {
                    actions.push(PaneAction::Finish);
                }
            });
        });
        ui.add_space(2.0);
        self.buttons_height = (ui.cursor().top() - top - task_height).max(0.0);
    }

    /// Ответ на последнее нажатие и кнопки шага: «Проверить» (если `check` — у шага есть что
    /// проверять), «Подсказка», «Дальше» и решение преподавателя.
    fn step_buttons(
        &mut self,
        ui: &mut Ui,
        run: &LessonRun,
        session: &LessonSession,
        editor: &Editor,
        actions: &mut Vec<PaneAction>,
        check: bool,
    ) {
        let step = session.step();
        let exam = session.regime() == Regime::Exam;
        if let Some(flash) = run.flash() {
            ui.label(RichText::new(flash).color(theme::warning()));
        } else if !session.last_message().is_empty() {
            let has = |status: Status| session.checks_of(&step.id).any(|check| check.status == status);
            let color = if has(Status::Fail) {
                theme::error()
            } else if has(Status::Warn) {
                theme::warning()
            } else {
                theme::ok()
            };
            ui.label(RichText::new(crate::editor::capitalize(session.last_message())).color(color));
        }
        let waiting = run.awaiting();
        if let Some(awaiting) = waiting {
            let progress = editor.export_progress().unwrap_or(1.0);
            let what = match awaiting {
                Awaiting::Check => "Собираю готовый файл",
                Awaiting::Reference => "Записываю решение",
            };
            ui.add(
                egui::ProgressBar::new(progress)
                    .desired_width(ui.available_width())
                    .text(format!("{what}: {:.0}%", progress * 100.0)),
            );
        }
        let quiz_pending = step.quiz.as_ref().is_some_and(|quiz| !quiz.answered);
        // пока открыт мини-тест, главная кнопка — его «Ответить»
        let quiz_waits = quiz_pending && self.quiz_open;
        let can_go = session.can_advance() && waiting.is_none() && !quiz_waits;
        // главная кнопка одна: «Проверить», пока обязательные проверки шага не выполнены, потом
        // «Дальше»
        let done = session
            .checks_of(&step.id)
            .filter(|check| check.severity == Severity::Hard)
            .all(|check| check.status == Status::Ok);
        let ready = can_go && done;
        let last = session.active() + 1 == session.steps().len();
        let next_label = if last {
            "Закончить урок"
        } else {
            "Дальше"
        };
        let left = step.hints_total.saturating_sub(step.hints_shown.len());
        let hint_label = if left > 0 {
            format!("Подсказка ({left})")
        } else {
            "Подсказка".to_string()
        };
        // в узкой панели (ноутбук, крупный шрифт) кнопки поджимаются, чтобы «Дальше» осталась в
        // одной строке с «Проверить»: строка, перенесённая целиком, отнимает место у объяснения
        let mut labels = vec![next_label.to_string()];
        if check {
            labels.push("Проверить".to_string());
        }
        if !exam {
            labels.push(hint_label.clone());
        }
        let row_width = |padding: f32, gap: f32| {
            labels
                .iter()
                .map(|label| text_width(ui, label, egui::TextStyle::Button) + 2.0 * padding)
                .sum::<f32>()
                + gap * (labels.len() - 1) as f32
        };
        let spacing = ui.spacing().clone();
        let tight = (
            (spacing.button_padding.x * 0.55).round().max(4.0),
            (spacing.item_spacing.x * 0.6).round().max(4.0),
        );
        let squeeze = row_width(spacing.button_padding.x, spacing.item_spacing.x) > ui.available_width()
            && row_width(tight.0, tight.1) <= ui.available_width();
        ui.horizontal_wrapped(|ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            if squeeze {
                ui.spacing_mut().button_padding.x = tight.0;
                ui.spacing_mut().item_spacing.x = tight.1;
            }
            let busy = waiting.is_some() || editor.export_progress().is_some();
            if check {
                let button = if ready || quiz_waits {
                    Button::new("Проверить")
                } else {
                    primary("Проверить")
                };
                let check = ui
                    .add_enabled(!busy, button)
                    .on_hover_text(
                        "Посчитать проверки шага. Если шагу нужен готовый файл, Studio сначала соберёт его.",
                    )
                    .on_disabled_hover_text("Идёт экспорт: дождись его конца.");
                if check.clicked() {
                    actions.push(PaneAction::Check);
                }
            }
            if !exam
                && ui
                    .button(hint_label)
                    .on_hover_text("Сначала подсказки шага, потом теория.")
                    .clicked()
            {
                actions.push(PaneAction::Hint);
            }
            {
                let label = next_label;
                // «Дальше» — у правого края; в узкой панели она переносится на свою строку
                let width =
                    text_width(ui, label, egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.x;
                push_right(ui, width);
                let why = if waiting.is_some() {
                    "Идёт проверка: дождись её конца."
                } else if !session.can_advance() {
                    "Сначала выполни обязательные проверки шага и нажми «Проверить»."
                } else {
                    "Сначала ответь на мини-тест шага."
                };
                let button = if ready { primary(label) } else { Button::new(label) };
                let next = ui.add_enabled(can_go, button).on_disabled_hover_text(why);
                if next.clicked() {
                    if quiz_pending {
                        // сначала мини-тест: он открывается под объяснением
                        self.quiz_open = true;
                        self.quiz_fresh = true;
                    } else {
                        actions.push(PaneAction::Next);
                    }
                }
            }
        });
        solution_button(ui, session, actions);
    }

    // ---- занятие кончилось ----

    fn finished(
        &mut self,
        ui: &mut Ui,
        run: &LessonRun,
        session: &LessonSession,
        actions: &mut Vec<PaneAction>,
    ) {
        ui.add_space(4.0);
        ui.heading("Урок закончен");
        let counts = counts(session);
        let whole = mixpilot_editor_lesson::report::completed(session);
        ui.label(if whole {
            RichText::new("Пройден до конца.").color(theme::ok())
        } else {
            RichText::new("Пройден не до конца: что пропущено, видно ниже и в отчёте.")
                .color(theme::warning())
        });
        ui.label(format!("Проверок выполнено: {} из {}", counts.ok, counts.total));
        let mut rest = Vec::new();
        for (count, name) in [
            (counts.fail, "не выполнено"),
            (counts.warn, "замечаний"),
            (counts.skipped, "пропущено"),
        ] {
            if count > 0 {
                rest.push(format!("{name}: {count}"));
            }
        }
        if !rest.is_empty() {
            ui.label(dim(crate::editor::capitalize(&rest.join(" · "))));
        }

        caption(ui, "Шаги");
        for (number, step) in session.steps().iter().enumerate() {
            ui.horizontal_top(|ui| {
                status_icon(ui, step_outcome(session, step));
                ui.vertical(|ui| {
                    ui.label(format!("{}. {}", number + 1, step.title));
                    let mut note = fmt::minutes(step.seconds);
                    if step.forced {
                        note += " · пропущен преподавателем";
                    }
                    ui.label(small(note));
                });
            });
        }

        if let Some(result) = session.last_result() {
            result_block(ui, result);
        }

        if let Some(quiz) = session.quiz() {
            caption(ui, "Тест по уроку");
            if quiz_block(ui, quiz, &mut self.quiz_answers, "final") {
                actions.push(PaneAction::AnswerQuiz(self.quiz_answers.clone()));
            }
            if let Some(flash) = run.flash() {
                ui.label(RichText::new(flash).color(theme::warning()));
            }
        }

        caption(ui, "Отчёт");
        ui.horizontal(|ui| {
            if ui
                .add_enabled(run.report().is_some(), Button::new("Открыть отчёт"))
                .on_hover_text("Страница с разбором урока откроется в браузере.")
                .clicked()
            {
                actions.push(PaneAction::OpenReport);
            }
            if ui.button("Открыть папку").clicked() {
                actions.push(PaneAction::OpenFolder);
            }
        });
        ui.label(match (run.queued(), &self.delivery) {
            (Queued::NotYet, _) => small(""),
            (Queued::Mock, _) => small("Пробный режим: итог урока в MChat не отправляется."),
            (Queued::Done(_), Some(delivery)) => small(&delivery.text).color(delivery.tone.color()),
            (Queued::Done(_), None) if self.home => small("Итог урока в очереди на отправку в MChat."),
            (Queued::Done(_), None) => small("Итог урока в очереди: MixPilot отправит его в MChat."),
            (Queued::Failed(why), _) => small(format!("Итог урока не встал в очередь MChat. {why}")),
        });
        problems(ui, run);
        ui.add_space(8.0);
    }
}

/// Задание шага закреплено внизу панели, под объяснением. У шага без объяснения оно стоит
/// вверху, сразу под названием шага: иначе над ним осталась бы пустота.
fn pinned(session: &LessonSession) -> bool {
    !session.step().slides.is_empty()
}

/// Отступ перед тем, что должно стоять у правого края строки с переносом: если ширина `width`
/// помещается в остаток строки, оно встанет справа, иначе строка перенесётся и оно встанет слева.
fn push_right(ui: &mut Ui, width: f32) {
    let gap = ui.available_size_before_wrap().x - width;
    if gap > 0.0 {
        ui.add_space(gap);
    }
}

/// Ширина надписи `text` шрифтом стиля `style` в одну строку.
fn text_width(ui: &Ui, text: &str, style: egui::TextStyle) -> f32 {
    ui.painter()
        .layout_no_wrap(text.to_string(), style.resolve(ui.style()), theme::text())
        .size()
        .x
}

/// Точки хода урока перед «Шаг N из M»: пройденные бледнее, текущая ярче, впереди серые. Их нет,
/// когда они не помещаются в `room` или заняли бы больше трети строки.
fn progress_dots(ui: &mut Ui, session: &LessonSession, room: f32) {
    let total = session.steps().len();
    let k = scale(ui);
    let (side, gap) = ((8.0 * k).round(), (5.0 * k).round());
    let width = total as f32 * (side + gap) - gap;
    if total < 2 || width + ui.spacing().item_spacing.x > room || width > ui.available_width() / 3.0 {
        return;
    }
    let (rect, response) = ui.allocate_exact_size(vec2(width, side + 4.0), Sense::hover());
    let painter = ui.painter();
    for number in 0..total {
        let center = pos2(
            rect.left() + side / 2.0 + number as f32 * (side + gap),
            rect.center().y,
        );
        let color = match number.cmp(&session.active()) {
            std::cmp::Ordering::Less => theme::accent().gamma_multiply(0.5),
            std::cmp::Ordering::Equal => theme::accent(),
            std::cmp::Ordering::Greater => theme::field_edge(),
        };
        painter.circle_filled(center, side / 2.0, color);
    }
    response.on_hover_text(format!("Пройдено шагов: {} из {total}", session.active()));
}

/// Открыт не тот проект: пока ученик в нём, проверки не считаются. Кнопка возвращает в проект
/// урока.
fn project_note(ui: &mut Ui, session: &LessonSession, actions: &mut Vec<PaneAction>) {
    if session.project_active() {
        return;
    }
    ui.add_space(4.0);
    ui.label(
        RichText::new("Открыт не проект урока. Пока он не открыт, проверки не считаются.")
            .color(theme::warning()),
    );
    if ui.button("Открыть проект урока").clicked() {
        actions.push(PaneAction::OpenProject);
    }
}

/// Низ панели после урока: пройти его ещё раз или закрыть. Он не прокручивается: длинный итог не
/// прячет эти кнопки.
fn finish_footer(ui: &mut Ui, run: &LessonRun, home: bool, actions: &mut Vec<PaneAction>) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        // пока записывается решение преподавателя, занятие остаётся на месте
        let free = !run.recording_reference();
        if ui
            .add_enabled(free, Button::new("Пройти ещё раз"))
            .on_disabled_hover_text(REFERENCE_BUSY)
            .clicked()
        {
            actions.push(PaneAction::Again);
        }
        let (close, hint) = if home {
            (
                primary("К урокам"),
                "На начальный экран. Проект урока и отчёт сохранены.",
            )
        } else {
            (
                Button::new("Закрыть урок"),
                "Убрать панель урока. Проект останется открытым.",
            )
        };
        if ui
            .add_enabled(free, close)
            .on_hover_text(hint)
            .on_disabled_hover_text(REFERENCE_BUSY)
            .clicked()
        {
            actions.push(PaneAction::Close);
        }
    });
    ui.add_space(6.0);
}

/// Решение преподавателя словами и числами: то же, что на ленте нарисовано пунктиром.
fn solution_block(ui: &mut Ui, session: &LessonSession) {
    caption(ui, "Решение преподавателя");
    ui.label(small(
        "На ленте оно нарисовано пунктиром: края и фейды элементов преподавателя и его маркеры.",
    ));
    for line in session.reference().map(ghost::describe).unwrap_or_default() {
        ui.horizontal_top(|ui| {
            ui.label(dim("•"));
            ui.vertical(|ui| ui.label(line));
        });
    }
}

/// Кнопка решения преподавателя под кнопками шага: «Показать решение», а когда оно показано —
/// «Скрыть решение». Пока решение закрыто, кнопка видна и рядом написано, когда оно откроется.
fn solution_button(ui: &mut Ui, session: &LessonSession, actions: &mut Vec<PaneAction>) {
    if session.solution_shown() {
        let hide = ui
            .button("Скрыть решение")
            .on_hover_text("Убрать решение преподавателя с ленты.");
        if hide.clicked() {
            actions.push(PaneAction::Solution(false));
        }
    } else if session.solution_offered() {
        let after = failed_checks(session.lesson().solution_after);
        let open = session.can_show_solution();
        ui.horizontal_wrapped(|ui| {
            let show = ui
                .add_enabled(open, Button::new("Показать решение"))
                .on_hover_text("Показать на ленте, как это сделал преподаватель.")
                .on_disabled_hover_text(format!(
                    "Решение преподавателя откроется после {after} шага. Пока неудачных: {}.",
                    session.step().failures
                ));
            if show.clicked() {
                actions.push(PaneAction::Solution(true));
            }
            if !open {
                ui.label(small(format!("после {after}")));
            }
        });
    }
}

/// Что пошло не так вокруг урока.
fn problems(ui: &mut Ui, run: &LessonRun) {
    for problem in run.problems() {
        ui.label(RichText::new(problem).small().color(theme::warning()));
    }
}

/// Готовый файл ученика и его числа.
fn result_block(ui: &mut Ui, result: &ResultState) {
    caption(ui, "Готовый файл");
    let name = result
        .file
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    ui.label(name).on_hover_text(result.file.display().to_string());
    if let Some(measure) = &result.measure {
        ui.label(dim(format!(
            "{} LUFS · пик {} dBTP · {}",
            db_text(measure.lufs_integrated as f32),
            db_text(measure.true_peak_db as f32),
            format_clock(Time::from_secs_f64(measure.duration()))
        )));
    } else if let Some(why) = &result.error {
        ui.label(
            RichText::new(crate::editor::capitalize(why))
                .small()
                .color(theme::warning()),
        );
    }
    if result.stale {
        ui.label(
            RichText::new("Проект менялся после сборки: нажми «Проверить» ещё раз.")
                .small()
                .color(theme::warning()),
        );
    }
}

/// Вопросы теста. До ответа — выбор вариантов и кнопка, после — разбор. Возвращает, нажали ли
/// «Ответить». Варианты стоят в порядке этого занятия (`QuizItem::order`), а не как в уроке;
/// ответ ученика — номер варианта в уроке.
fn quiz_block(ui: &mut Ui, quiz: &QuizState, answers: &mut Vec<Option<usize>>, salt: &str) -> bool {
    if answers.len() != quiz.total() {
        *answers = vec![None; quiz.total()];
    }
    for (number, item) in quiz.items.iter().enumerate() {
        ui.add_space(2.0);
        ui.label(markdown::job(
            &format!("**{}. {}**", number + 1, item.q),
            body(ui),
            theme::text(),
        ));
        for &option in &item.order {
            let text = &item.options[option];
            if quiz.answered {
                let (chosen, right) = (item.chosen == Some(option), item.answer == Some(option));
                ui.horizontal_top(|ui| {
                    let status = match (chosen, right) {
                        (_, true) => Status::Ok,
                        (true, false) => Status::Fail,
                        (false, false) => Status::Pending,
                    };
                    status_icon(ui, status).on_hover_text(match (chosen, right) {
                        (true, true) => "выбрано, верно",
                        (false, true) => "верный вариант",
                        (true, false) => "выбрано, неверно",
                        (false, false) => "не выбрано",
                    });
                    let color = if chosen || right {
                        theme::text()
                    } else {
                        theme::text_dim()
                    };
                    ui.vertical(|ui| ui.label(markdown::job(text, body(ui), color)));
                });
            } else {
                ui.push_id((salt, number, option), |ui| {
                    choices(ui, |ui| ui.radio_value(&mut answers[number], Some(option), text));
                });
            }
        }
        if quiz.answered && !item.why.is_empty() {
            ui.label(small(&item.why));
        }
    }
    ui.add_space(4.0);
    if quiz.answered {
        ui.label(dim(format!(
            "Верных ответов: {} из {}",
            quiz.correct,
            quiz.total()
        )));
        false
    } else {
        let all = answers.iter().all(Option::is_some);
        ui.add_enabled(all, primary("Ответить"))
            .on_disabled_hover_text("Выбери ответ на каждый вопрос.")
            .clicked()
    }
}
