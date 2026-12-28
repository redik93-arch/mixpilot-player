//! Окно самостоятельной Studio: какой экран виден и что делать с тем, что нажали.
//!
//! Экраны (`sign_in`, `home`, `windows`) только рисуют и возвращают [`Act`]. Всё остальное здесь: кто
//! вошёл, какой урок выбран, куда вернуться из редактора, когда ставить обновление и что записать в
//! журнал работы.

use super::course::Course;
use super::recent::{Project, Recent};
use super::results::Results;
use super::settings::Settings;
use super::single::Ask;
use super::windows::{self, Issue};
use super::{chat, home, sign_in};
use crate::app::{open_in_system, EditorApp};
use crate::ask::{self, Reply, Transport};
use crate::autosave::Leftover;
use crate::chat::Chat;
use crate::editor::{Happened, NoticeKind, Prepared};
use crate::lesson::{Clock, LessonRun, LessonSetup, Queued, Stage};
use crate::outer::{Delivery, Leave, Outer, Tone, Wish};
use crate::theme;
use mixpilot_editor_core::JournalEvent;
use mixpilot_editor_lesson::data::{self, Sender};
use mixpilot_editor_lesson::report::completed;
use mixpilot_editor_lesson::session::Regime;
use mixpilot_mchat::account::Current;
use mixpilot_mchat::ask::Answer;
use mixpilot_mchat::cloud::Cloud;
use mixpilot_mchat::courses::Credited;
use mixpilot_mchat::issue::Sent;
use mixpilot_mchat::journal::seconds;
use mixpilot_mchat::outbox::Status;
use mixpilot_mchat::update::{self, Phase};
use mixpilot_mchat::{files, media, system};

use egui::{Context, Ui, ViewportCommand};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Заголовок окна, пока в нём не редактор.
const TITLE: &str = "MixPilot Studio";
/// Как часто смотреть в папку очереди, что стало с итогом урока или с обращением.
const LOOK_EVERY: Duration = Duration::from_millis(300);
/// Окно, которое не отвечает дольше, для человека замерло.
const SLOW: Duration = Duration::from_secs(1);

/// Что нажали на экранах и в окнах Studio.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Act {
    // человек
    SignIn,
    CancelSignIn,
    Select(String),
    SignOut,
    Forget(String),
    // окна поверх экрана
    Show(Window),
    Close,
    OpenUrl(String),
    OpenFile(PathBuf),
    Theme(theme::Choice),
    ForgetTrouble,
    // журнал и обращения
    JournalSeen,
    Sending(bool),
    SendIssue,
    SaveIssue,
    // обновление
    Update,
    /// Сообщение «Studio обновилась» прочитано.
    UpdateSeen,
    CheckUpdates,
    // уроки и записи к ним
    Choose(String),
    Regime(Regime),
    Start(String),
    Download(Option<Vec<String>>),
    StopDownload,
    CheckMedia,
    // свои проекты
    NewProject,
    /// Без пути — выбрать окном.
    OpenProject(Option<PathBuf>),
    ForgetProject(PathBuf),
    Restore,
    DropCopy,
}

/// Окно поверх экрана.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Window {
    /// Убрать человека с этого компьютера?
    Forget {
        user: String,
        name: String,
    },
    Journal,
    Report,
    Update,
}

/// Что видно в окне.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    SignIn,
    Home,
    /// Редактор: урок или свой проект.
    Editor,
}

/// Какой урок раскрыт в списке.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Chosen {
    /// Первый, который ещё не пройден.
    Next,
    /// Тот, на который нажали. `None` — его свернули.
    Own(Option<String>),
}

/// Занятие, о начале которого журнал уже знает.
struct Going {
    lesson: String,
    since: Instant,
}

/// Как запустить установщик новой версии: его файл и куда ему писать свой лог.
pub type Installer = Box<dyn Fn(&Path, &Path) -> std::io::Result<()>>;

/// Состояние, которое читается с диска: чаще, чем раз в [`LOOK_EVERY`], смотреть незачем.
struct Seen<T> {
    at: Instant,
    what: T,
}

pub struct StudioApp {
    cloud: Arc<Cloud>,
    settings: Settings,
    /// Окно редактора. На других экранах его не видно, и проект в нём пустой.
    pub app: EditorApp,
    screen: Screen,
    window: Option<Window>,
    /// Кто сидит за программой. Пока идёт урок, это тот, кто его начал, даже если сайт тем временем
    /// отключил от него этот компьютер.
    person: Option<Current>,
    /// Что набрано в поиске по списку людей.
    find: String,
    /// Почему человек снова на экране входа.
    note: Option<String>,

    course: Course,
    results: Results,
    chosen: Chosen,
    regime: Regime,
    recent: Recent,
    projects: Vec<Project>,
    leftover: Option<Leftover>,
    /// Что не вышло: урок не начался, проект не открылся.
    trouble: Option<String>,

    asks: Option<Receiver<Ask>>,
    /// Что открыть, когда вошедший человек окажется на начальном экране.
    waiting: Ask,

    going: Option<Going>,
    /// Почему урок не начался: об этом уже записано.
    start_problem: Option<String>,
    /// Номера итогов законченного урока в очереди: после теста по уроку уходит ещё один.
    sent: Vec<String>,
    delivery: Option<Seen<Delivery>>,

    issue: Option<Issue>,
    issue_sent: Option<Seen<Sent>>,

    /// Человек нажал «Обновить сейчас»: скачается — поставить.
    install: bool,
    /// Программа закрывается ради обновления.
    updating: Arc<AtomicBool>,

    /// Файл проекта, о котором уже знает список недавних.
    file: Option<PathBuf>,
    /// Звуковая карта и её частота, о которых уже знает журнал.
    audio: Option<(bool, u32)>,
    /// Когда программу запустили, пока окна ещё не видно.
    started: Option<Instant>,
    /// Работа окна дольше этого попадает в журнал.
    pub slow: Duration,
    about: String,
    opener: Box<dyn FnMut(&Path)>,
    installer: Installer,
}

/// Чем закрылся урок курса, словами вслед за «отправлен».
fn credit(credited: Credited) -> String {
    match (credited.courses, credited.lessons) {
        (0, 0) => String::new(),
        (0, 1) => " Урок в курсе закрыт.".into(),
        (0, lessons) => format!(" Закрыто уроков в курсах: {lessons}."),
        _ => " Курс пройден целиком.".into(),
    }
}

/// Миллисекунды для журнала: десятых хватает.
fn tenths(ms: f64) -> f64 {
    (ms * 10.0).round() / 10.0
}

/// Записи, которые подготовлены для ленты, — для журнала.
fn prepared(done: &Prepared) -> Value {
    json!({ "files": done.files, "seconds": done.seconds.round(), "took": seconds(done.took) })
}

fn delivery(text: impl Into<String>, tone: Tone) -> Delivery {
    Delivery {
        text: text.into(),
        tone,
    }
}

impl StudioApp {
    /// `app` — окно редактора, уже со звуком, автосохранением и темой. `updating` станет `true`,
    /// когда программа закрывается ради обновления.
    pub fn new(
        app: EditorApp,
        cloud: Arc<Cloud>,
        settings: Settings,
        updating: Arc<AtomicBool>,
    ) -> StudioApp {
        let course = Course::read(&settings.lessons);
        let log = cloud.log();
        for note in &settings.notes {
            log.say(note);
        }
        if let Some(problem) = &course.problem {
            log.say(&format!("уроки: {problem}"));
        }
        for entry in &course.entries {
            if let Some(trouble) = &entry.trouble {
                log.say(&format!("урок {}: {trouble}", entry.id));
            }
        }
        cloud.set_catalog(course.catalog());
        // прошлая установка не удалась: сказать об этом сразу, а не когда человек сам спросит
        let trouble = Some(cloud.update().error).filter(|why| !why.is_empty());
        StudioApp {
            recent: Recent::open(&settings.data),
            about: format!("MixPilot Studio {}", settings.build),
            cloud,
            settings,
            app,
            screen: Screen::SignIn,
            window: None,
            person: None,
            find: String::new(),
            note: None,
            course,
            results: Results::default(),
            chosen: Chosen::Next,
            regime: Regime::Learn,
            projects: Vec::new(),
            leftover: None,
            trouble,
            asks: None,
            waiting: Ask::default(),
            going: None,
            start_problem: None,
            sent: Vec::new(),
            delivery: None,
            issue: None,
            issue_sent: None,
            install: false,
            updating,
            file: None,
            audio: None,
            started: None,
            slow: SLOW,
            opener: Box::new(open_in_system),
            installer: Box::new(update::launch),
        }
    }

    /// С чем программу запустили: откроется, как только человек войдёт.
    pub fn first(&mut self, ask: Ask) {
        self.waiting = ask;
    }

    /// Когда программу запустили: в журнале будет, за сколько открылось окно.
    pub fn set_started(&mut self, at: Instant) {
        self.started = Some(at);
    }

    /// Просьбы следующих запусков программы.
    pub fn listen(&mut self, asks: Receiver<Ask>) {
        self.asks = Some(asks);
    }

    /// Чем открывать отчёт и страницы сайта.
    pub fn set_opener(&mut self, opener: Box<dyn FnMut(&Path)>) {
        self.opener = opener;
    }

    /// Чем запускать установщик новой версии.
    pub fn set_installer(&mut self, installer: Installer) {
        self.installer = installer;
    }

    pub fn screen(&self) -> Screen {
        self.screen
    }

    pub fn cloud(&self) -> &Cloud {
        &self.cloud
    }

    // ---- каждый кадр ----

    /// Сделать часть кадра. Окно на ней замерло — записать, насколько и от чего.
    fn timed(&mut self, part: impl FnOnce(&mut StudioApp)) {
        let editor = &self.app.editor;
        let (epoch, known) = (editor.epoch(), editor.session().journal().len());
        let (since, waited) = (Instant::now(), self.app.waited());
        part(self);
        // пока открыто окно выбора файла, ждут человека, а не программу
        let took = since.elapsed().saturating_sub(self.app.waited() - waited);
        if took < self.slow {
            return;
        }
        let editor = &self.app.editor;
        let done = editor.session().journal().get(known..).unwrap_or_default();
        let doing = match done.last().map(|entry| &entry.event) {
            _ if editor.epoch() != epoch => "open",
            Some(JournalEvent::Do { code, .. } | JournalEvent::Note { code }) => code,
            Some(JournalEvent::Undo { .. }) => "undo",
            Some(JournalEvent::Redo { .. }) => "redo",
            None => match self.screen {
                Screen::SignIn => "sign_in",
                Screen::Home => "home",
                Screen::Editor => "editor",
            },
        };
        let event = json!({ "took": seconds(took), "doing": doing });
        self.cloud.journal().event("app.slow", event);
    }

    /// Работа, которой не нужен экран. Идёт и тогда, когда окно свёрнуто.
    pub fn background(&mut self, ctx: &Context) {
        self.watch_chat(ctx);
        self.app.background(ctx);
        self.hear_asks(ctx);
        self.watch_files();
        self.watch_audio();
        self.watch_lesson();
        self.watch_update(ctx);
    }

    /// Нарисовать окно и сделать то, что в нём нажали.
    pub fn show(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.watch_person(&ctx);
        let mut acts = Vec::new();
        match self.screen {
            Screen::SignIn => {
                self.app.idle(&ctx);
                self.keep_dropped(&ctx);
                self.sign_in_screen(ui, &mut acts);
            }
            Screen::Home => {
                self.app.idle(&ctx);
                self.keep_dropped(&ctx);
                self.home_screen(ui, &mut acts);
            }
            Screen::Editor => {
                let outer = self.outer(&ctx);
                self.app.set_outer(outer);
                self.app.show(ui);
                for wish in self.app.take_wishes() {
                    match wish {
                        Wish::Report => acts.push(Act::Show(Window::Report)),
                        Wish::Updates => acts.push(Act::Show(Window::Update)),
                        Wish::Leave(Leave::Home) => self.go_home(&ctx),
                        Wish::Leave(Leave::Update) => self.install_now(&ctx),
                    }
                }
            }
        }
        self.windows(&ctx, &mut acts);
        for act in acts {
            self.act(act, &ctx);
        }
        if self.screen == Screen::Home {
            self.run_errand(&ctx);
        }
        if let Some(started) = self.started.take() {
            let event = json!({ "took": seconds(started.elapsed()) });
            self.cloud.journal().event("app.shown", event);
        }
    }

    fn sign_in_screen(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let errand = self.waiting.paths.first().map(|path| {
            let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
            format!("После входа откроется «{name}».")
        });
        let sending = self.cloud.sending();
        let view = sign_in::View {
            known: &self.cloud.known(),
            link: &self.cloud.link(),
            site: self.settings.site.as_deref(),
            note: self.note.as_deref(),
            errand: errand.as_deref(),
            trouble: self.trouble.as_deref(),
            journal_sent: sending.enabled && sending.on,
            update: &self.cloud.update(),
            about: &self.about,
        };
        sign_in::show(ui, &view, &mut self.find, acts);
    }

    fn home_screen(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let Some(person) = &self.person else {
            return;
        };
        let courses = self.cloud.courses();
        let chosen = self.chosen(courses.as_deref());
        let absent = chosen
            .as_deref()
            .map(|lesson| self.absent(lesson))
            .unwrap_or_default();
        let view = home::View {
            person,
            course: &self.course,
            results: &self.results,
            chosen: chosen.as_deref(),
            regime: self.regime,
            absent: &absent,
            solutions: &self.settings.solutions,
            media: &self.cloud.media(),
            recent: &self.projects,
            leftover: self.leftover.as_ref(),
            courses: courses.as_deref(),
            closed: self.cloud.section_closed(),
            sending: &self.cloud.sending(),
            chat: windows::about_chat(&self.cloud),
            queue: &self.cloud.queue(),
            update: &self.cloud.update(),
            trouble: self.trouble.as_deref(),
            about: &self.about,
            theme: self.app.theme_choice(),
        };
        home::show(ui, &view, acts);
    }

    /// Окно поверх экрана, если оно открыто.
    fn windows(&mut self, ctx: &Context, acts: &mut Vec<Act>) {
        match self.window.clone() {
            None => {}
            Some(Window::Forget { user, name }) => windows::forget(ctx, &user, &name, acts),
            Some(Window::Journal) => {
                let chat = windows::about_chat(&self.cloud);
                windows::journal(ctx, &self.cloud.sending(), chat, acts);
            }
            Some(Window::Update) => windows::update(ctx, &self.cloud.update(), acts),
            Some(Window::Report) => {
                let sent = self.issue_state(ctx);
                let (offline, site) = (self.cloud.queue().offline, self.settings.site.is_some());
                if let Some(issue) = &mut self.issue {
                    windows::issue(ctx, issue, &sent, &offline, site, acts);
                }
            }
        }
    }

    fn act(&mut self, act: Act, ctx: &Context) {
        match act {
            Act::SignIn => {
                self.note = None;
                self.cloud.sign_in();
            }
            Act::CancelSignIn => self.cloud.cancel_sign_in(),
            Act::Select(user) => {
                self.cloud.clear_link();
                self.cloud.select(&user);
            }
            Act::SignOut => self.sign_out(ctx),
            Act::Forget(user) => {
                let own = self.person.as_ref().is_some_and(|person| person.user_id == user);
                if own {
                    self.sign_out(ctx);
                }
                self.cloud.forget(&user);
            }
            Act::Show(window) => {
                if window == Window::Report {
                    self.issue = Some(Issue::new(self.cloud.issue_parts()));
                    self.issue_sent = None;
                }
                if window == Window::Update {
                    self.cloud.check_updates();
                }
                self.window = Some(window);
            }
            Act::Close => {
                self.window = None;
                self.issue = None;
            }
            Act::OpenUrl(url) => (self.opener)(Path::new(&url)),
            Act::OpenFile(file) => (self.opener)(&file),
            Act::Theme(choice) => self.app.set_theme(choice, ctx),
            Act::ForgetTrouble => self.trouble = None,
            Act::JournalSeen => self.cloud.notice_seen(),
            Act::Sending(on) => self.cloud.set_sending(on),
            Act::SendIssue => self.send_issue(),
            Act::SaveIssue => self.save_issue(),
            Act::Update => {
                self.install = true;
                self.cloud.download_update();
            }
            Act::UpdateSeen => self.cloud.update_seen(),
            Act::CheckUpdates => self.cloud.check_updates(),
            Act::Choose(lesson) => {
                let courses = self.cloud.courses();
                let open = self.chosen(courses.as_deref()).as_deref() == Some(lesson.as_str());
                self.choose((!open).then_some(lesson));
            }
            Act::Regime(regime) => self.regime = regime,
            Act::Start(lesson) => self.start(&lesson, ctx),
            Act::Download(wanted) => self.cloud.download_media(wanted),
            Act::StopDownload => self.cloud.stop_media(),
            Act::CheckMedia => self.cloud.check_media(),
            Act::NewProject => {
                self.app.clear();
                self.show_editor(ctx);
            }
            Act::OpenProject(Some(path)) => self.open(&[path], ctx),
            Act::OpenProject(None) => match self.app.pick_project() {
                Ok(Some(path)) => self.open(&[path], ctx),
                Ok(None) => {}
                Err(why) => self.trouble = Some(why),
            },
            Act::ForgetProject(path) => {
                if let Some(person) = &self.person {
                    let _ = self.recent.remove(&person.user_id, &path);
                    self.projects = self.recent.of(&person.user_id);
                }
            }
            Act::Restore => {
                if let Some(copy) = self.leftover.take() {
                    self.app.clear();
                    if self.app.editor.restore(&copy) {
                        self.show_editor(ctx);
                    } else {
                        self.failed(self.said());
                    }
                }
            }
            Act::DropCopy => {
                if let Some(copy) = self.leftover.take() {
                    self.app.editor.forget_leftover(&copy);
                }
                self.leftover = self.app.editor.leftovers().into_iter().next();
            }
        }
    }

    // ---- человек ----

    /// Вошёл, вышел, сменился: какой экран теперь показывать.
    fn watch_person(&mut self, ctx: &Context) {
        let now = self.cloud.current();
        let id = |person: &Option<Current>| person.as_ref().map(|person| person.user_id.clone());
        if id(&now) == id(&self.person) {
            self.person = now;
            return;
        }
        // посреди работы экран не меняется: итог урока подождёт входа в очереди
        if self.screen == Screen::Editor {
            return;
        }
        let gone = self.person.take();
        self.window = None;
        match now {
            Some(person) => {
                self.cloud
                    .log()
                    .say(&format!("за программой {}", person.display_name));
                self.person = Some(person);
                self.note = None;
                self.chosen = Chosen::Next;
                self.regime = Regime::Learn;
                // что не вышло у другого человека, этому не нужно, а о неудачном обновлении он ещё не читал
                if gone.is_some() {
                    self.trouble = None;
                }
                self.go_home(ctx);
            }
            None => {
                // сам он не выходил: этот компьютер отключили от него на сайте
                self.note = gone.map(|gone| {
                    format!(
                        "{}, MChat отключил этот компьютер от вашего аккаунта. Войдите ещё раз: уроки, отчёты и \
                         проекты на месте.",
                        gone.display_name
                    )
                });
                self.screen = Screen::SignIn;
            }
        }
    }

    fn sign_out(&mut self, ctx: &Context) {
        self.person = None;
        self.note = None;
        self.trouble = None;
        self.window = None;
        self.screen = Screen::SignIn;
        self.cloud.sign_out();
        ctx.request_repaint();
    }

    // ---- начальный экран ----

    /// На начальный экран: проект в редакторе закрывается, списки читаются заново.
    fn go_home(&mut self, ctx: &Context) {
        // урок пройден — дальше показывается следующий
        let done = self.app.lesson().map(|run| run.lesson().id.clone());
        self.app.clear();
        self.watch_lesson();
        self.screen = Screen::Home;
        self.file = None;
        ctx.send_viewport_cmd(ViewportCommand::Title(TITLE.into()));
        if let Some(person) = &self.person {
            let mut folders = vec![self.settings.students.join(&person.folder)];
            folders.extend(
                self.settings
                    .earlier
                    .as_ref()
                    .and_then(|mixpilot| mixpilot.of(&person.user_id)),
            );
            self.results = Results::read(&folders);
            self.projects = self.recent.of(&person.user_id);
        }
        self.leftover = self.app.editor.leftovers().into_iter().next();
        if let Some(done) = done {
            self.chosen = if self.results.last(&done).is_some_and(|last| last.passed) {
                Chosen::Next
            } else {
                Chosen::Own(Some(done))
            };
            self.regime = Regime::Learn;
        }
        self.cloud.refresh();
        ctx.request_repaint();
    }

    /// Урок, который раскрыт в списке.
    fn chosen(&self, courses: Option<&[mixpilot_mchat::courses::Course]>) -> Option<String> {
        match &self.chosen {
            Chosen::Own(lesson) => lesson.clone(),
            Chosen::Next => self
                .course
                .entries
                .iter()
                .filter(|entry| entry.trouble.is_none())
                .find(|entry| !home::passed(&self.results, courses, &entry.id))
                .map(|entry| entry.id.clone()),
        }
    }

    /// Раскрыть урок. Режим у каждого урока выбирается заново: экзамен по одному не должен стать
    /// экзаменом по следующему.
    fn choose(&mut self, lesson: Option<String>) {
        self.chosen = Chosen::Own(lesson);
        self.regime = Regime::Learn;
    }

    /// Записи урока, которых на этом компьютере нет.
    fn absent(&self, lesson: &str) -> Vec<String> {
        let places = self.settings.places();
        self.course
            .entry(lesson)
            .into_iter()
            .flat_map(|entry| &entry.recordings)
            .filter(|path| media::find(&places, path).is_none())
            .cloned()
            .collect()
    }

    fn failed(&mut self, why: impl Into<String>) {
        let why = why.into();
        self.cloud.log().say(&why);
        self.app.clear();
        self.trouble = Some(why);
    }

    /// Последнее, что сказал редактор.
    fn said(&self) -> String {
        self.app
            .editor
            .notice()
            .map(|notice| notice.text.clone())
            .unwrap_or_default()
    }

    // ---- редактор ----

    fn show_editor(&mut self, ctx: &Context) {
        self.screen = Screen::Editor;
        self.window = None;
        self.trouble = None;
        // заголовок окна редактор ставит сам: пока его не было видно, там стояло название программы
        self.app.retitle();
        ctx.request_repaint();
    }

    /// Открыть в редакторе проект или положить на ленту записи.
    fn open(&mut self, paths: &[PathBuf], ctx: &Context) {
        self.app.clear();
        self.app.open_paths(paths, ctx);
        // у проекта осталась копия правок после сбоя: какую версию открыть, спросит редактор
        let asks = self.app.recovery().is_some();
        let editor = &self.app.editor;
        if asks || editor.session().file().is_some() || !editor.project().tracks.is_empty() {
            self.show_editor(ctx);
        } else {
            self.failed(self.said());
        }
    }

    fn start(&mut self, lesson: &str, ctx: &Context) {
        let started = self.prepare(lesson, ctx).and_then(|mut run| {
            run.set_regime(self.regime);
            self.app.clear();
            run.start(&mut self.app.editor)?;
            Ok(run)
        });
        match started {
            Ok(run) => {
                self.app.set_lesson(run);
                self.app.set_ask(self.transport());
                self.show_editor(ctx);
                self.watch_lesson();
            }
            Err(why) => {
                self.cloud.journal().event(
                    "lesson.start_failed",
                    json!({ "lesson": lesson, "mode": "editor", "message": why }),
                );
                self.failed(format!("Урок не начался. {why}"));
            }
        }
    }

    fn prepare(&self, lesson: &str, ctx: &Context) -> Result<LessonRun, String> {
        let person = self.person.as_ref().ok_or("Сначала войдите.")?;
        let entry = self.course.entry(lesson).ok_or("Такого урока нет.")?;
        let install_id = data::read_install(&self.settings.data)
            .ok_or("В папке данных нет номера установки (install.json). Перезапустите Studio.")?;
        let setup = LessonSetup {
            lesson: entry.open(&self.settings.places())?,
            student: person.display_name.clone(),
            folder: person.folder.clone(),
            students_dir: self.settings.students.clone(),
            solutions: Some(self.settings.solutions.clone()),
            regime: None,
            sender: Some(Sender {
                data: self.settings.data.clone(),
                user_id: person.user_id.clone(),
                identity: if person.fresh { "fresh" } else { "remembered" },
                install_id,
                app_version: self.settings.build.version.clone(),
            }),
            teacher_pin: self.settings.teacher_pin.clone(),
            mock: false,
        };
        let wake = ctx.clone();
        Ok(LessonRun::new(
            setup,
            Clock::system(),
            Arc::new(move || wake.request_repaint()),
        ))
    }

    /// Кому слать вопросы ИИ из подсказок урока.
    fn transport(&self) -> Option<Transport> {
        self.settings.site.as_ref()?;
        let asker = self.cloud.asker();
        Some(Arc::new(move |record: &str| {
            let Ok(question) = serde_json::from_str::<Value>(record) else {
                return Reply::Failed(ask::NO_ANSWER.into());
            };
            match asker(&question) {
                Answer::Text { text, off_topic } => Reply::Answer { text, off_topic },
                Answer::Failed(why) => Reply::Failed(why),
            }
        }))
    }

    /// Чат с ИИ есть у того, кому его открыли на сайте.
    fn watch_chat(&mut self, ctx: &Context) {
        let open = self.person.is_some() && self.cloud.chat_open();
        if open == self.app.chat().is_some() {
            return;
        }
        let wake = ctx.clone();
        let chat = open.then(|| {
            let site = chat::Site::new(self.cloud.clone(), self.settings.data.clone());
            Chat::new(Arc::new(site), Arc::new(move || wake.request_repaint()))
        });
        self.app.set_chat(chat);
    }

    /// Что редактор показывает о программе вокруг него.
    fn outer(&mut self, ctx: &Context) -> Outer {
        let update = self.cloud.update();
        Outer {
            update: update.available.then(|| windows::update_label(&update)),
            delivery: self.delivery(ctx),
            covered: self.window.is_some(),
            about: self.about.clone(),
            person: self.person.as_ref().map(|person| person.display_name.clone()),
        }
    }

    // ---- итог урока ----

    fn delivery(&mut self, ctx: &Context) -> Option<Delivery> {
        let id = self.sent.last()?;
        if self
            .delivery
            .as_ref()
            .is_none_or(|seen| seen.at.elapsed() >= LOOK_EVERY)
        {
            self.delivery = Some(Seen {
                at: Instant::now(),
                what: self.way(id),
            });
        }
        let what = self.delivery.as_ref()?.what.clone();
        if what.tone != Tone::Good {
            // пока итог не дошёл, строка меняется сама
            ctx.request_repaint_after(LOOK_EVERY);
        }
        Some(what)
    }

    /// Где итог урока на пути в MChat.
    fn way(&self, id: &str) -> Delivery {
        match self.cloud.delivery(id) {
            Some(Status::Sent { .. }) => {
                let credited = self
                    .sent
                    .iter()
                    .filter_map(|id| self.cloud.credited(id))
                    .find(|credited| credited.lessons + credited.courses > 0)
                    .map(credit)
                    .unwrap_or_default();
                return delivery(format!("Итог урока отправлен в MChat.{credited}"), Tone::Good);
            }
            Some(Status::Failed { error }) => {
                return delivery(
                    format!(
                        "MChat не принял итог урока: {error}. Отчёт сохранён на этом компьютере, покажите его \
                         преподавателю."
                    ),
                    Tone::Bad,
                );
            }
            Some(Status::Pending { .. }) | None => {}
        }
        if self.settings.site.is_none() {
            return delivery(
                "Отправка в MChat выключена в настройках (config.json: mchatUrl). Отчёт сохранён на этом компьютере.",
                Tone::Warning,
            );
        }
        if self.cloud.current().is_none() {
            return delivery(
                "MChat отключил этот компьютер от вашего аккаунта. Итог урока сохранён и уйдёт, когда вы войдёте \
                 ещё раз.",
                Tone::Warning,
            );
        }
        let offline = self.cloud.queue().offline;
        if !offline.is_empty() {
            return delivery(
                format!(
                    "Связи с MChat нет ({offline}). Итог урока уйдёт сам, как только она появится, хоть при \
                     следующем запуске."
                ),
                Tone::Warning,
            );
        }
        delivery("Отправляю итог урока в MChat…", Tone::Plain)
    }

    // ---- что записать в журнал ----

    /// Урок начался, кончился или не начался.
    fn watch_lesson(&mut self) {
        let journal = self.cloud.journal();
        let run = self.app.lesson();
        let running = run.filter(|run| run.stage() == Stage::Running);
        match (&self.going, running) {
            (None, Some(run)) => {
                let (lesson, regime) = (run.lesson().id.clone(), run.regime().name());
                journal.event(
                    "lesson.start",
                    json!({ "lesson": lesson, "kind": "editor", "mode": "editor", "regime": regime }),
                );
                self.cloud.log().say(&format!("урок {lesson}: начат ({regime})"));
                self.going = Some(Going {
                    lesson,
                    since: Instant::now(),
                });
            }
            (Some(going), None) => {
                let why = match run.and_then(LessonRun::session) {
                    Some(session) if completed(session) => "completed",
                    Some(_) => "stopped",
                    None => "window_closed",
                };
                self.lesson_ended(going, why);
                self.going = None;
            }
            _ => {}
        }
        let run = self.app.lesson();
        let problem = run.and_then(LessonRun::start_problem).map(str::to_string);
        if problem != self.start_problem {
            if let (Some(run), Some(why)) = (run, &problem) {
                journal.event(
                    "lesson.start_failed",
                    json!({ "lesson": run.lesson().id, "mode": "editor", "message": why }),
                );
            }
            self.start_problem = problem;
        }
        match run.map(LessonRun::queued) {
            Some(Queued::Done(file)) => {
                let id = file
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                if self.sent.last() != Some(&id) {
                    self.sent.push(id);
                    self.delivery = None;
                    self.cloud.kick();
                }
            }
            Some(Queued::Failed(why)) if self.going.is_none() && self.sent.is_empty() => {
                // повторять незачем: урок уже кончился, и причина на экране
                self.cloud
                    .log()
                    .say(&format!("итог урока не встал в очередь: {why}"));
                self.sent.push(String::new());
            }
            Some(Queued::NotYet) | None => {
                self.sent.clear();
                self.delivery = None;
            }
            _ => {}
        }
    }

    fn lesson_ended(&self, going: &Going, why: &str) {
        let seconds = going.since.elapsed().as_secs();
        self.cloud.journal().event(
            "lesson.end",
            json!({ "lesson": going.lesson, "kind": "editor", "seconds": seconds, "why": why }),
        );
        self.cloud
            .log()
            .say(&format!("урок {}: кончился ({why}), {seconds} с", going.lesson));
    }

    /// Проекты и готовые файлы: что вышло, а что нет, и какой проект открыт.
    fn watch_files(&mut self) {
        let journal = self.cloud.journal();
        let lesson = self.going.is_some();
        for what in self.app.editor.take_happened() {
            let (code, data) = match what {
                Happened::Opened {
                    took,
                    seconds: length,
                    tracks,
                    items,
                    missing,
                } => (
                    "project.opened",
                    json!({ "took": seconds(took), "seconds": length.round(), "tracks": tracks, "items": items,
                            "missing": missing, "lesson": lesson }),
                ),
                Happened::OpenFailed(why) => ("project.open_failed", json!({ "message": why })),
                Happened::SaveFailed(why) => ("project.save_failed", json!({ "message": why })),
                Happened::AutosaveFailed(why) => ("project.autosave_failed", json!({ "message": why })),
                Happened::ActionFailed { code, why } => {
                    ("action.failed", json!({ "action": code, "message": why }))
                }
                Happened::ImportFailed { extension, why } => {
                    ("import.failed", json!({ "message": why, "type": extension }))
                }
                Happened::Unpacked(done) => ("source.unpacked", prepared(&done)),
                Happened::Drawn(done) => ("source.drawn", prepared(&done)),
                Happened::CollectFailed(why) => ("collect.failed", json!({ "message": why })),
                Happened::Exported {
                    seconds: length,
                    rate,
                    took,
                } => (
                    "export.done",
                    json!({ "seconds": length.round(), "rate": rate, "took": seconds(took), "lesson": lesson }),
                ),
                Happened::ExportFailed(why) => ("export.failed", json!({ "message": why })),
                Happened::Recorded {
                    seconds: length,
                    tracks,
                    shift,
                } => (
                    "record.done",
                    json!({ "seconds": length.round(), "tracks": tracks, "shift": tenths(shift), "lesson": lesson }),
                ),
                Happened::RecordFailed(why) => ("record.failed", json!({ "message": why })),
                Happened::DelayMeasured(ms) => ("record.delay", json!({ "ms": tenths(ms) })),
                Happened::DelayFailed(why) => ("record.delay", json!({ "why": why })),
            };
            journal.event(code, data);
        }
        if self.screen != Screen::Editor {
            return;
        }
        let file = self.app.editor.session().file();
        if file == self.file.as_deref() {
            return;
        }
        self.file = file.map(Path::to_path_buf);
        // проекты уроков лежат в папке ученика и открываются из отчёта
        let own = self
            .file
            .as_ref()
            .filter(|file| !file.starts_with(&self.settings.students));
        if let (Some(person), Some(file)) = (&self.person, own) {
            self.cloud.log().say(&format!("проект {}", file.display()));
            if let Err(why) = self.recent.add(&person.user_id, file, files::now_ms()) {
                self.cloud
                    .log()
                    .say(&format!("список проектов не записался: {why}"));
            }
        }
    }

    fn watch_audio(&mut self) {
        let player = self.app.editor.player();
        let now = (player.output_problem().is_none(), player.rate());
        if self.audio == Some(now) {
            return;
        }
        let (found, rate) = now;
        let journal = self.cloud.journal();
        if !found && self.audio.is_some() {
            journal.event("audio.problem", json!({ "code": "lost" }));
        } else {
            journal.event("audio.device", json!({ "found": found, "rate": rate }));
        }
        let text = match player.output_problem() {
            Some(why) => format!("звук: {why}"),
            None => format!(
                "звук: {}, {rate} Гц",
                player.output_name().unwrap_or("карта без имени")
            ),
        };
        self.cloud.log().say(&text);
        self.audio = Some(now);
    }

    // ---- обновление ----

    /// Человек попросил обновиться: как только установщик скачан, программа закроется и отдаст ему
    /// место. Из редактора сначала уходят, как обычно: урок и несохранённое не пропадут.
    fn watch_update(&mut self, ctx: &Context) {
        if !self.install {
            return;
        }
        let update = self.cloud.update();
        match update.phase {
            Phase::Ready => {
                self.install = false;
                if self.screen == Screen::Editor {
                    self.window = None;
                    self.app.leave(Leave::Update, ctx);
                } else {
                    self.install_now(ctx);
                }
            }
            Phase::Idle if !update.error.is_empty() => {
                // не скачалось: почему, написано в окне обновления
                self.install = false;
                if self.screen != Screen::Editor {
                    self.window = Some(Window::Update);
                }
            }
            _ => {}
        }
    }

    fn install_now(&mut self, ctx: &Context) {
        match self.cloud.install_update(&self.installer) {
            Ok(()) => {
                self.updating.store(true, Ordering::SeqCst);
                self.app.close_now(ctx);
            }
            // причина видна в окне обновления
            Err(_) => self.window = Some(Window::Update),
        }
    }

    // ---- «Сообщить о проблеме» ----

    fn send_issue(&mut self) {
        let about = self.about_window();
        let Some(issue) = &mut self.issue else {
            return;
        };
        match self.cloud.report(&issue.report(), about) {
            Ok(id) => {
                issue.id = Some(id);
                issue.error = None;
            }
            Err(why) => issue.error = Some(why),
        }
    }

    fn save_issue(&mut self) {
        let Some(issue) = &mut self.issue else {
            return;
        };
        let Some(id) = &issue.id else {
            return;
        };
        let saved = system::desktop()
            .ok_or_else(|| "Рабочий стол не найден.".to_string())
            .and_then(|desktop| self.cloud.save_issue(id, &desktop));
        match saved {
            Ok(folder) => {
                issue.saved = Some(folder);
                issue.error = None;
            }
            Err(why) => issue.error = Some(why),
        }
    }

    /// Что с отправленным обращением.
    fn issue_state(&mut self, ctx: &Context) -> Sent {
        let Some(id) = self.issue.as_ref().and_then(|issue| issue.id.as_ref()) else {
            return Sent::Unknown;
        };
        if self
            .issue_sent
            .as_ref()
            .is_none_or(|seen| seen.at.elapsed() >= LOOK_EVERY)
        {
            self.issue_sent = Some(Seen {
                at: Instant::now(),
                what: self.cloud.issue_sent(id),
            });
        }
        let sent = self
            .issue_sent
            .as_ref()
            .map_or(Sent::Unknown, |seen| seen.what.clone());
        if matches!(sent, Sent::Queued { .. }) {
            ctx.request_repaint_after(LOOK_EVERY);
        }
        sent
    }

    /// Сведения об окне для обращения: числа и слова из списка, ничего личного.
    fn about_window(&self) -> Map<String, Value> {
        let editor = &self.app.editor;
        let (project, player) = (editor.project(), editor.player());
        let items: usize = project.tracks.iter().map(|track| track.items.len()).sum();
        let lesson = self.app.lesson().map(|run| {
            json!({
                "id": run.lesson().id,
                "regime": run.regime().name(),
                "running": run.stage() == Stage::Running,
                "step": run.session().map(|session| session.active() + 1),
            })
        });
        let about = json!({
            "screen": match self.screen {
                Screen::SignIn => "sign_in",
                Screen::Home => "home",
                Screen::Editor => "editor",
            },
            "theme": self.app.theme_choice().word(),
            "audio": { "found": player.output_problem().is_none(), "rate": player.rate() },
            "course": {
                "lessons": self.course.entries.len(),
                "broken": self.course.entries.iter().filter(|entry| entry.trouble.is_some()).count(),
            },
            "project": {
                "saved": editor.session().file().is_some(),
                "dirty": editor.session().is_dirty(),
                "tracks": project.tracks.len(),
                "items": items,
                "seconds": project.end().as_secs_f64().round(),
                "rate": project.sample_rate,
            },
            "lesson": lesson,
        });
        match about {
            Value::Object(about) => about,
            _ => Map::new(),
        }
    }

    // ---- просьбы других запусков ----

    /// Программу запустили ещё раз: показать это окно и сделать, что просили.
    fn hear_asks(&mut self, ctx: &Context) {
        let Some(asks) = &self.asks else {
            return;
        };
        let heard: Vec<Ask> = asks.try_iter().collect();
        for ask in heard {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
            if !ask.is_empty() {
                self.hear(ask, ctx);
            }
        }
    }

    fn hear(&mut self, ask: Ask, ctx: &Context) {
        if self.screen != Screen::Editor {
            self.waiting = ask;
            return;
        }
        let in_lesson = self.app.lesson().is_some();
        if !in_lesson && ask.lesson.is_none() {
            // свой проект открыт: просьба — то же, что файл, брошенный в окно
            self.app.open_paths(&ask.paths, ctx);
            return;
        }
        self.waiting = ask;
        if in_lesson {
            self.app.editor.notify(
                NoticeKind::Info,
                "Откроется, когда вы закончите урок и вернётесь на начальный экран",
            );
        } else {
            self.app.leave(Leave::Home, ctx);
        }
    }

    /// Начальный экран на месте: сделать то, что ждало.
    fn run_errand(&mut self, ctx: &Context) {
        if self.waiting.is_empty() {
            return;
        }
        let ask = std::mem::take(&mut self.waiting);
        if let Some(lesson) = ask.lesson.filter(|lesson| self.course.entry(lesson).is_some()) {
            self.choose(Some(lesson));
        }
        if !ask.paths.is_empty() {
            self.open(&ask.paths, ctx);
        }
        ctx.request_repaint();
    }

    /// Файлы бросили в окно, пока редактора не видно.
    fn keep_dropped(&mut self, ctx: &Context) {
        let dropped: Vec<PathBuf> = ctx.input(|input| {
            let files = input.raw.dropped_files.iter();
            files.map(|file| file.path().to_path_buf()).collect()
        });
        if !dropped.is_empty() {
            self.waiting.paths = dropped;
        }
    }

    /// Окно закрылось. Урок к этому времени закончен, если его не оборвала сама Windows.
    pub fn finish(&mut self) {
        if let Some(going) = self.going.take() {
            self.lesson_ended(&going, "window_closed");
        }
    }
}

impl eframe::App for StudioApp {
    fn logic(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.timed(|studio| studio.background(ctx));
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.timed(|studio| studio.show(ui));
    }

    fn on_exit(&mut self) {
        self.finish();
    }
}
