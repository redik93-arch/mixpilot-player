//! Окно ученика: последнее состояние программы MixPilot, что из него показать и что отправить
//! программе в ответ на щелчки и клавиши.

use crate::account::{self, Forget, SignIn};
use crate::course::{EditorLesson, ProjectState};
use crate::editor::{self, Teacher};
use crate::link::{AccountCall, Call, EditorCall, Event, JournalCall, Request, Server, StandCall};
use crate::mirror::{self, Knob};
use crate::model::{Lesson, LessonListItem, Mirror, ServerMessage, Session, Setting, Status, Video};
use crate::prefs::{Prefs, Regime, StartState};
use crate::video::{self, LessonVideo};
use crate::{
    bar, channel, courses, editor_lesson, full_mixer, issue, lesson, listen, media, report, rf, ribbon,
    screens, selfcheck, slides, stand, steps, tablet, update,
};
use egui::{Key, Modifiers, Ui};
use mixpilot_ui::{markdown, theme};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Как часто перерисовывать окно, пока играет запись: бегунок и часы идут плавно.
const PLAYING_FRAME: Duration = Duration::from_millis(33);
/// Ручку пульта, которую тянут, окно шлёт программе не чаще раза в 40 мс, как страница;
/// последнее значение доходит обязательно.
const KNOB_EVERY: Duration = Duration::from_millis(40);
/// Сколько окно ждёт, пока страница ученика, которую оно попросило открыть, подключится к
/// программе; дольше — остаётся кнопка «Открыть страницу в браузере».
const HANDOFF_WAIT: Duration = Duration::from_secs(25);

/// Урок ведёт страница ученика в браузере, если ученик сам попросил (стенд, курс «Звукоредактор»):
/// окно просит программу открыть её и уступает ей место — закрывается, когда страница
/// подключилась.
#[derive(Debug, Default)]
pub(crate) struct Handoff {
    /// Для какого режима окно попросило страницу: режим сменили — просит снова.
    pub(crate) mode: Option<String>,
    /// Когда попросило.
    pub(crate) asked: Option<Instant>,
    /// Что ответила программа: страница открывается или почему нет.
    pub(crate) answer: Option<Result<(), String>>,
}

impl Handoff {
    /// Окно ещё ждёт страницу: просьба ушла, программа не отказала, время не вышло.
    pub(crate) fn waiting(&self) -> bool {
        !matches!(self.answer, Some(Err(_))) && self.asked.is_some_and(|at| at.elapsed() < HANDOFF_WAIT)
    }
}

/// Окно запустили само по себе, без MixPilot (ярлык окна на панели задач): чем запустить
/// программу. Пробуется один раз, если связи нет с самого открытия окна.
struct Starter {
    after: Duration,
    start: Box<dyn FnOnce() -> bool>,
}

/// Часы плеера: последняя позиция от программы и когда она пришла. Между сообщениями позиция
/// досчитывается сама, пока запись играет.
#[derive(Debug, Clone, Copy)]
pub struct Clock {
    pos: f64,
    at: Instant,
    play: bool,
}

impl Default for Clock {
    fn default() -> Self {
        Clock {
            pos: 0.0,
            at: Instant::now(),
            play: false,
        }
    }
}

impl Clock {
    pub fn set(&mut self, pos: f64, play: bool) {
        *self = Clock {
            pos,
            at: Instant::now(),
            play,
        };
    }

    /// Позиция сейчас, секунды.
    pub fn now(&self) -> f64 {
        self.pos
            + if self.play {
                self.at.elapsed().as_secs_f64()
            } else {
                0.0
            }
    }

    pub fn playing(&self) -> bool {
        self.play
    }
}

/// Поля стартового экрана.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartForm {
    pub student: String,
    /// Урок звукооператора.
    pub lesson: String,
    pub start_state: StartState,
    /// Урок курса «Звукоредактор».
    pub editor_lesson: String,
    /// Режим урока курса «Звукоредактор».
    pub regime: Regime,
}

/// Список уроков программы.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) enum LessonList {
    /// Ещё не спрашивали — или связь пропадала, и программа могла смениться.
    #[default]
    Unknown,
    /// Спросили, ждём ответа.
    Loading,
    /// Все уроки программы, обоих курсов.
    Ready(Vec<LessonListItem>),
    Failed(String),
}

impl LessonList {
    /// Все уроки, какие уже известны.
    pub(crate) fn all(&self) -> &[LessonListItem] {
        match self {
            LessonList::Ready(list) => list,
            _ => &[],
        }
    }
}

/// Открытая теория: текст приходит от программы не сразу.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theory {
    pub file: String,
    pub text: Option<String>,
}

/// Что человек сделал в этом кадре. Экраны только складывают это сюда, а выполняет окно в конце
/// кадра.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Action {
    Start,
    PickMode(Option<String>),
    /// Настройка с первого экрана: кто считает звук дома, чем стенд играет записи, в чём работать
    /// в курсе «Звукоредактор».
    Setting(Setting, String),
    /// Настройка со стартового экрана стенда: чем играть записи, адрес пульта.
    Stand(StandCall),
    /// Открыть поле адреса пульта с этим адресом или закрыть его (`None`).
    EditMixerHost(Option<String>),
    /// Вести урок на странице ученика в браузере, как раньше (стенд или курс «Звукоредактор»): до
    /// следующего запуска MixPilot.
    ToBrowser,
    /// Действие преподавателя в курсе «Звукоредактор»: с PIN, если программа его требует.
    Teacher(Teacher),
    /// В окне PIN нажали «Ок» (введённый PIN) или «Отмена».
    Pin(Option<String>),
    /// Записать ли эталон урока: «Записать эталон» или «Отмена».
    ConfirmReference(bool),
    /// Кнопка курса «Звукоредактор»: урок в REAPER, пробы стенда.
    Editor(EditorCall),
    /// «Дальше» в уроке «Звукоредактора»; `true` — ученик согласился идти дальше с
    /// невыполненными проверками.
    Advance(bool),
    /// Послушать свой файл или эталон, остановить.
    Listen(listen::Ask),
    /// Транспорт REAPER с ленты проекта.
    Transport(ribbon::Transport),
    Seek(f64),
    TogglePlay,
    Step(i32),
    Finish,
    Reset,
    Theory(String),
    Open(String),
    DismissError,
    Knob(Knob),
    /// Сдвинуть видео относительно звука, мс.
    Calibrate(i32),
    /// Развернуть видео урока или свернуть его в полоску.
    VideoShown(bool),
    /// Полный пульт (интерфейс Ui24R) вместо экрана урока или назад к видео.
    FullMixer(bool),
    /// Полоса урока под полным пультом: подробная или короткая.
    FullMixerMore(bool),
    /// Открыть полный пульт ещё раз: не открылся или остановился.
    FullMixerRetry,
    /// Тема окна: «Как в системе», «Светлая» или «Тёмная».
    Theme(theme::Choice),
    /// Кнопка входа через MChat.
    Account(AccountCall),
    /// Спросить, убрать ли ученика с этого компьютера.
    AskForget {
        user: String,
        name: String,
    },
    /// Закрыть этот вопрос.
    CloseForget,
    /// Спросить сайт о заданиях из курсов заново.
    RefreshCourses,
    /// Поставить урок в список «Урок».
    PickLesson(String),
    /// Журнал работы программы в MChat.
    Journal(JournalCall),
    /// Открыть страницу сайта в браузере (курс, урок курса).
    OpenSite(String),
    /// Кнопка обновления, записей уроков или точки доступа.
    Call(Call),
    /// Открыть или закрыть сообщение о новой версии.
    UpdateDialog(bool),
    /// Убрать ошибку обновления из строки состояния.
    DismissUpdateError,
    /// Открыть или закрыть сообщение о записях уроков.
    MediaDialog(bool),
    /// Открыть окно о планшете или закрыть его (`None`).
    Tablet(Option<tablet::Dialog>),
    /// «Прямое подключение»: окно о точке доступа, и она сразу включается.
    DirectConnect,
    /// «Проверить стенд»: экран проверки; проверка начинается, если она не идёт.
    OpenCheck,
    /// Проверить ещё раз.
    RepeatCheck,
    /// Закрыть экран проверки.
    CloseCheck,
    /// «Сообщить о проблеме»; с экрана проверки — с её итогом.
    OpenIssue(Option<Value>),
    CloseIssue,
    SendIssue,
    /// Сохранить отправленное обращение папкой на рабочий стол.
    SaveIssue,
    /// Тренажёр «Радиосистемы»: открыть, закрыть, начать заново, звук.
    Rf(rf::Call),
}

/// Сводка закончившегося урока: к какому отчёту и что пришло от программы.
pub(crate) struct Report {
    /// Отчёт, к которому сводка: у следующего урока она своя.
    pub file: String,
    /// `None` — ещё не пришла; ошибка — программа её не отдала (старая программа или обрыв).
    pub summary: Option<Result<crate::model::Summary, String>>,
}

pub struct StudentApp {
    pub(crate) server: Box<dyn Server>,
    pub(crate) connected: bool,
    pub(crate) status: Option<Status>,
    pub(crate) lesson: Option<Lesson>,
    /// Урок курса «Звукоредактор» в REAPER, когда открыт он.
    pub(crate) editor_lesson: Option<EditorLesson>,
    /// Последний снимок проекта, открытого в REAPER.
    pub(crate) project: Option<Arc<ProjectState>>,
    pub(crate) session: Option<Session>,
    /// Пульт урока, как его прислала программа.
    pub(crate) mirror: Option<Mirror>,
    /// Видео урока, пока урок на экране.
    video: Option<LessonVideo>,
    /// Видео было на экране в этом кадре: нет — видео закрывается.
    video_shown: bool,
    /// Видео урока развёрнуто (`true`) или свёрнуто в полоску (`false`), как решил ученик; `None` —
    /// само: в низком окне видео свёрнуто.
    video_open: Option<bool>,
    /// Высота плашки над пультом, строки под ним (или плитки «Пульт урока — на странице /mixer»),
    /// как её намерили в прошлом кадре: в узком окне они переносятся.
    lesson_below: f32,
    /// Калибровка видео, мс: на столько видео сдвинуто относительно звука.
    pub(crate) calib_ms: i32,
    pub(crate) clock: Clock,
    /// Список уроков.
    pub(crate) lessons: LessonList,
    pub(crate) form: StartForm,
    /// Вход через MChat: какая кнопка ждёт ответа, что не вышло.
    pub(crate) sign_in: SignIn,
    /// Задания из курсов MChat.
    pub(crate) courses: courses::Board,
    /// Выключатель журнала ждёт ответа программы.
    pub(crate) journal_busy: bool,
    pub(crate) journal_error: Option<String>,
    /// Обновление программы.
    pub(crate) update: update::Board,
    /// Записи уроков по сети.
    pub(crate) media: media::Board,
    /// Пульт на планшете и прямое подключение.
    pub(crate) tablet: tablet::Board,
    /// «Проверить стенд».
    pub(crate) check: selfcheck::Board,
    /// Стенд: адрес пульта, чем играть записи.
    pub(crate) stand: stand::Board,
    /// Курс «Звукоредактор»: преподаватель, пробы стенда, что ждёт ответа программы.
    pub(crate) editor: editor::Board,
    /// Урок «Звукоредактора» в REAPER: экскурсия, тест, заметка, лента.
    pub(crate) desk: editor_lesson::Desk,
    /// Картинки экскурсий урока.
    pub(crate) pictures: slides::Pictures,
    /// Послушать свой файл и эталон.
    pub(crate) listen: listen::Listen,
    /// В чём работали в курсе «Звукоредактор», когда спрашивали уроки: у MixPilot Studio у уроков
    /// свои названия и модули, и выбор сменился — уроки спрашиваются заново.
    lessons_app: Option<String>,
    /// Окно «Сообщить о проблеме», пока оно открыто.
    pub(crate) issue: Option<issue::Dialog>,
    /// Тренажёр «Радиосистемы», пока он открыт.
    pub(crate) rf: Option<rf::Trainer>,
    /// В каком режиме занимались в прошлый раз: его карточка на первом экране подписана.
    pub(crate) last_mode: Option<String>,
    /// Панель канала виртуального пульта (дома), пока она открыта.
    pub(crate) channel_panel: Option<channel::Panel>,
    /// Полный пульт: интерфейс Ui24R во всё окно.
    pub(crate) full: full_mixer::Board,
    /// Сводка закончившегося урока для экрана «Урок закончен».
    pub(crate) report: Option<Report>,
    /// Окно закрывается само: программа остановилась, чтобы поставить новую версию, или урок
    /// открылся на странице в браузере.
    quit: bool,
    /// Окно открывает страницу ученика для «Звукоредактора» (и для стенда, если ученик попросил).
    pub(crate) handoff: Handoff,
    /// Чем запустить MixPilot, если окно открыли без него.
    starter: Option<Starter>,
    /// Когда окно открылось.
    opened: Instant,
    /// Окно само запустило MixPilot и ждёт его.
    pub(crate) starting: bool,
    /// Окно просили показать поверх остальных: ещё раз в следующем кадре, когда оно развернулось.
    focus_again: bool,
    ctx: egui::Context,
    prefs_file: Option<PathBuf>,
    /// Тема окна: что выбрал человек и где это записано.
    pub(crate) look: theme::Look,
    /// Нажали «Начать урок»: программа открывает урок.
    pub(crate) busy: bool,
    /// Программа сохраняет режим или настройку с первого экрана.
    pub(crate) saving: bool,
    /// Что выбрано в настройках, пока программа это ещё не сохранила: выбор виден сразу, как на
    /// странице ученика.
    pub(crate) wanted: HashMap<Setting, String>,
    /// Что не получилось: от программы или у самого окна. Щелчок по сообщению закрывает его.
    pub(crate) error: Option<String>,
    pub(crate) theory: Option<Theory>,
    /// Когда какая ручка пульта ушла программе в последний раз.
    knob_sent: HashMap<String, Instant>,
    /// Значения ручек, которые ждут своей очереди: прошлое ушло меньше 40 мс назад.
    knob_waiting: HashMap<String, Value>,
    opener: Box<dyn FnMut(&str)>,
}

/// Открыть адрес в браузере, который выбран в системе.
fn open_in_browser(url: &str) {
    let program = if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(program).arg(url).spawn();
}

impl StudentApp {
    /// Окно, которое говорит с программой `server`. `prefs_file` — где окно помнит имя ученика.
    pub fn new(ctx: &egui::Context, server: Box<dyn Server>, prefs_file: Option<PathBuf>) -> StudentApp {
        theme::apply(ctx);
        // у прокрутки тонкая полоска видна и без наведения: сразу понятно, что в шаге урока или
        // в пульте есть ещё — дальше вниз или вбок
        ctx.all_styles_mut(|style| style.spacing.scroll.dormant_handle_opacity = 0.45);
        let look = theme::Look::new(ctx, None);
        let prefs = prefs_file.as_deref().map(Prefs::load).unwrap_or_default();
        StudentApp {
            server,
            connected: false,
            status: None,
            lesson: None,
            editor_lesson: None,
            project: None,
            session: None,
            mirror: None,
            video: None,
            video_shown: false,
            video_open: None,
            lesson_below: 0.0,
            calib_ms: prefs.calib_ms,
            clock: Clock::default(),
            lessons: LessonList::Unknown,
            form: StartForm {
                student: prefs.student,
                lesson: String::new(),
                start_state: prefs.start_state,
                editor_lesson: String::new(),
                regime: prefs.regime,
            },
            prefs_file,
            last_mode: Some(prefs.last_mode.clone()).filter(|m| !m.is_empty()),
            look,
            sign_in: SignIn::default(),
            courses: courses::Board::default(),
            journal_busy: false,
            journal_error: None,
            update: update::Board::default(),
            media: media::Board::default(),
            tablet: tablet::Board::default(),
            check: selfcheck::Board::default(),
            stand: stand::Board::default(),
            editor: editor::Board::default(),
            desk: editor_lesson::Desk::default(),
            pictures: slides::Pictures::default(),
            listen: listen::Listen::default(),
            lessons_app: None,
            issue: None,
            rf: None,
            channel_panel: None,
            full: full_mixer::Board::default(),
            report: None,
            quit: false,
            handoff: Handoff::default(),
            starter: None,
            opened: Instant::now(),
            starting: false,
            focus_again: false,
            ctx: ctx.clone(),
            busy: false,
            saving: false,
            wanted: HashMap::new(),
            error: None,
            theory: None,
            knob_sent: HashMap::new(),
            knob_waiting: HashMap::new(),
            opener: Box::new(open_in_browser),
        }
    }

    /// Где окно помнит тему (один файл на все окна MixPilot, [`theme::choice_file`]): тема
    /// читается оттуда сразу.
    pub fn use_theme_file(&mut self, file: Option<PathBuf>) {
        self.look = theme::Look::new(&self.ctx, file);
    }

    /// Поставить тему, как если бы её выбрал человек. Тесты снимают так окно в светлой теме.
    pub fn set_theme(&mut self, choice: theme::Choice) {
        self.look.choose(&self.ctx, choice);
    }

    /// Чем открывать отчёт и страницы в браузере. Тесты подставляют сюда своё.
    pub fn set_opener(&mut self, opener: Box<dyn FnMut(&str)>) {
        self.opener = opener;
    }

    /// Чем показывать в окне страницу пульта и где ей держать своё. Не задано — вместо страницы окно
    /// предлагает браузер.
    pub fn set_mixer_pages(&mut self, folder: PathBuf, open: full_mixer::OpenPage) {
        self.full.use_pages(folder, open);
    }

    /// Окно запустили без MixPilot: если за `after` после открытия связи так и не было, окно
    /// запускает программу этим (`true` — запустило). Один раз: программу, которую потом
    /// остановили, окно назад не поднимает.
    pub fn set_starter(&mut self, after: Duration, start: Box<dyn FnOnce() -> bool>) {
        self.starter = Some(Starter { after, start });
    }

    pub fn status(&self) -> Option<&Status> {
        self.status.as_ref()
    }

    pub fn session(&self) -> Option<&Session> {
        self.session.as_ref()
    }

    pub fn form(&self) -> &StartForm {
        &self.form
    }

    /// Окно закрывают: сказать программе, что ученик ушёл. Вызывается при выходе.
    pub fn closing(&mut self) {
        self.server.closing();
    }

    /// Окно закрывается само: программа остановилась, чтобы поставить новую версию, и установщику
    /// нужно заменить файлы окна.
    pub fn quitting(&self) -> bool {
        self.quit
    }

    /// Дома, без пульта: окно и есть пульт урока.
    pub(crate) fn home(&self) -> bool {
        self.status.as_ref().is_some_and(|s| s.home)
    }

    /// Урок звукооператора ведёт это окно: дома и на стенде, если ученик не попросил страницу в
    /// браузере.
    pub(crate) fn leads(&self) -> bool {
        self.status
            .as_ref()
            .is_some_and(|s| s.home || (s.stand() && !self.stand.to_browser))
    }

    /// Урок звукооператора идёт.
    pub(crate) fn running(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|s| s.running() && !s.for_editor())
    }

    pub(crate) fn playing(&self) -> bool {
        self.status.as_ref().is_some_and(|s| s.playing)
    }

    /// Разобрать всё, что пришло от программы.
    fn take_events(&mut self) {
        for event in self.server.events() {
            self.apply(event);
        }
        self.follow_courses();
        self.follow_status();
    }

    /// Что окно делает само по состоянию программы: раз за запуск просит проверить обновления и
    /// записи уроков, открывает сообщение о новой версии и о недостающих записях (не посреди
    /// урока и не поверх другого окна), спрашивает, что с отправленным обращением, забирает итог
    /// проверки видео.
    fn follow_status(&mut self) {
        self.check.poll_video();
        if let Some(id) = self.issue.as_mut().and_then(issue::Dialog::due) {
            self.server.request(Request::IssueState(id));
        }
        if let Some(at) = self.issue.as_ref().and_then(|d| d.look_at) {
            self.ctx
                .request_repaint_after(at.saturating_duration_since(std::time::Instant::now()));
        }
        if !self.connected || self.status.is_none() {
            return;
        }
        let (updates, records) = self.status.as_ref().map_or((false, false), |s| {
            (
                s.update.as_ref().is_some_and(|u| u.enabled),
                s.media.as_ref().is_some_and(|m| m.enabled),
            )
        });
        if updates && !self.update.checked {
            self.update.checked = true;
            self.server.request(Request::Call(Call::CheckUpdate));
        }
        if records && !self.media.checked {
            self.media.checked = true;
            self.server.request(Request::Call(Call::CheckMedia));
        }
        if self.running() || self.dialog_open() {
            return;
        }
        let new_version = update::offered(self)
            .and_then(|u| u.latest.clone())
            .filter(|latest| self.update.shown_for.as_ref() != Some(latest));
        if let Some(latest) = new_version {
            self.update.shown_for = Some(latest);
            self.update.dialog = true;
            return;
        }
        let missing = self
            .status
            .as_ref()
            .and_then(|s| s.media.as_ref())
            .is_some_and(|m| m.enabled && m.missing_files > 0 && m.phase == "idle");
        if missing && !self.media.shown {
            self.media.shown = true;
            self.media.dialog = true;
        }
    }

    /// Задания из курсов перечитываются, когда вошёл другой ученик или программа говорит, что они
    /// сменились: в состоянии, которое приходит пять раз в секунду, их самих нет.
    fn follow_courses(&mut self) {
        let wanted = self.status.as_ref().and_then(|status| {
            let account = status.sign_in()?;
            Some((account.active.as_ref()?.user_id.clone(), account.courses?.rev))
        });
        if wanted == self.courses.asked {
            return;
        }
        if wanted.is_none() {
            self.courses.reply = None;
        }
        if wanted.is_some() && self.connected {
            self.server.request(Request::Courses);
        }
        self.courses.asked = wanted;
    }

    /// Спросить уроки, если их ещё не спрашивали. Уроки, полученные, пока курс «Звукоредактор» шёл
    /// в другом редакторе, спрашиваются заново: у MixPilot Studio у уроков свои названия.
    fn want_lessons(&mut self) {
        let app = self.status.as_ref().and_then(|s| s.editor_app.clone());
        let settled = matches!(self.lessons, LessonList::Ready(_) | LessonList::Failed(_));
        if settled && self.lessons_app != app {
            self.lessons = LessonList::Unknown;
        }
        if self.lessons == LessonList::Unknown && self.connected {
            self.lessons = LessonList::Loading;
            self.lessons_app = app;
            self.server.request(Request::Lessons);
        }
    }

    fn apply(&mut self, event: Event) {
        match event {
            Event::Link(up) => {
                self.connected = up;
                // программа после обрыва панель не помнит: подписаться заново
                if let (true, Some(panel)) = (up, &self.channel_panel) {
                    self.server.send(panel.target.request());
                }
                // сводка не пришла из-за обрыва — спросить ещё раз
                if let (true, Some(report)) = (up, &mut self.report) {
                    if matches!(report.summary, Some(Err(_))) {
                        report.summary = None;
                        self.server.request(Request::Summary);
                    }
                }
                // программа могла перезапуститься с другими уроками и заданиями
                self.lessons = LessonList::Unknown;
                self.courses.asked = None;
                if !up {
                    // программа остановилась, чтобы поставить новую версию: установщику нужно
                    // заменить и файлы окна, а новая программа откроет окно сама
                    let installing = self
                        .status
                        .as_ref()
                        .and_then(|s| s.update.as_ref())
                        .is_some_and(|u| matches!(u.phase.as_str(), "starting" | "installing"));
                    if installing {
                        self.quit = true;
                    }
                    self.busy = false;
                    self.saving = false;
                    self.sign_in.busy = None;
                    self.journal_busy = false;
                    self.tablet.busy = false;
                    self.stand.host_busy = false;
                    self.editor.working = None;
                    if let Some(dialog) = &mut self.issue {
                        dialog.busy = false;
                    }
                    // замершие метры врут: пульт вернётся с первым сообщением программы
                    self.mirror = None;
                    self.knob_waiting.clear();
                }
            }
            Event::Message(message) => self.message(message),
            Event::Lessons(result) => {
                if let Ok(list) = &result {
                    let usable = |l: &&LessonListItem| l.for_operator() && l.error.is_none();
                    let known = list.iter().filter(usable).any(|l| l.id == self.form.lesson);
                    if !known {
                        self.form.lesson = list.iter().find(usable).map(|l| l.id.clone()).unwrap_or_default();
                    }
                    // курс «Звукоредактор», как на странице: выбранный урок остаётся, пока он есть в
                    // списке; нет — первый урок без ошибки, а нет и такого — первый
                    let editor: Vec<&LessonListItem> = list.iter().filter(|l| l.for_editor()).collect();
                    if !editor.iter().any(|l| l.id == self.form.editor_lesson) {
                        self.form.editor_lesson = editor
                            .iter()
                            .find(|l| l.error.is_none())
                            .or(editor.first())
                            .map(|l| l.id.clone())
                            .unwrap_or_default();
                    }
                }
                self.lessons = match result {
                    Ok(list) => LessonList::Ready(list),
                    Err(why) => LessonList::Failed(why),
                };
            }
            Event::Saved(result) => {
                self.saving = false;
                if let Err(why) = result {
                    self.wanted.clear();
                    self.error = Some(why);
                }
                self.settle();
            }
            Event::Image(path, picture) => self.pictures.arrived(&self.ctx, path, picture),
            Event::Clip(path, file) => self.listen.fetched(&path, file),
            Event::RfPack(result) => {
                if let Some(trainer) = &mut self.rf {
                    trainer.pack_arrived(result);
                }
            }
            Event::Summary(result) => {
                if let Some(report) = &mut self.report {
                    report.summary = Some(result);
                }
            }
            Event::RfSongProgress(done, total) => {
                if let Some(trainer) = &mut self.rf {
                    trainer.song_progress(done, total);
                }
            }
            Event::RfSong(loaded) => {
                if let Some(trainer) = &mut self.rf {
                    trainer.song_arrived(loaded);
                }
            }
            Event::Theory(result) => {
                if let Some(theory) = &mut self.theory {
                    theory.text = Some(result.unwrap_or_else(|why| why));
                }
            }
            // не пришли — программа перезапускается: придут со следующим изменением
            Event::Courses(result) => {
                if let Ok(reply) = result {
                    self.courses.reply = Some(reply);
                }
            }
            Event::Done(Request::Account(call), result) => {
                self.sign_in.busy = None;
                match result {
                    Ok(answer) => {
                        let unlinked = answer.get("unlinked").and_then(Value::as_bool);
                        if matches!(call, AccountCall::Forget(_)) && unlinked == Some(false) {
                            self.sign_in.note = Some(account::NOT_UNLINKED.into());
                        }
                    }
                    Err(why) => self.sign_in.error = Some(why),
                }
            }
            Event::Done(Request::RefreshCourses, result) => self.courses.error = result.err(),
            Event::Done(Request::Journal(_), result) => {
                self.journal_busy = false;
                self.journal_error = result.err();
            }
            Event::Done(Request::Call(call), result) => self.called(call, result),
            Event::Done(Request::Stand(call), result) => self.stand_saved(call, result),
            Event::Done(Request::Editor(call), result) => editor::done(self, call, result),
            Event::Done(Request::SendIssue(_), result) => {
                if let Some(dialog) = &mut self.issue {
                    dialog.busy = false;
                    match result {
                        Ok(answer) => dialog.sent(&answer),
                        Err(why) => dialog.error = Some(why),
                    }
                }
            }
            Event::Done(..) => {}
            // не вышло узнать — прикладывать нечего, но написать и отправить можно
            Event::IssueDraft(result) => {
                if let Some(dialog) = &mut self.issue {
                    dialog.draft = Some(result.unwrap_or(crate::model::IssueDraft {
                        files: Vec::new(),
                        enabled: true,
                    }));
                }
            }
            Event::IssueState(result) => {
                if let Some(dialog) = &mut self.issue {
                    dialog.heard(result);
                }
            }
            Event::Check(event) => self.check.take(event),
            Event::Latency(ms) => self.check.add_window(selfcheck::latency_item(ms)),
        }
    }

    /// Программа ответила на настройку стенда: плеер переключён (а REAPER, может быть, открыт и
    /// держит звуковую карту пульта), адрес пульта сохранён — или почему нет.
    fn stand_saved(&mut self, call: StandCall, result: Result<Value, String>) {
        match call {
            StandCall::Player(_) => {
                self.saving = false;
                match result {
                    Ok(answer) => {
                        if answer.get("reaperOpen").and_then(Value::as_bool) == Some(true) {
                            self.stand.note = Some(stand::REAPER_OPEN.into());
                        }
                    }
                    Err(why) => {
                        self.wanted.remove(&Setting::StandPlayer);
                        self.stand.note = Some(why);
                    }
                }
                self.settle();
            }
            StandCall::MixerHost(_) => {
                self.stand.host_busy = false;
                match result {
                    Ok(_) => self.stand.host = None,
                    Err(why) => {
                        self.stand.host_error = Some(why);
                        // курсор — снова в поле: опечатку правят сразу, не щёлкая по нему
                        self.stand.host_focus = true;
                    }
                }
            }
        }
    }

    /// Программа ответила на кнопку обновления, записей, точки доступа или сохранения обращения.
    fn called(&mut self, call: Call, result: Result<Value, String>) {
        match call {
            // старая программа или нет сети — не страшно
            Call::CheckUpdate => {}
            Call::InstallUpdate => self.update.error = result.err(),
            Call::CheckMedia | Call::DownloadMedia | Call::CancelMedia => self.media.error = result.err(),
            Call::HotspotStart | Call::HotspotStop | Call::HotspotRepair | Call::HotspotPrepare { .. } => {
                self.tablet.busy = false;
                self.tablet.error = result.err();
            }
            Call::OpenPage => self.handoff.answer = Some(result.map(|_| ())),
            Call::SaveIssue(_) => {
                if let Some(dialog) = &mut self.issue {
                    dialog.busy = false;
                    match result {
                        Ok(answer) => {
                            dialog.saved = Some(
                                answer
                                    .get("folder")
                                    .and_then(Value::as_str)
                                    .unwrap_or("на рабочий стол")
                                    .to_string(),
                            );
                        }
                        Err(why) => dialog.error = Some(why),
                    }
                }
            }
        }
    }

    /// «Звукоредактор» (и стенд, если ученик попросил) ведёт страница ученика: окно просит
    /// программу открыть её — так же, как это делает MixPilot при запуске, окном браузера без
    /// адресной строки, — и закрывается, когда страница подключилась: тогда окон ученика у
    /// программы два. Старая программа окон не считает — у неё остаётся кнопка.
    fn hand_off(&mut self, status: &Status) {
        let Some(windows) = status.windows else {
            return;
        };
        if !self.connected {
            return;
        }
        if self.handoff.mode != status.mode {
            self.handoff = Handoff {
                mode: status.mode.clone(),
                asked: Some(Instant::now()),
                answer: None,
            };
            self.server.request(Request::Call(Call::OpenPage));
            return;
        }
        if matches!(self.handoff.answer, Some(Ok(()))) && windows >= 2 {
            self.quit = true;
        }
    }

    /// Окно открыли без MixPilot: связи нет с самого открытия — запустить программу, один раз.
    fn start_program_if_alone(&mut self, ctx: &egui::Context) {
        if self.connected || self.status.is_some() {
            self.starter = None;
            return;
        }
        let Some(starter) = &self.starter else {
            return;
        };
        let waited = self.opened.elapsed();
        if waited < starter.after {
            ctx.request_repaint_after(starter.after - waited);
            return;
        }
        if let Some(starter) = self.starter.take() {
            self.starting = (starter.start)();
        }
    }

    /// Начать проверку: у программы и у окна.
    fn start_check(&mut self) {
        self.check.restart();
        self.server.request(Request::SelfCheck);
        self.server.request(Request::Latency);
        self.check
            .add_window(selfcheck::window_item(self.ctx.content_rect().size()));
        let ctx = self.ctx.clone();
        self.check.video = Some(selfcheck::check_video(
            self.lessons.all(),
            self.server.video(),
            move || ctx.request_repaint(),
        ));
        self.check.poll_video();
    }

    fn message(&mut self, message: ServerMessage) {
        match message {
            ServerMessage::Hello {
                status,
                lesson,
                editor_lesson,
                session,
                mirror,
                project,
                pos,
                play,
            } => {
                self.status = Some(*status);
                self.lesson = lesson.map(|l| *l);
                self.editor_lesson = editor_lesson.map(|l| *l);
                self.set_session(session.map(|s| *s));
                self.mirror = mirror.map(|m| *m);
                self.project = project.map(|p| Arc::new(*p));
                if let Some(pos) = pos {
                    self.clock.set(pos, play);
                }
            }
            ServerMessage::State {
                status,
                session,
                mirror,
            } => {
                self.status = Some(*status);
                self.set_session(session.map(|s| *s));
                self.mirror = mirror.map(|m| *m);
            }
            ServerMessage::Lesson { lesson, editor } => {
                self.lesson = lesson.map(|l| *l);
                self.editor_lesson = editor.map(|l| *l);
            }
            ServerMessage::Project(project) => self.project = project.map(|p| Arc::new(*p)),
            ServerMessage::Pos { pos, play } => self.clock.set(pos, play),
            ServerMessage::Error(text) => {
                self.busy = false;
                self.error = Some(text);
            }
            // MixPilot запустили с ярлыка, а окно уже открыто: показать его, а не открывать второе
            ServerMessage::Front => {
                self.ctx
                    .send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                self.focus_again = true;
                self.ctx.request_repaint();
            }
            ServerMessage::MixerDetail(detail) => match (detail, &mut self.channel_panel) {
                (Some(detail), Some(panel)) if panel.target.matches(&detail) => {
                    panel.detail = Some(detail);
                }
                // программа говорит, что панели нет (уже не дома)
                (None, Some(_)) => self.channel_panel = None,
                _ => {}
            },
            ServerMessage::Other => {}
        }
        self.follow_editor_run();
        self.settle();
    }

    /// MixPilot Studio открыл новое окно урока: «Открываем MixPilot Studio…» больше не нужно.
    fn follow_editor_run(&mut self) {
        let Some(status) = &self.status else {
            return;
        };
        if !self.busy || !status.editor {
            return;
        }
        let started = status.editor_run.as_ref().map(|r| r.started_at);
        if started.is_some() && started != self.editor.seen_run {
            self.busy = false;
        }
    }

    /// Урок открылся, закончился или сменился: «Открываем проект…» больше не нужно.
    fn set_session(&mut self, session: Option<Session>) {
        let key = |s: &Option<Session>| s.as_ref().map(|s| (s.status.clone(), s.lesson_id.clone()));
        if session.is_some() && key(&session) != key(&self.session) {
            self.busy = false;
        }
        self.session = session;
    }

    /// Программа сохранила выбранное: показываем уже её состояние.
    fn settle(&mut self) {
        if self.saving {
            return;
        }
        let status = self.status.as_ref();
        self.wanted
            .retain(|setting, value| status.is_none_or(|s| s.setting(*setting) != value.as_str()));
    }

    /// Что выбрано в настройке, даже если программа ещё не сохранила. Пока программа не прислала
    /// состояние — `None`.
    pub(crate) fn shown(&self, setting: Setting) -> Option<&str> {
        match self.wanted.get(&setting) {
            Some(value) => Some(value.as_str()),
            None => self.status.as_ref().map(|s| s.setting(setting)),
        }
    }

    fn act(&mut self, action: Action) {
        match action {
            Action::Start => self.start(),
            Action::PickMode(mode) => {
                // режим, в котором занимались, запоминается: на первом экране он подписан
                let last = mode
                    .clone()
                    .or_else(|| self.status.as_ref().and_then(|s| s.mode.clone()));
                if let Some(last) = last.filter(|m| !m.is_empty()) {
                    if let Some(file) = &self.prefs_file {
                        let mut prefs = Prefs::load(file);
                        prefs.last_mode = last.clone();
                        let _ = prefs.save(file);
                    }
                    self.last_mode = Some(last);
                }
                self.saving = true;
                self.server.request(Request::Mode(mode));
            }
            Action::Setting(setting, value) => {
                self.saving = true;
                self.wanted.insert(setting, value.clone());
                self.server.request(Request::Setting(setting, value));
            }
            Action::Stand(call) => {
                match &call {
                    // выбор виден сразу, пока программа переключает плеер
                    StandCall::Player(value) => {
                        self.saving = true;
                        self.wanted.insert(Setting::StandPlayer, value.clone());
                        self.stand.note = None;
                    }
                    StandCall::MixerHost(_) => {
                        self.stand.host_busy = true;
                        self.stand.host_error = None;
                    }
                }
                self.server.request(Request::Stand(call));
            }
            Action::EditMixerHost(host) => {
                self.stand.host_focus = host.is_some();
                self.stand.host = host;
                self.stand.host_error = None;
            }
            Action::ToBrowser => {
                if self.status.as_ref().is_some_and(|s| s.editor) {
                    self.editor.to_browser = true;
                } else {
                    self.stand.to_browser = true;
                }
            }
            Action::Teacher(what) => self.teacher(what),
            Action::Pin(typed) => {
                let pending = self.editor.asking.take();
                self.editor.typed.clear();
                if let (Some(pin), Some(what)) = (typed, pending) {
                    self.editor.pin = Some(pin);
                    self.teacher(what);
                }
            }
            Action::ConfirmReference(yes) => {
                let reference = self.editor.confirm.take();
                if let (true, Some(reference)) = (yes, reference) {
                    let pin = self.teacher_pin().unwrap_or_default();
                    self.editor.notes = None;
                    self.act(Action::Editor(EditorCall::Reference {
                        lesson: reference.lesson,
                        pin,
                    }));
                }
            }
            Action::Editor(call) => {
                self.editor.working = Some(call.clone());
                self.editor.error = None;
                if call == EditorCall::Render {
                    self.editor.probe = None;
                }
                self.server.request(Request::Editor(call));
            }
            Action::Advance(confirmed) => {
                if let Some(call) = editor_lesson::advance(self, confirmed) {
                    self.act(Action::Editor(call));
                }
            }
            Action::Listen(ask) => {
                if let Some(clip) = self.listen.ask(ask) {
                    self.server.request(Request::Clip {
                        path: clip.path(),
                        to: clip.file(),
                    });
                }
            }
            Action::Transport(transport) => {
                let command = match transport {
                    ribbon::Transport::Play => json!({ "type": "transport", "action": "play" }),
                    ribbon::Transport::Stop => json!({ "type": "transport", "action": "stop" }),
                    ribbon::Transport::Seek(pos) => {
                        json!({ "type": "transport", "action": "seek", "pos": pos })
                    }
                };
                self.server.send(command);
            }
            Action::Seek(pos) => self.seek(pos),
            Action::TogglePlay => {
                let action = if self.playing() { "stop" } else { "play" };
                self.server.send(json!({ "type": "transport", "action": action }));
            }
            Action::Step(direction) => self.step_jump(direction),
            Action::Finish => self.server.send(json!({ "type": "finish" })),
            Action::Reset => self.server.send(json!({ "type": "reset" })),
            Action::Theory(file) => {
                let lesson = self
                    .lesson
                    .as_ref()
                    .map(|l| l.id.clone())
                    .or_else(|| self.session.as_ref().map(|s| s.lesson_id.clone()))
                    .unwrap_or_default();
                self.theory = Some(Theory {
                    file: file.clone(),
                    text: None,
                });
                self.server.request(Request::Theory { lesson, file });
            }
            Action::Open(path) => {
                let url = self.server.url(&path);
                (self.opener)(&url);
            }
            Action::Rf(call) => self.rf_call(call),
            Action::DismissError => self.error = None,
            Action::Theme(choice) => self.look.choose(&self.ctx, choice),
            Action::Knob(knob) => self.knob(knob),
            Action::Account(call) => {
                self.sign_in.busy = Some(call.clone());
                self.sign_in.error = None;
                self.sign_in.note = None;
                self.server.request(Request::Account(call));
            }
            Action::AskForget { user, name } => self.sign_in.forget = Some(Forget { user, name }),
            Action::CloseForget => self.sign_in.forget = None,
            Action::RefreshCourses => {
                self.courses.error = None;
                self.server.request(Request::RefreshCourses);
            }
            Action::PickLesson(id) => {
                let editor = self.lessons.all().iter().any(|l| l.id == id && l.for_editor());
                if editor {
                    self.form.editor_lesson = id;
                } else {
                    self.form.lesson = id;
                }
            }
            Action::Journal(call) => {
                self.journal_busy = true;
                self.journal_error = None;
                self.server.request(Request::Journal(call));
            }
            // адрес пришёл с сайта: в браузер уходят только страницы, ни файлы, ни программы
            Action::OpenSite(url) => {
                let lower = url.to_ascii_lowercase();
                if lower.starts_with("https://") || lower.starts_with("http://") {
                    (self.opener)(&url);
                }
            }
            Action::Call(call) => {
                match &call {
                    Call::InstallUpdate => self.update.error = None,
                    Call::CheckMedia | Call::DownloadMedia | Call::CancelMedia => self.media.error = None,
                    Call::HotspotStart
                    | Call::HotspotStop
                    | Call::HotspotRepair
                    | Call::HotspotPrepare { .. } => {
                        self.tablet.busy = true;
                        self.tablet.error = None;
                    }
                    Call::CheckUpdate | Call::SaveIssue(_) | Call::OpenPage => {}
                }
                self.server.request(Request::Call(call));
            }
            Action::UpdateDialog(open) => self.update.dialog = open,
            Action::DismissUpdateError => self.update.error = None,
            Action::MediaDialog(open) => self.media.dialog = open,
            Action::Tablet(dialog) => {
                self.tablet.dialog = dialog;
                self.tablet.error = None;
            }
            Action::DirectConnect => {
                self.tablet.dialog = Some(tablet::Dialog::Direct);
                self.tablet.error = None;
                // открыли кнопкой «Прямое подключение» — сразу включаем; уже включена или
                // включается — программа просто вернёт её данные
                let start = self
                    .status
                    .as_ref()
                    .and_then(|s| s.hotspot.as_ref())
                    .is_some_and(|h| h.supported && h.phase != "on" && h.phase != "starting" && !h.preparing);
                if start && !self.tablet.busy {
                    self.act(Action::Call(Call::HotspotStart));
                }
            }
            Action::OpenCheck => {
                self.check.open = true;
                if !self.check.running {
                    self.start_check();
                }
            }
            Action::RepeatCheck => {
                if !self.check.running {
                    self.start_check();
                }
            }
            Action::CloseCheck => self.check.open = false,
            Action::OpenIssue(selfcheck) => {
                let with_check = selfcheck.is_some();
                self.issue = Some(issue::Dialog::new(selfcheck));
                self.server.request(Request::IssueDraft {
                    selfcheck: with_check,
                });
            }
            Action::CloseIssue => self.issue = None,
            Action::SendIssue => {
                if let Some(dialog) = &mut self.issue {
                    dialog.busy = true;
                    dialog.error = None;
                    let issue = dialog.issue();
                    self.server.request(Request::SendIssue(issue));
                }
            }
            Action::SaveIssue => {
                if let Some(dialog) = &mut self.issue {
                    if let Some(id) = dialog.id.clone() {
                        dialog.busy = true;
                        dialog.error = None;
                        self.server.request(Request::Call(Call::SaveIssue(id)));
                    }
                }
            }
            Action::VideoShown(open) => self.video_open = Some(open),
            Action::FullMixer(open) => {
                // панель канала — тот же пульт, вместе им делать нечего
                self.close_panel();
                self.full.show(open);
            }
            Action::FullMixerMore(more) => self.full.more(more),
            Action::FullMixerRetry => self.full.retry(),
            Action::Calibrate(by) => {
                self.calib_ms = (self.calib_ms + by).clamp(-2000, 2000);
                if let Some(file) = &self.prefs_file {
                    let mut prefs = Prefs::load(file);
                    prefs.calib_ms = self.calib_ms;
                    // не запомнилось — до следующего запуска калибровка всё равно действует
                    let _ = prefs.save(file);
                }
            }
        }
    }

    /// PIN преподавателя для запроса: пустой — программа его не требует; `None` — его ещё не ввели.
    fn teacher_pin(&self) -> Option<String> {
        if !self.status.as_ref().is_some_and(|s| s.teacher_pin) {
            return Some(String::new());
        }
        self.editor.pin.clone()
    }

    /// Действие преподавателя: PIN уже есть (или не нужен) — сразу, иначе окно сначала спросит его.
    fn teacher(&mut self, what: Teacher) {
        let Some(pin) = self.teacher_pin() else {
            self.editor.asking = Some(what);
            self.editor.typed.clear();
            self.editor.pin_focus = true;
            return;
        };
        let pin = Some(pin);
        match what {
            Teacher::Panel => self.editor.teacher = true,
            Teacher::Reference(reference) => self.editor.confirm = Some(reference),
            Teacher::Skip => self.act(Action::Editor(EditorCall::Next { force: true, pin })),
            Teacher::SolutionNow => self.act(Action::Editor(EditorCall::Solution { force: true, pin })),
        }
    }

    /// Ручка пульта: фейдер в дБ (шкала фейдера пульта остаётся в программе), MUTE, гейн
    /// дорожки. Пока ручку тянут, значения уходят не чаще раза в 40 мс.
    fn knob(&mut self, knob: Knob) {
        let (key, command, last) = match knob {
            Knob::Open(target) => {
                let again = self.channel_panel.as_ref().is_some_and(|p| p.target == target);
                if again {
                    self.close_panel();
                } else {
                    let name = self.panel_name(target);
                    self.channel_panel = Some(channel::Panel::new(target, name));
                    // подписка одна на окно: новая панель заменяет прежнюю и у программы
                    self.server.send(target.request());
                }
                return;
            }
            Knob::Command(command) => {
                self.server.send(command);
                return;
            }
            Knob::Close => {
                self.close_panel();
                return;
            }
            Knob::Solo { key, on } => {
                let command = json!({ "type": "mixer-set", "key": key, "value": u8::from(on) });
                (key, command, true)
            }
            Knob::Set { key, value, last } => {
                let command = json!({ "type": "mixer-set", "key": key, "value": value });
                (key, command, last)
            }
            Knob::Fader { key, db, last } => {
                let command = json!({ "type": "mixer-set-db", "key": key, "db": db });
                (key, command, last)
            }
            Knob::Mute { key, on } => {
                let command = json!({ "type": "mixer-set", "key": key, "value": u8::from(on) });
                (key, command, true)
            }
            Knob::Gain { channel, db, last } => {
                let command = json!({ "type": "gain", "channel": channel, "db": db });
                (format!("gain.{channel}"), command, last)
            }
        };
        let recent = self
            .knob_sent
            .get(&key)
            .is_some_and(|at| at.elapsed() < KNOB_EVERY);
        if last || !recent {
            self.knob_waiting.remove(&key);
            self.knob_sent.insert(key, Instant::now());
            self.server.send(command);
        } else {
            self.knob_waiting.insert(key, command);
        }
    }

    /// Спросить у программы сводку урока, который только что закончился: у каждого отчёта своя.
    fn want_summary(&mut self, session: &Session) {
        let Some(file) = &session.report_file else {
            return;
        };
        if self.report.as_ref().is_some_and(|r| &r.file == file) {
            return;
        }
        self.report = Some(Report {
            file: file.clone(),
            summary: None,
        });
        self.server.request(Request::Summary);
    }

    /// Имя панели, пока программа её не прислала: с полосы пульта.
    fn panel_name(&self, target: channel::Target) -> String {
        let mirror = self.mirror.as_ref();
        match target {
            channel::Target::Channel(n) => mirror
                .and_then(|m| m.channels.iter().find(|c| c.index == n))
                .map(|c| c.label())
                .unwrap_or_else(|| format!("CH {n}")),
            channel::Target::Fx(k) => mirror
                .and_then(|m| m.fx.iter().find(|f| f.index == k))
                .filter(|f| !f.preset.is_empty())
                .map(|f| format!("FX{k} · {}", f.preset))
                .unwrap_or_else(|| format!("FX{k}")),
            channel::Target::Master => "Мастер".into(),
        }
    }

    /// Закрыть панель канала и сказать программе, что она больше не нужна.
    fn close_panel(&mut self) {
        if self.channel_panel.take().is_some() {
            self.server
                .send(json!({ "type": "mixer-detail", "channel": Value::Null }));
        }
    }

    /// Отправить ручки, чья очередь подошла.
    fn send_waiting_knobs(&mut self, ctx: &egui::Context) {
        let due: Vec<String> = self
            .knob_waiting
            .keys()
            .filter(|key| {
                self.knob_sent
                    .get(*key)
                    .is_none_or(|at| at.elapsed() >= KNOB_EVERY)
            })
            .cloned()
            .collect();
        for key in due {
            if let Some(command) = self.knob_waiting.remove(&key) {
                self.knob_sent.insert(key, Instant::now());
                self.server.send(command);
            }
        }
        if !self.knob_waiting.is_empty() {
            ctx.request_repaint_after(KNOB_EVERY);
        }
    }

    /// Как показывать пульт урока: дома это сам пульт (можно ли тянуть фейдеры, говорит
    /// программа), а на стенде он только показывает Ui24R, кроме гейна дорожки записи.
    pub(crate) fn mixer_setup(&self) -> mirror::Setup {
        let control = self.home();
        mirror::Setup {
            control,
            faders: control && self.status.as_ref().is_some_and(|s| s.mixer_set_db),
            gain_offset: if control { 24.0 } else { 0.0 },
            panel: control && self.status.as_ref().is_some_and(|s| s.mixer_detail),
            deesser: control && self.status.as_ref().is_some_and(|s| s.mixer_deesser),
            fx_panel: control && self.status.as_ref().is_some_and(|s| s.mixer_fx),
            master_panel: control && self.status.as_ref().is_some_and(|s| s.mixer_master),
            open: self.channel_panel.as_ref().map(|p| p.target),
        }
    }

    /// Кто садится за урок: вошедший через MChat ученик, а без входа (пробный режим без адреса
    /// MChat, программа старше 0.9.0) — имя с экрана.
    pub(crate) fn student_name(&self) -> String {
        match self.status.as_ref().and_then(Status::sign_in) {
            Some(account) => account
                .active
                .as_ref()
                .map(|who| who.display_name.clone())
                .unwrap_or_default(),
            None => self.form.student.trim().to_string(),
        }
    }

    fn start(&mut self) {
        let student = self.student_name();
        let typed = self.status.as_ref().and_then(Status::sign_in).is_none();
        let editor = self.status.as_ref().is_some_and(|s| s.editor);
        if let Some(file) = &self.prefs_file {
            // имя с экрана запоминается, имя из MChat — нет: оно приходит со входом
            let remembered = if typed {
                student.clone()
            } else {
                Prefs::load(file).student
            };
            let prefs = Prefs {
                student: remembered,
                start_state: self.form.start_state,
                calib_ms: self.calib_ms,
                regime: self.form.regime,
                last_mode: self.last_mode.clone().unwrap_or_default(),
            };
            // не запомнилось — не беда: в следующий раз имя наберут ещё раз
            let _ = prefs.save(file);
        }
        self.busy = true;
        if editor {
            // MixPilot Studio откроет новое окно урока: по нему видно, что урок открылся
            self.editor.seen_run = self
                .status
                .as_ref()
                .and_then(|s| s.editor_run.as_ref())
                .map(|r| r.started_at);
            self.editor.error = None;
            self.server.send(json!({
                "type": "start",
                "lessonId": self.form.editor_lesson,
                "student": student,
                "regime": self.form.regime.word(),
            }));
            return;
        }
        self.server.send(json!({
            "type": "start",
            "lessonId": self.form.lesson,
            "student": student,
            "startState": self.form.start_state.word(),
        }));
    }

    fn seek(&mut self, pos: f64) {
        self.server
            .send(json!({ "type": "transport", "action": "seek", "pos": pos.max(0.0) }));
    }

    /// К началу соседнего шага: −1 — к началу шага, который идёт (если он играет дольше 3 с), а
    /// иначе к предыдущему; +1 — к следующему.
    fn step_jump(&mut self, direction: i32) {
        let Some(session) = &self.session else {
            return;
        };
        let pos = self.clock.now();
        let target = if direction < 0 {
            let current = session.steps.iter().find(|s| pos >= s.from && pos < s.to);
            match current {
                Some(step) if pos - step.from > 3.0 => Some(step.from),
                _ => Some(
                    session
                        .steps
                        .iter()
                        .rev()
                        .find(|s| s.from < pos - 3.0)
                        .map_or(0.0, |s| s.from),
                ),
            }
        } else {
            session.steps.iter().find(|s| s.from > pos + 0.5).map(|s| s.from)
        };
        if let Some(target) = target {
            self.seek(target);
        }
    }

    /// Открыто окно поверх экрана (теория, вопрос): клавиши урока молчат.
    pub(crate) fn dialog_open(&self) -> bool {
        self.theory.is_some()
            || self.editor.asking.is_some()
            || self.editor.confirm.is_some()
            || self.sign_in.forget.is_some()
            || self.update.dialog
            || self.media.dialog
            || self.tablet.dialog.is_some()
            || self.issue.is_some()
            || self.desk.confirm_next
            || self.pictures.zoomed.is_some()
    }

    /// Клавиши урока: пробел — старт и стоп, стрелки — на 5 секунд (с Shift на 30), PageUp и
    /// PageDown — к соседнему шагу.
    fn keys(&mut self, ctx: &egui::Context) -> Vec<Action> {
        let mut actions = Vec::new();
        if !self.running() || !self.leads() || self.dialog_open() || ctx.egui_wants_keyboard_input() {
            return actions;
        }
        let pos = self.clock.now();
        ctx.input_mut(|i| {
            if i.consume_key(Modifiers::NONE, Key::Space) {
                actions.push(Action::TogglePlay);
            }
            // сначала с Shift: без него клавиша подошла бы и к нажатию с Shift
            for (modifiers, key, by) in [
                (Modifiers::SHIFT, Key::ArrowLeft, -30.0),
                (Modifiers::SHIFT, Key::ArrowRight, 30.0),
                (Modifiers::NONE, Key::ArrowLeft, -5.0),
                (Modifiers::NONE, Key::ArrowRight, 5.0),
            ] {
                if i.consume_key(modifiers, key) {
                    actions.push(Action::Seek(pos + by));
                }
            }
            if i.consume_key(Modifiers::NONE, Key::PageUp) {
                actions.push(Action::Step(-1));
            }
            if i.consume_key(Modifiers::NONE, Key::PageDown) {
                actions.push(Action::Step(1));
            }
            // [ и ] — калибровка видео, как на странице; в русской раскладке это «х» и «ъ», поэтому
            // смотрим и на саму клавишу
            let mut nudge = 0;
            i.events.retain(|event| match event {
                egui::Event::Key {
                    key,
                    physical_key,
                    pressed: true,
                    modifiers,
                    ..
                } if modifiers.is_none() => {
                    let is = |wanted: Key| *key == wanted || *physical_key == Some(wanted);
                    if is(Key::OpenBracket) {
                        nudge -= 10;
                        false
                    } else if is(Key::CloseBracket) {
                        nudge += 10;
                        false
                    } else {
                        true
                    }
                }
                _ => true,
            });
            if nudge != 0 {
                actions.push(Action::Calibrate(nudge));
            }
        });
        actions
    }

    /// Нарисовать окно и выполнить то, что сделал человек. Вызывается на каждый кадр.
    pub fn show(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        // просьба показать окно пришла в прошлом кадре: оно уже развернулось
        if std::mem::take(&mut self.focus_again) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        self.look.follow(&ctx);
        self.take_events();
        self.start_program_if_alone(&ctx);
        self.send_waiting_knobs(&ctx);
        let mut actions = self.keys(&ctx);
        self.hear_the_full_mixer(&mut actions);
        self.full.begin();

        // строка состояния — стеклянная полоса над экраном, как шапка сайта Malitta. Полному пульту
        // нужна вся высота окна, и строки над ним нет, пока есть связь с программой
        if !(self.full_mixer_on() && self.connected) {
            egui::Panel::top("status")
                .show_separator_line(false)
                .frame(
                    theme::glass_frame()
                        .inner_margin(egui::Margin::symmetric(12, 6))
                        .outer_margin(egui::Margin {
                            left: 10,
                            right: 10,
                            top: 8,
                            bottom: 2,
                        }),
                )
                .show(ui, |ui| bar::show(self, ui, &mut actions));
        }
        // ошибка от программы — полосой под верхней строкой, пока её не закроют
        if let Some(error) = self.error.clone() {
            egui::Panel::top("error")
                .show_separator_line(false)
                .frame(egui::Frame::NONE.outer_margin(egui::Margin {
                    left: 10,
                    right: 10,
                    top: 4,
                    bottom: 0,
                }))
                .show(ui, |ui| bar::error_strip(ui, &error, &mut actions));
        }
        // стенд: Ui24R перестал получать звук с компьютера по USB
        let alarm = self
            .status
            .as_ref()
            .and_then(|s| s.usb_silent.map(|silent| (silent, s.own_player())));
        if let Some((silent, own_player)) = alarm {
            egui::Panel::top("usb-alarm")
                .show_separator_line(false)
                .frame(stand::alarm_frame())
                .show(ui, |ui| stand::usb_alarm(ui, &silent, own_player));
        }
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(theme::window())
                    .inner_margin(egui::Margin::same(0)),
            )
            .show(ui, |ui| {
                self.video_shown = false;
                self.screen(ui, &mut actions);
                // урока на экране нет: видео больше не нужно, поток видео закрывается
                if !self.video_shown {
                    self.video = None;
                }
            });
        self.theory_window(&ctx, &mut actions);
        account::forget_dialog(self, &ctx, &mut actions);
        update::dialog(self, &ctx, &mut actions);
        media::dialog(self, &ctx, &mut actions);
        tablet::dialog(self, &ctx, &mut actions);
        issue::dialog(self, &ctx, &mut actions);
        editor::dialogs(self, &ctx, &mut actions);
        editor_lesson::dialogs(self, &ctx, &mut actions);

        for action in actions {
            self.act(action);
        }
        for path in std::mem::take(&mut self.pictures.wanted) {
            self.server.request(Request::Image(path));
        }
        if !self.running() || !self.leads() {
            self.full.close();
        }
        // страница пульта лежит поверх окна: пока открыто окно или список, она спрятана
        let covered = self.dialog_open() || egui::Popup::is_any_open(&ctx);
        self.full.settle(&ctx, covered);
        self.listen.tick();
        if self.listen.playing() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if self.clock.playing() {
            ctx.request_repaint_after(PLAYING_FRAME);
        }
        if self.quit {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// Планшетов с открытым пультом. Страницу пульта в этом окне программа считает вместе с ними.
    pub fn tablets(&self) -> u32 {
        let clients = self
            .status
            .as_ref()
            .and_then(|s| s.ui24.filter(|ui24| ui24.ready))
            .map_or(0, |ui24| ui24.clients);
        clients.saturating_sub(u32::from(self.home() && self.full.connected()))
    }

    /// Полный пульт вместо экрана урока.
    fn full_mixer_on(&self) -> bool {
        self.full.open && self.running() && self.leads()
    }

    /// Клавиши урока, нажатые на странице пульта, и ссылки с неё.
    fn hear_the_full_mixer(&mut self, actions: &mut Vec<Action>) {
        for heard in self.full.hear() {
            let ours = self.full_mixer_on() && !self.dialog_open();
            match heard {
                full_mixer::Heard::Play if ours => actions.push(Action::TogglePlay),
                full_mixer::Heard::Step(by) if ours => actions.push(Action::Step(by)),
                full_mixer::Heard::Play | full_mixer::Heard::Step(_) => {}
                full_mixer::Heard::Link(url) => (self.opener)(&url),
            }
        }
    }

    /// Тренажёр «Радиосистемы»: открыть (площадки спрашиваются у программы), закрыть, начать
    /// заново, звук.
    fn rf_call(&mut self, call: rf::Call) {
        match call {
            rf::Call::Open => {
                if self.rf.is_none() {
                    let file = self
                        .prefs_file
                        .as_deref()
                        .and_then(|f| f.parent())
                        .map(|dir| dir.join(rf::FILE));
                    self.rf = Some(rf::Trainer::open(file));
                }
                if let Some(trainer) = &mut self.rf {
                    if !matches!(trainer.pack, rf::PackState::Ready(_)) {
                        trainer.pack = rf::PackState::Waiting;
                    }
                }
                self.server.request(Request::RfPack);
            }
            rf::Call::Close => self.rf = None,
            rf::Call::Restart(start, venue) => {
                if let Some(trainer) = &mut self.rf {
                    trainer.restart(start, &venue, &mut *self.server);
                }
            }
            rf::Call::Sound(on) => {
                if let Some(trainer) = &mut self.rf {
                    if on {
                        trainer.sound_on(&mut *self.server);
                    } else {
                        trainer.sound_off();
                    }
                }
            }
        }
    }

    /// Какой экран сейчас: связи нет, режим не выбран, не тот режим, старт, урок, конец урока.
    fn screen(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let Some(status) = self.status.clone() else {
            screens::connecting(ui, self.connected, self.starting);
            return;
        };
        let session = self.session.clone();
        // панель канала — только поверх идущего урока дома, который ведёт это окно
        let panel_fits = self.home()
            && self.leads()
            && !status.editor
            && session.as_ref().is_some_and(|s| s.running() && !s.for_editor());
        if !panel_fits {
            self.close_panel();
        }
        let lesson_on = session.as_ref().is_some_and(|s| s.running() || s.finished());
        // тренажёр — только вошедшему ученику и не поверх урока: иначе он закрывается, а его звук
        // не играет дальше без кнопок
        if self.rf.is_some() && (lesson_on || status.needs_sign_in()) {
            self.rf = None;
        }
        if self.rf.is_some() {
            rf::screen(self, ui, actions);
            return;
        }
        // MixPilot начинается со входа через MChat: пока никто не вошёл, дальше этого экрана не
        // пускаем. Идущий и законченный урок экран входа не прячет — их ученик записан при старте
        if status.needs_sign_in() && !lesson_on {
            if let Some(account) = status.account.clone() {
                account::screen(self, ui, &account, actions);
                return;
            }
        }
        if status.mode.is_none() {
            // названия уроков нужны заданиям из курсов
            if status.signed_in().is_some() {
                self.want_lessons();
            }
            // режим выбирают заново: стенд и курс «Звукоредактор» снова в окне
            self.handoff = Handoff::default();
            self.stand = stand::Board::default();
            self.editor.to_browser = false;
            screens::mode_picker(self, ui, &status, actions);
            return;
        }
        let editor = status.editor || session.as_ref().is_some_and(Session::for_editor);
        if editor {
            self.editor_screen(ui, &status, session.as_ref(), actions);
            return;
        }
        if !self.leads() {
            self.hand_off(&status);
            screens::elsewhere(self, ui, &status, actions);
            return;
        }
        self.handoff = Handoff::default();
        match session {
            Some(session) if session.finished() => {
                self.want_summary(&session);
                report::screen(self, ui, &session, actions);
            }
            Some(session) if session.running() => self.lesson_screen(ui, &session, actions),
            _ if self.check.open => selfcheck::screen(self, ui, actions),
            _ => {
                self.want_lessons();
                screens::start(self, ui, &status, actions);
            }
        }
    }

    /// Курс «Звукоредактор»: стартовый экран курса, проверка стенда, урок в REAPER и его конец. Урок
    /// в MixPilot Studio идёт в окне MixPilot Studio; весь курс ведёт страница ученика в браузере,
    /// если ученик попросил.
    fn editor_screen(
        &mut self,
        ui: &mut Ui,
        status: &Status,
        session: Option<&Session>,
        actions: &mut Vec<Action>,
    ) {
        if self.editor.to_browser {
            self.hand_off(status);
            screens::elsewhere(self, ui, status, actions);
            return;
        }
        self.handoff = Handoff::default();
        if let Some(lesson) = session.and_then(|s| s.editor.as_deref()) {
            match lesson.status.as_str() {
                "running" => return editor_lesson::screen(self, ui, status, lesson, actions),
                "finished" => return editor_lesson::finished(self, ui, status, lesson, actions),
                _ => {}
            }
        }
        if self.listen.active() {
            self.listen.reset();
        }
        if self.check.open {
            selfcheck::screen(self, ui, actions);
            return;
        }
        self.want_lessons();
        editor::start(self, ui, status, actions);
    }

    /// Экран урока ([`lesson`]): видео и шаг сверху, транспорт с полосой урока одной строкой, пульт
    /// урока во всю ширину внизу. По кнопке в углу пульта вместо всего этого — полный пульт
    /// ([`full_mixer`]).
    fn lesson_screen(&mut self, ui: &mut Ui, session: &Session, actions: &mut Vec<Action>) {
        self.open_video(ui.ctx());
        let door = self.status.as_ref().and_then(full_mixer::Target::of);
        if self.full.open && door.is_some() {
            // видео остаётся открытым: назад оно придёт сразу
            self.video_shown = true;
            full_mixer::screen(self, ui, session, actions);
            return;
        }
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(theme::window())
                    .inner_margin(egui::Margin::symmetric(16, 12)),
            )
            .show(ui, |ui| {
                let width = ui.available_width();
                // под рядом видео и шага: транспорт, плашка, пульт и строка под ним
                let below = lesson::TRANSPORT_ROW + 2.0 * lesson::GAP + self.lesson_below;
                let frame = self.mirror.as_ref().map(|_| mirror::frame_height());
                let (row, bars) = lesson::split(ui.available_height() - below, frame);
                self.lesson_row(ui, session, width, row, actions);
                ui.add_space(lesson::GAP);
                lesson::transport(self, ui, session, actions);
                ui.add_space(lesson::GAP);
                let top = ui.cursor().top();
                lesson::notice(self, ui, session);
                let mut mixer = 0.0;
                if let Some(mirror) = &self.mirror {
                    let above = ui.cursor().top();
                    let door = door.as_ref().map(full_mixer::Target::name);
                    let (knobs, open) = mirror::show(ui, mirror, self.mixer_setup(), bars, door);
                    actions.extend(knobs.into_iter().map(Action::Knob));
                    if open {
                        actions.push(Action::FullMixer(true));
                    }
                    mixer = ui.cursor().top() - above;
                } else {
                    lesson::no_mixer(self, ui, actions);
                }
                lesson::foot(self, ui, actions);
                self.lesson_below = (ui.cursor().top() - top - mixer).max(0.0);
            });
    }

    /// Ряд видео и шага высотой `row`: видео слева (или полоска «Видео», если оно свёрнуто), шаг
    /// урока справа — или панель канала на его месте.
    fn lesson_row(
        &mut self,
        ui: &mut Ui,
        session: &Session,
        width: f32,
        row: f32,
        actions: &mut Vec<Action>,
    ) {
        let fits = lesson::video_size(width, row, self.video_aspect());
        let video = match (&self.video, self.video_open) {
            (None, _) => None,
            (Some(_), Some(false)) => Some(None),
            (Some(_), Some(true)) => Some(Some(fits.unwrap_or_else(|| {
                // развернули сами в низком окне: видео рядом с шагом, сколько поместится
                let w = (row * self.video_aspect()).min(width * 0.5);
                egui::vec2(w, row)
            }))),
            (Some(_), None) => Some(fits),
        };
        let spacing = ui.spacing().item_spacing.x;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = lesson::GAP;
            match video {
                Some(Some(size)) => self.draw_video(ui, size, actions),
                Some(None) => {
                    // свёрнутое видео остаётся открытым: развернётся сразу, с тем же кадром
                    self.video_shown = true;
                    if lesson::video_tab(ui, row) {
                        actions.push(Action::VideoShown(true));
                    }
                }
                None => {}
            }
            let size = egui::vec2(ui.available_width(), row);
            ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::Min), |ui| {
                // внутри плитки промежутки обычные, не как между видео и шагом
                ui.spacing_mut().item_spacing.x = spacing;
                theme::tile_frame()
                    .inner_margin(egui::Margin::symmetric(20, 14))
                    .show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        egui::ScrollArea::vertical()
                            .id_salt("lesson-step")
                            .auto_shrink([false, false])
                            .show(ui, |ui| self.step_or_panel(ui, session, actions));
                    });
            });
        });
    }

    /// Шаг урока, а пока открыта панель канала — она на его месте (шаг остаётся строкой).
    fn step_or_panel(&self, ui: &mut Ui, session: &Session, actions: &mut Vec<Action>) {
        if let Some(panel) = &self.channel_panel {
            let mirror = self.mirror.as_ref();
            let strip = |n| mirror.and_then(|m| m.channels.iter().find(|c| c.index == n));
            let (gr, pre) = match panel.target {
                channel::Target::Channel(n) => (strip(n).map_or(0.0, |c| c.gr), strip(n).map(|c| c.pre)),
                channel::Target::Master => {
                    (mirror.map_or(0.0, |m| m.master.gr), mirror.map(|m| m.master.pre))
                }
                channel::Target::Fx(_) => (0.0, None),
            };
            let live = channel::Live {
                gr,
                pre: pre.filter(|pre| *pre > -150.0),
                deesser: panel.channel().and_then(strip).map_or(0.0, |c| c.deesser_gr),
                fx: mirror.map_or(&[], |m| m.fx.as_slice()),
            };
            let step = steps::brief(session);
            let knobs = channel::show(ui, panel, &live, step.as_ref());
            actions.extend(knobs.into_iter().map(Action::Knob));
        } else if let Some(file) = steps::show(ui, session) {
            actions.push(Action::Theory(file));
        }
    }

    /// Видео урока, если оно у урока есть.
    fn video_spec(&self) -> Option<Video> {
        self.lesson
            .as_ref()
            .and_then(|lesson| lesson.video.clone())
            .filter(|video| !video.url.is_empty())
    }

    /// У урока есть видео.
    pub(crate) fn has_video(&self) -> bool {
        self.video_spec().is_some()
    }

    /// Открыть видео урока, если оно ещё не открыто; у урока другое видео — другой плеер.
    fn open_video(&mut self, ctx: &egui::Context) {
        let Some(spec) = self.video_spec() else {
            self.video = None;
            return;
        };
        if self.video.as_ref().is_none_or(|video| video.path != spec.url) {
            self.video = Some(LessonVideo::open(&spec.url, self.server.video(), ctx));
        }
    }

    fn video_aspect(&self) -> f32 {
        self.video.as_ref().map_or(16.0 / 9.0, LessonVideo::aspect)
    }

    /// Нарисовать видео урока размером `size`: кадр по часам плеера.
    fn draw_video(&mut self, ui: &mut Ui, size: egui::Vec2, actions: &mut Vec<Action>) {
        let Some(spec) = self.video_spec() else {
            return;
        };
        let (pos, playing, calib_ms) = (self.clock.now(), self.clock.playing(), self.calib_ms);
        let Some(lesson_video) = self.video.as_mut() else {
            return;
        };
        let t = video::video_time(&spec, pos, calib_ms);
        video::show(ui, lesson_video, t, playing, size, calib_ms, actions);
        self.video_shown = true;
    }

    /// Окно с теорией поверх урока.
    fn theory_window(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let Some(theory) = &self.theory else {
            return;
        };
        let mut close = false;
        let modal = screens::dialog(ctx, "theory", 640.0, "Теория", "", |ui, part| match part {
            screens::Part::Body => match &theory.text {
                None => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Загружаю…");
                    });
                }
                Some(text) => markdown::show(ui, text),
            },
            screens::Part::Foot => {
                if ui.add(screens::primary("Закрыть")).clicked() {
                    close = true;
                }
            }
        });
        if close || modal.should_close() {
            self.theory = None;
        }
        let _ = actions;
    }
}

impl eframe::App for StudentApp {
    /// Окно свёрнуто: eframe его не рисует, а страница пульта рисовала бы дальше.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if ctx.input(|i| i.viewport().minimized == Some(true)) {
            self.full.hide();
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }

    fn on_exit(&mut self) {
        self.closing();
    }
}
