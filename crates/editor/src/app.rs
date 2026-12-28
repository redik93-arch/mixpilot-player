//! Окно редактора: меню, панель команд, лента, строка транспорта, панель урока.

use crate::anchor;
use crate::autosave::Leftover;
use crate::chat::pane::{self as chat_pane, ChatPane, Pressed};
use crate::chat::{Act, Chat};
use crate::commands::Command;
use crate::delay::DelayWindow;
use crate::dialogs::{Dialogs, Folders, Waited, PROJECT_EXTENSION};
use crate::editor::{
    db_text, rate_text, Editor, ExportStage, Exported, NoticeKind, Saved, CROSSFADE_MS, TRACK_HEIGHT,
};
use crate::effects::EffectsWindow;
use crate::icons::{self, Icon};
use crate::lesson::{LessonRun, Stage, REFERENCE_BUSY};
use crate::mixer::{Mixer, MIXER_HEIGHT};
use crate::outer::{Leave, Outer, Wish};
use crate::pane::{Pane, PaneAction};
use crate::prefs::{self, InputPrefs, Prefs};
use crate::theme;
use crate::timeline::{self, Timeline};
use egui::{
    pos2, vec2, Align, Align2, Button, Color32, FontId, Key, Layout, Rect, Response, RichText, Role, Sense,
    Stroke, StrokeKind, Ui, UiBuilder, ViewportCommand, WidgetInfo,
};
use mixpilot_editor_audio::Player;
use mixpilot_editor_core::{format_clock, ChainOf, ItemId, MarkerId, Time, TrackId};
use mixpilot_editor_lesson::ghost::Ghost;
use mixpilot_editor_lesson::session::Hint;
use mixpilot_editor_lesson::{Anchor, View};
use mixpilot_ui::{mac, os};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Что собирались сделать, когда выяснилось, что в проекте есть несохранённые правки.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Pending {
    New,
    /// Открыть проект: названный или тот, что выберут в окне.
    Open(Option<PathBuf>),
    Close,
    /// Начать урок: он соберёт и откроет проект ученика.
    Lesson,
    /// Уйти из редактора: проект закроется.
    Leave(Leave),
}

/// Действие преподавателя в уроке. Если в настройках задан PIN, сначала спрашивается он.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Teacher {
    /// Записать открытый проект как решение урока.
    SaveReference,
    /// Пустить ученика на следующий шаг без проверок.
    Skip,
    /// Показать решение на ленте, не дожидаясь неудачных проверок.
    Solution,
}

/// Вопрос урока, который ждёт ответа.
#[derive(Debug, Clone, PartialEq, Eq)]
enum LessonAsk {
    /// PIN преподавателя: что набрано, подошёл ли он в прошлый раз, и что сделать, когда подойдёт.
    Pin {
        text: String,
        wrong: bool,
        fresh: bool,
        then: Teacher,
    },
    /// В папке урока уже есть решение: заменить его?
    Replace,
    /// Закончить урок раньше последнего шага? `then` — что сделать после этого: закрыть окно или
    /// уйти из редактора.
    Finish { then: Option<Pending> },
}

/// Пункт меню и домик в его строке: уйти из редактора.
const HOME: &str = "На начальный экран";

/// Открыть файл или папку тем, чем их открывает система: отчёт — в браузере, папку — в проводнике.
pub fn open_in_system(path: &Path) {
    let program = if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    // чем кончилось, не важно: проводник Windows отвечает кодом 1 и при удаче
    let _ = std::process::Command::new(program).arg(path).spawn();
}

/// Одна картинка, которую бросили в окно: обложка для готовых mp3.
fn cover_in(dropped: &[PathBuf]) -> Option<PathBuf> {
    let [file] = dropped else {
        return None;
    };
    let kind = file.extension()?.to_string_lossy().to_lowercase();
    matches!(kind.as_str(), "png" | "jpg" | "jpeg").then(|| file.clone())
}

enum Answer {
    Save,
    Discard,
    Cancel,
}

/// Автосохранение, о котором спрашивают, вернуть ли его.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Recovery {
    /// Открывают проект, а рядом с ним копия новее его файла.
    Project(Leftover),
    /// Осталась копия проекта, у которого так и не было файла.
    Unsaved(Leftover),
}

/// Что выбрали в вопросе об автосохранении.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Choice {
    /// Открыть проект из копии.
    Copy,
    /// Открыть файл проекта, копию не трогать.
    File,
    /// Удалить копию.
    Forget,
    /// Ничего не делать.
    Cancel,
}

pub struct EditorApp {
    pub editor: Editor,
    timeline: Timeline,
    dialogs: Waited,
    /// В каких папках сейчас открываются окна выбора файла.
    dialog_folders: Folders,
    question: Option<Pending>,
    /// Вопрос, вернуть ли автосохранение.
    recovery: Option<Recovery>,
    /// На вопрос о несохранённом уже ответили: окно можно закрывать.
    closing: bool,
    /// Заголовок, который сейчас стоит у окна.
    title: String,
    /// Открыто ли окно с измерениями готового файла.
    results_open: bool,
    /// Который по счёту готовый файл в нём уже показан: новый открывает окно сам.
    results_seen: u64,
    /// Урок, если редактор запущен с уроком, и его панель.
    lesson: Option<LessonRun>,
    pane: Pane,
    lesson_ask: Option<LessonAsk>,
    /// Чем открывается отчёт и папка ученика. Тесты ставят своё, чтобы не запускать браузер.
    opener: Box<dyn FnMut(&Path)>,
    /// Поле в часах транспорта, пока в нём набирают время курсора.
    clock: Option<ClockEdit>,
    /// Сообщение редактора и когда оно появилось (время egui, с): в узкой строке транспорта
    /// простое сообщение видно несколько секунд, предупреждение — пока его не сменит другое.
    notice_since: Option<(String, f64)>,
    /// Окно эффектов дорожки.
    effects: EffectsWindow,
    /// Микшер: полоса внизу окна с фейдерами и индикаторами (Ctrl+M).
    mixer: Mixer,
    /// Окно «Параметры проекта», пока оно открыто.
    settings: Option<ProjectSettings>,
    /// Где звук встал по кнопке «Пауза». Пока курсор там, кнопка горит, и второе нажатие
    /// продолжает с этого места.
    paused_at: Option<Time>,
    /// Вид окна, который запомнен: масштаб окна, размер текста урока и высота дорожек.
    prefs: Prefs,
    /// Куда он записывается. `None` — никуда: так в тестах.
    prefs_file: Option<PathBuf>,
    /// Высота дорожек, какой она была в последнем кадре, и с какого времени она такая (egui, с).
    height_since: (f32, f64),
    /// Высота дорожек, которую человек выбрал до урока. Урок идёт на обычной: в нём показывают на
    /// кнопки, которых на низкой дорожке нет.
    height_before_lesson: Option<f32>,
    /// Окно «Задержка записи».
    delay: DelayWindow,
    /// Вход для записи и её задержки, которые запомнены, и куда они записываются.
    input: InputPrefs,
    input_file: Option<PathBuf>,
    /// Тема окна: светлая, тёмная или как в системе — одна на все окна MixPilot.
    look: theme::Look,
    /// Программа вокруг окна: начальный экран, вход, обновление. `None` — редактор сам по себе.
    outer: Option<Outer>,
    /// Чего захотел человек от программы вокруг. Она забирает это после каждого кадра.
    wishes: Vec<Wish>,
    /// Чат с ИИ справа от ленты. `None` — его здесь нет: редактор сам по себе или чат человеку не
    /// открыт.
    chat: Option<Chat>,
    chat_pane: ChatPane,
    chat_open: bool,
}

/// Окно «Параметры проекта» (Alt+Enter).
struct ProjectSettings {
    /// Частота, которую в нём выбрали. В проект она пишется по «ОК».
    rate: u32,
}

/// Частоты, которые предлагает окно «Параметры проекта», и для чего каждая.
const RATES: [(u32, &str); 4] = [
    (44_100, "как на компакт-диске и у музыки в интернете"),
    (
        48_000,
        "как в видео и на радио; на ней работают многие звуковые карты и пульты",
    ),
    (88_200, "вдвое выше 44,1 кГц: для записи с запасом"),
    (96_000, "вдвое выше 48 кГц: для записи с запасом"),
];

/// Время курсора, которое набирают в часах транспорта.
struct ClockEdit {
    text: String,
    /// Поле только что открылось: ему отдаются клавиши, прежнее время выделено целиком.
    fresh: bool,
    /// Что показывали часы, когда поле открылось.
    was: String,
}

impl EditorApp {
    /// Окно с пустым проектом. `player` — открытый выход на звуковую карту, `dialogs` — окна
    /// выбора файла.
    pub fn new(ctx: &egui::Context, player: Player, dialogs: Box<dyn Dialogs>) -> EditorApp {
        theme::apply(ctx);
        let look = theme::Look::new(ctx, None);
        let mut editor = Editor::new(player);
        let wake = ctx.clone();
        editor.set_wake(Arc::new(move || wake.request_repaint()));
        EditorApp {
            editor,
            timeline: Timeline::default(),
            dialogs: Waited::new(dialogs),
            dialog_folders: Folders::default(),
            question: None,
            recovery: None,
            closing: false,
            title: String::new(),
            results_open: false,
            results_seen: 0,
            lesson: None,
            pane: Pane::default(),
            lesson_ask: None,
            clock: None,
            notice_since: None,
            effects: EffectsWindow::default(),
            mixer: Mixer::default(),
            settings: None,
            paused_at: None,
            opener: Box::new(open_in_system),
            prefs: Prefs::default(),
            prefs_file: None,
            height_since: (TRACK_HEIGHT, 0.0),
            height_before_lesson: None,
            delay: DelayWindow::default(),
            input: InputPrefs::default(),
            input_file: None,
            look,
            outer: None,
            wishes: Vec::new(),
            chat: None,
            chat_pane: ChatPane::default(),
            chat_open: Prefs::default().chat,
        }
    }

    /// Дать окну чат с ИИ или убрать его.
    pub fn set_chat(&mut self, chat: Option<Chat>) {
        self.chat = chat;
    }

    pub fn chat(&self) -> Option<&Chat> {
        self.chat.as_ref()
    }

    /// Виден ли чат. Во время урока на его месте панель урока.
    pub fn chat_shown(&self) -> bool {
        self.chat.is_some() && self.chat_open && self.lesson.is_none()
    }

    /// Что показать о программе вокруг окна. Она зовёт это перед каждым кадром; без вызова редактор
    /// работает сам по себе.
    pub fn set_outer(&mut self, outer: Outer) {
        self.pane.set_outer(outer.delivery.clone());
        self.outer = Some(outer);
    }

    /// Забрать то, чего захотел человек.
    pub fn take_wishes(&mut self) -> Vec<Wish> {
        std::mem::take(&mut self.wishes)
    }

    /// Уйти из редактора: на начальный экран или ради обновления. Идёт урок или есть
    /// несохранённое — сначала вопрос. Когда уйти можно, программа узнаёт об этом из
    /// [`EditorApp::take_wishes`].
    pub fn leave(&mut self, to: Leave, ctx: &egui::Context) {
        self.part(Pending::Leave(to), ctx);
    }

    /// Закрыть проект и урок: в окне снова пустой проект. О несохранённом к этому времени спросили.
    pub fn clear(&mut self) {
        self.drop_lesson();
        self.settings = None;
        self.clock = None;
        self.results_open = false;
        self.editor.new_project();
        self.editor.set_mixer_open(false);
    }

    /// Поставить заголовок окна заново: пока был виден другой экран, его сменили.
    pub fn retitle(&mut self) {
        self.title.clear();
    }

    /// Кадр, на котором редактора не видно: тема и масштаб окна всё равно его дело.
    pub fn idle(&mut self, ctx: &egui::Context) {
        self.look.follow(ctx);
        self.keep_view(ctx);
    }

    /// Спросить окном выбора файла, какой проект открыть. Ошибка — таких окон на этой системе нет.
    pub fn pick_project(&mut self) -> Result<Option<PathBuf>, String> {
        if !self.dialogs.available() {
            return Err(
                "На этой системе нет окна выбора файла. Перетащите файл проекта в окно Studio.".into(),
            );
        }
        Ok(self.dialogs.open_project())
    }

    /// Сколько человека ждали в окнах выбора файла за всё время.
    pub fn waited(&self) -> Duration {
        self.dialogs.time()
    }

    /// Закрыть окно без вопросов: их уже задали.
    pub fn close_now(&mut self, ctx: &egui::Context) {
        self.closing = true;
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    /// Поверх редактора открыто окно программы вокруг него.
    fn covered(&self) -> bool {
        self.outer.as_ref().is_some_and(|outer| outer.covered)
    }

    /// Брать тему из файла `file`, общего с окном MixPilot, и записывать туда выбор из меню
    /// «Вид → Тема». `None` — никуда: так в тестах.
    pub fn use_theme_file(&mut self, file: Option<PathBuf>, ctx: &egui::Context) {
        self.look = theme::Look::new(ctx, file);
    }

    /// Поставить тему, как если бы её выбрали в меню. Тесты снимают так окно в светлой теме.
    pub fn set_theme(&mut self, choice: theme::Choice, ctx: &egui::Context) {
        self.look.choose(ctx, choice);
    }

    /// Какая тема выбрана.
    pub fn theme_choice(&self) -> theme::Choice {
        self.look.choice()
    }

    /// Помнить вид окна в файле `file`: прочитать его оттуда сейчас и записывать туда, когда
    /// масштаб окна, размер текста урока или высоту дорожек поменяют.
    pub fn remember_view(&mut self, file: Option<PathBuf>, ctx: &egui::Context) {
        if let Some(file) = &file {
            self.prefs = Prefs::load(file);
        }
        self.prefs_file = file;
        ctx.set_zoom_factor(self.prefs.zoom);
        self.pane.set_text_scale(self.prefs.lesson_text);
        self.chat_open = self.prefs.chat;
        match &mut self.height_before_lesson {
            Some(height) => *height = self.prefs.track_height,
            None => self.editor.heights.set_all(self.prefs.track_height),
        }
    }

    /// Вид окна сейчас: масштаб, размер текста урока и высота дорожек.
    pub fn view_prefs(&self, ctx: &egui::Context) -> Prefs {
        Prefs {
            zoom: ctx.zoom_factor(),
            lesson_text: self.pane.text_scale(),
            chat: self.chat_open,
            track_height: self.common_height(),
        }
    }

    /// Высота дорожек, которую выбрал человек. Во время урока это та, что была до него.
    fn common_height(&self) -> f32 {
        self.height_before_lesson
            .unwrap_or_else(|| self.editor.heights().all())
    }

    /// Масштаб окна, размер текста урока или высоту дорожек поменяли: запомнить. Файл пишется
    /// только при перемене. Высоту меняют плавно, колесом или ползунком, и она записывается, когда
    /// постояла.
    fn keep_view(&mut self, ctx: &egui::Context) {
        let mut now = self.view_prefs(ctx);
        let time = ctx.input(|i| i.time);
        if now.track_height != self.height_since.0 {
            self.height_since = (now.track_height, time);
        }
        let left = HEIGHT_REST - (time - self.height_since.1);
        if now.track_height != self.prefs.track_height && left > 0.0 {
            now.track_height = self.prefs.track_height;
            ctx.request_repaint_after(Duration::from_secs_f64(left));
        }
        if now == self.prefs {
            return;
        }
        self.prefs = now;
        if let Some(file) = &self.prefs_file {
            if let Err(why) = now.save(file) {
                self.editor
                    .notify(NoticeKind::Warning, format!("Вид окна не запомнился: {why}"));
            }
        }
    }

    /// Помнить вход для записи, её задержки и то, напоминать ли о них, в файле `file`: взять
    /// их оттуда сейчас и записывать туда, когда они переменятся.
    pub fn remember_input(&mut self, file: Option<PathBuf>) {
        self.input = file.as_deref().map(prefs::load_input).unwrap_or_default();
        self.input_file = file;
        self.editor.choose_input(self.input.choice.clone());
        self.editor.set_delay_corrections(self.input.delays.clone());
        self.editor.remind_of_delay(self.input.remind);
    }

    fn keep_input(&mut self) {
        let known = &self.input;
        if self.editor.input_choice() == known.choice.as_ref()
            && self.editor.delay_corrections() == known.delays
            && self.editor.reminds_of_delay() == known.remind
        {
            return;
        }
        self.input = InputPrefs {
            choice: self.editor.input_choice().cloned(),
            delays: self.editor.delay_corrections().to_vec(),
            remind: self.editor.reminds_of_delay(),
        };
        if let Some(file) = &self.input_file {
            if let Err(why) = prefs::save_input(file, &self.input) {
                self.editor.notify(
                    NoticeKind::Warning,
                    format!("Вход для записи не запомнился: {why}"),
                );
            }
        }
    }

    /// Провести в этом окне урок: справа появляется его панель, а дорожки становятся обычной высоты.
    pub fn set_lesson(&mut self, run: LessonRun) {
        self.lesson = Some(run);
        self.pane.reset();
        if self.height_before_lesson.is_none() {
            self.height_before_lesson = Some(self.editor.heights().all());
        }
        self.editor.heights.set_all(TRACK_HEIGHT);
    }

    /// Урока в окне больше нет, и дорожки снова такой высоты, какая была до него.
    fn drop_lesson(&mut self) {
        self.lesson = None;
        self.pane.reset();
        if let Some(height) = self.height_before_lesson.take() {
            self.editor.heights.set_all(height);
        }
    }

    pub fn lesson(&self) -> Option<&LessonRun> {
        self.lesson.as_ref()
    }

    /// Кому слать вопросы ИИ из подсказок урока («Задать вопрос ИИ»). Без него окошка нет.
    pub fn set_ask(&mut self, transport: Option<crate::ask::Transport>) {
        self.pane.set_ask(transport);
    }

    pub fn lesson_mut(&mut self) -> Option<&mut LessonRun> {
        self.lesson.as_mut()
    }

    pub fn pane(&self) -> &Pane {
        &self.pane
    }

    /// Чем открывать отчёт и папку ученика.
    pub fn set_opener(&mut self, opener: Box<dyn FnMut(&Path)>) {
        self.opener = opener;
    }

    fn lesson_running(&self) -> bool {
        self.lesson
            .as_ref()
            .is_some_and(|lesson| lesson.stage() == Stage::Running)
    }

    fn recording_reference(&self) -> bool {
        self.lesson.as_ref().is_some_and(LessonRun::recording_reference)
    }

    /// Закрыть окно молча нельзя: идёт урок или запись, или есть несохранённые правки.
    fn asks_before_closing(&self) -> bool {
        self.recording_reference()
            || self.lesson_running()
            || self.editor.recording()
            || self.editor.session().is_dirty()
    }

    /// Предложить вернуть проект без файла, если его копия осталась после сбоя. Так окно делает
    /// при запуске без проекта и без урока.
    pub fn offer_leftovers(&mut self) {
        if let Some(newest) = self.editor.leftovers().into_iter().next() {
            self.recovery = Some(Recovery::Unsaved(newest));
        }
    }

    /// Автосохранение, о котором сейчас спрашивают.
    pub fn recovery(&self) -> Option<&Leftover> {
        match &self.recovery {
            Some(Recovery::Project(copy) | Recovery::Unsaved(copy)) => Some(copy),
            None => None,
        }
    }

    /// Открыть то, что назвали при запуске или бросили в окно: проект или записи.
    pub fn open_paths(&mut self, paths: &[PathBuf], ctx: &egui::Context) {
        if paths.is_empty() {
            return;
        }
        let is_project = |path: &PathBuf| {
            path.extension()
                .is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case(PROJECT_EXTENSION))
        };
        match paths.iter().find(|p| is_project(p)) {
            Some(project) => self.guard(Pending::Open(Some(project.clone())), ctx),
            None => {
                self.editor.import_files(paths);
            }
        }
    }

    /// Работа, которой не нужен экран: забрать готовые волны, заметить конец проекта и конец
    /// экспорта. Вызывается перед каждым кадром, а пока окно свёрнуто — вместо него.
    pub fn background(&mut self, ctx: &egui::Context) {
        self.editor.tick();
        if let Some(chat) = &mut self.chat {
            chat.tick(&mut self.editor);
        }
        mac::has_a_question(self.asks_before_closing());
        // правки ждут автосохранения: окно проснётся к сроку, даже если его никто не трогает
        if let Some(due) = self.editor.autosave().due() {
            ctx.request_repaint_after(due.saturating_duration_since(Instant::now()));
        }
        let mut measuring = false;
        if let Some(lesson) = &mut self.lesson {
            let waited = lesson.awaiting().is_some();
            lesson.tick(&mut self.editor);
            if waited && lesson.awaiting().is_none() {
                // этот готовый файл собирал урок: его числа показывает панель урока, и окно
                // измерений само не открывается
                self.results_seen = self.editor.export_count();
            }
            measuring = lesson.busy();
        }
        if !self.editor.busy() && !measuring {
            if self.editor.meters().moving() {
                // звук кончился, а столбики индикаторов ещё опускаются
                ctx.request_repaint_after(Duration::from_millis(16));
            }
            return;
        }
        // пока идёт звук или фоновая работа, окно перерисовывается само, без движения мыши
        let hidden = ctx.input(|i| i.viewport().visible()) == Some(false);
        if self.editor.playing() && !hidden {
            ctx.request_repaint();
        } else {
            // полоска уровня входа движется плавно
            let pause = if self.editor.input_open() && !hidden {
                33
            } else {
                60
            };
            ctx.request_repaint_after(Duration::from_millis(pause));
        }
    }

    /// Нарисовать окно и обработать то, что сделал человек. Вызывается на каждый кадр.
    pub fn show(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.look.follow(&ctx);
        self.keep_dialog_folders();

        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        match cover_in(&dropped).filter(|_| self.chat_shown()) {
            Some(cover) => self.chat_act(Act::Cover(Some(cover))),
            None => self.open_paths(&dropped, &ctx),
        }

        let closing = ctx.input(|i| i.viewport().close_requested()) && !self.closing;
        if closing && self.asks_before_closing() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.part(Pending::Close, &ctx);
        }
        if self.question.is_none()
            && self.recovery.is_none()
            && self.lesson_ask.is_none()
            && self.settings.is_none()
            && !self.editor.delay_open()
            && self.editor.delay_reminder().is_none()
            && !self.covered()
        {
            self.shortcuts(&ctx);
        }

        let menu = egui::Panel::top("menu").show(ui, |ui| self.menu(ui));
        anchor::mark(&ctx, Anchor::Menu, menu.response.rect);
        if self.lesson_view() == Some(View::Pane) {
            // урок читают, а не пробегают глазами: панель занимает больше трети окна, и её край
            // можно двигать
            let width = ctx.content_rect().width();
            egui::Panel::right("lesson")
                .resizable(true)
                .default_size((width * LESSON_SHARE).clamp(LESSON_MIN_WIDTH, LESSON_MAX_WIDTH))
                .size_range(LESSON_MIN_WIDTH.min(width * 0.5)..=(width * 0.7).max(LESSON_MIN_WIDTH))
                .show(ui, |ui| self.lesson_pane(ui));
        }
        if self.chat_shown() {
            let width = ctx.content_rect().width();
            egui::Panel::right("chat")
                .resizable(true)
                .default_size(chat_pane::WIDTH.min(width * 0.5))
                .size_range(
                    chat_pane::WIDTH_LEAST.min(width * 0.5)..=(width * 0.6).max(chat_pane::WIDTH_LEAST),
                )
                .show(ui, |ui| self.chat_panel(ui));
        }
        // микшер у нижнего края окна, транспорт над ним, сразу под дорожками: так они стоят и в
        // привычных звуковых редакторах
        if self.editor.mixer_open() {
            // в низком окне микшер открывается ниже: дорожки над ним должны остаться видны
            let height = MIXER_HEIGHT.min(ui.available_height() * 0.55);
            let mixer = egui::Panel::bottom("mixer")
                .resizable(true)
                .default_size(height)
                .size_range(240.0..=640.0)
                .frame(egui::Frame::NONE)
                .show(ui, |ui| self.mixer.show(ui, &mut self.editor));
            anchor::mark(&ctx, Anchor::Mixer, mixer.response.rect);
        } else {
            self.mixer.close(&mut self.editor);
        }
        egui::Panel::bottom("transport")
            .frame(
                egui::Frame::NONE
                    .fill(theme::bar())
                    .inner_margin(egui::Margin::symmetric(8, 6)),
            )
            .show(ui, |ui| self.transport(ui));
        let solution = self
            .lesson
            .as_ref()
            .and_then(|lesson| lesson.solution(&self.editor));
        let mut places = None;
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                places = Some(timeline::places(ui.available_rect_before_wrap()));
                self.timeline
                    .listen_to(self.chat.as_ref().and_then(Chat::listened));
                self.timeline.show(ui, &mut self.editor, solution);
            });
        if let Some(places) = places {
            // панель инструментов — в углу над панелями дорожек, высота дорожек — под ними, масштаб
            // — у полосы прокрутки
            let mut corner = ui.new_child(
                UiBuilder::new()
                    .id_salt("toolbar")
                    .max_rect(places.corner)
                    .layout(Layout::left_to_right(Align::Min)),
            );
            self.toolbar(&mut corner);
            let mut heights = ui.new_child(
                UiBuilder::new()
                    .id_salt("heights")
                    .max_rect(places.bar_corner)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            self.height_tools(&mut heights);
            let mut zoom = ui.new_child(
                UiBuilder::new()
                    .id_salt("zoom")
                    .max_rect(places.zoom)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            self.zoom_buttons(&mut zoom);
            if let Some(empty) = self.timeline.empty_place() {
                self.empty_project(ui, empty.intersect(places.body));
            }
        }
        // урок-знакомство с окном: подсказки у мест окна, после того как все они нарисованы
        if self.lesson_view() == Some(View::Tour) {
            self.lesson_tour(&ctx);
        }
        self.results(&ctx);
        self.effects.show(&ctx, &mut self.editor);
        self.pane.windows(&ctx);
        self.ask(&ctx);
        self.ask_recovery(&ctx);
        self.ask_lesson(&ctx);
        self.project_settings(&ctx);
        self.delay.show(&ctx, &mut self.editor);
        self.keep_view(&ctx);
        self.keep_input();

        let title = self.editor.title();
        if title != self.title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    // ---- команды ----

    /// Можно ли сейчас выполнить команду: неактивные пункты меню серые.
    pub fn enabled(&self, command: Command) -> bool {
        let editor = &self.editor;
        match command {
            Command::Save => {
                editor.session().is_dirty() || editor.session().file().is_none() || editor.look_unsaved()
            }
            Command::Export => !editor.project().end().is_zero() && editor.export_progress().is_none(),
            Command::CollectMedia => {
                !editor.project().sources.is_empty() && editor.collect_progress().is_none()
            }
            Command::Results => editor.last_export().is_some(),
            Command::Undo => editor.session().can_undo(),
            Command::Redo => editor.session().can_redo(),
            Command::Delete => !editor.selection().is_empty() || editor.any_ticked(),
            Command::RippleDelete | Command::MoveToCursor => !editor.selection().is_empty(),
            Command::DeleteTimeSelection | Command::Region | Command::SplitAtSelection => {
                editor.time_selection().is_some()
            }
            Command::RenameItem => editor.selection().len() == 1,
            Command::Normalize => !editor.selection().is_empty(),
            Command::RenameTrack | Command::TrackDelay => editor.selected_track().is_some(),
            Command::RemoveTrack => editor.selected_track().is_some() || editor.any_ticked(),
            Command::VolumeEnvelope | Command::Effects => editor.envelope_target().is_some(),
            Command::SelectAll => !editor.project().tracks.is_empty(),
            Command::Split | Command::ZoomFit => editor.project().item_count() > 0,
            Command::TracksTaller | Command::TracksLower | Command::TracksFit | Command::TracksNormal => {
                !editor.project().tracks.is_empty()
            }
            Command::StopReturn => editor.playing(),
            Command::Chat => self.chat.is_some() && self.lesson.is_none(),
            _ => true,
        }
    }

    /// Название пункта меню. У отмены в нём видно, что именно отменится, а у удаления — сколько
    /// дорожек оно удалит.
    fn label(&self, command: Command) -> String {
        match command {
            Command::Undo => match self.editor.session().undo_label() {
                Some(what) => format!("Отменить: {what}"),
                None => "Отменить".into(),
            },
            Command::Redo => match self.editor.session().redo_label() {
                Some(what) => format!("Вернуть: {what}"),
                None => "Вернуть".into(),
            },
            Command::Delete | Command::RemoveTrack if self.editor.any_ticked() => self.editor.removal_label(),
            Command::Record if self.editor.recording() => "Закончить запись".into(),
            Command::VolumeEnvelope => match self.editor.envelope_target() {
                Some(track) if self.editor.envelope_shown(track) => "Скрыть огибающую громкости".into(),
                _ => "Показать огибающую громкости".into(),
            },
            Command::Effects => match self.editor.envelope_target() {
                Some(track) if self.editor.effects_of() == Some(track.into()) => {
                    "Закрыть эффекты дорожки".into()
                }
                _ => command.label().into(),
            },
            Command::MasterEffects if self.editor.effects_of() == Some(ChainOf::Master) => {
                "Закрыть эффекты мастера".into()
            }
            other => other.label().into(),
        }
    }

    pub fn run(&mut self, command: Command, ctx: &egui::Context) {
        match command {
            Command::New => self.guard(Pending::New, ctx),
            Command::Open => self.guard(Pending::Open(None), ctx),
            Command::Save => {
                self.save();
            }
            Command::SaveAs => {
                self.save_as();
            }
            Command::ProjectSettings => self.open_project_settings(),
            Command::CollectMedia => {
                // записи собираются в папку проекта: проект без файла сначала сохраняют
                if self.editor.session().file().is_some() || self.save_as() {
                    self.editor.collect_media();
                }
            }
            Command::Import => {
                let paths = self.dialogs.import_audio();
                if !paths.is_empty() {
                    self.editor.import_files(&paths);
                } else {
                    self.no_dialogs("Перетащите запись в окно Studio.");
                }
            }
            Command::Export => {
                let name = format!("{}.wav", self.editor.project_name());
                match self.dialogs.export_audio(&name) {
                    Some(path) => {
                        self.editor.export_wav(&path);
                    }
                    None => {
                        self.no_dialogs(
                            "Готовый файл в этой сборке можно записать только в Windows и macOS.",
                        );
                    }
                }
            }
            Command::Quit => ctx.send_viewport_cmd(ViewportCommand::Close),
            Command::Undo => self.editor.undo(),
            Command::Redo => self.editor.redo(),
            Command::Split => self.editor.split(),
            Command::SplitAtSelection => self.editor.split_at_time_selection(),
            Command::MoveToCursor => self.editor.move_to_cursor(),
            Command::Delete => self.editor.delete(false),
            Command::RippleDelete => self.editor.delete(true),
            Command::DeleteTimeSelection => self.editor.delete_time_selection(),
            Command::SelectAll => self.editor.select_all(),
            Command::Marker => {
                self.editor.add_marker();
            }
            Command::NamedMarker => {
                if let Some(marker) = self.editor.add_marker() {
                    self.timeline.name_marker(&mut self.editor, marker);
                }
            }
            Command::Region => {
                self.editor.add_region();
            }
            Command::RenameItem => match self.editor.selection().iter().copied().collect::<Vec<_>>()[..] {
                [item] => self.timeline.name_item(&mut self.editor, item),
                _ => self.editor.notify(
                    NoticeKind::Info,
                    "Имя даётся одному элементу: щёлкните по нему, потом F2",
                ),
            },
            Command::Normalize => self.editor.normalize_selected(),
            Command::NewTrack => {
                self.editor.add_track(false);
            }
            Command::RenameTrack => match self.editor.selected_track() {
                Some(track) => self.timeline.name_track(&mut self.editor, track),
                None => self.editor.notify(
                    NoticeKind::Info,
                    "Сначала выберите дорожку: щёлкните по её панели слева",
                ),
            },
            Command::RemoveTrack => {
                if self.editor.any_ticked() {
                    self.editor.remove_ticked_tracks();
                } else if let Some(track) = self.editor.selected_track() {
                    self.editor.remove_track(track);
                }
            }
            Command::VolumeEnvelope => self.editor.toggle_chosen_envelope(),
            Command::Effects => self.editor.toggle_chosen_effects(),
            Command::MasterEffects => self.editor.toggle_effects(ChainOf::Master),
            Command::TrackDelay => {
                if let Some(track) = self.editor.selected_track() {
                    self.timeline.open_track_delay(&mut self.editor, track);
                }
            }
            Command::PlayStop => self.editor.toggle_play(),
            Command::StopReturn => self.editor.stop_and_return(),
            Command::Record => self.editor.toggle_record(),
            Command::Repeat => self.editor.set_repeat(!self.editor.repeat()),
            Command::GoStart => self.editor.go_start(),
            Command::GoEnd => self.editor.go_end(),
            Command::GoToTime => self.open_clock(),
            Command::ZoomIn => self.editor.zoom(1.5),
            Command::ZoomOut => self.editor.zoom(1.0 / 1.5),
            Command::ZoomFit => self.editor.zoom_fit(),
            Command::TracksTaller => self.timeline.scale_tracks(&mut self.editor, HEIGHT_STEP),
            Command::TracksLower => self.timeline.scale_tracks(&mut self.editor, 1.0 / HEIGHT_STEP),
            Command::TracksFit => self.timeline.fit_tracks(&mut self.editor),
            Command::TracksNormal => self.timeline.normal_tracks(&mut self.editor),
            Command::Mixer => self.editor.set_mixer_open(!self.editor.mixer_open()),
            Command::Chat => {
                self.chat_open = !self.chat_open;
                if self.chat_open {
                    self.chat_pane.opened();
                }
            }
            Command::Results => self.results_open = !self.results_open,
        }
    }

    /// В окне выбора ничего не выбрали. Если окон на этой системе нет вовсе, подсказать, как быть.
    fn no_dialogs(&mut self, advice: &str) {
        if !self.dialogs.available() {
            self.editor.notify(
                NoticeKind::Warning,
                format!("На этой системе нет окна выбора файла. {advice}"),
            );
        }
    }

    fn save(&mut self) -> bool {
        match self.editor.save() {
            Saved::Done => self.saved(true),
            Saved::Failed => false,
            Saved::NeedsPath => self.save_as(),
        }
    }

    fn save_as(&mut self) -> bool {
        let name = format!("{}.{PROJECT_EXTENSION}", self.editor.project_name());
        match self.dialogs.save_project(&name) {
            Some(path) => {
                let done = self.editor.save_as(&path);
                self.saved(done)
            }
            None => {
                self.no_dialogs("Запустите Studio с именем файла проекта, чтобы сохранять в него.");
                false
            }
        }
    }

    /// Проект записан: разговор с ИИ ложится рядом с ним сразу же. Следующего кадра у этого проекта
    /// может и не быть: его сохраняют, и когда закрывают.
    fn saved(&mut self, done: bool) -> bool {
        if let Some(chat) = self.chat.as_mut().filter(|_| done) {
            chat.saved(&self.editor);
        }
        done
    }

    /// Расстаться с открытым проектом и уроком: закрыть окно или уйти на начальный экран. Идущий
    /// урок сначала заканчивают, а запись решения преподавателя — дожидаются.
    fn part(&mut self, pending: Pending, ctx: &egui::Context) {
        // запись со входа кончается и ложится на дорожку, пока человек отвечает на вопросы
        self.editor.stop_recording(false);
        if self.recording_reference() {
            // прервать запись решения нельзя: в папке урока остались бы готовый файл от нового
            // решения и проект от старого
            self.editor.notify(NoticeKind::Warning, REFERENCE_BUSY);
        } else if self.lesson_running() {
            self.lesson_ask = Some(LessonAsk::Finish { then: Some(pending) });
        } else {
            self.guard(pending, ctx);
        }
    }

    /// Сделать то, что заменит открытый проект, но сначала спросить о несохранённых правках.
    fn guard(&mut self, pending: Pending, ctx: &egui::Context) {
        self.editor.stop_recording(false);
        if self.editor.session().is_dirty() {
            self.question = Some(pending);
        } else {
            self.proceed(pending, ctx);
        }
    }

    fn proceed(&mut self, pending: Pending, ctx: &egui::Context) {
        match pending {
            Pending::New => self.editor.new_project(),
            Pending::Open(path) => match path.or_else(|| self.dialogs.open_project()) {
                // в прошлый раз редактор закрылся, не сохранив правки: спросить, что открыть
                Some(path) => match self.editor.newer_copy(&path) {
                    Some(copy) => self.recovery = Some(Recovery::Project(copy)),
                    None => {
                        self.editor.open_project(&path);
                    }
                },
                None => self.no_dialogs("Перетащите файл проекта в окно Studio."),
            },
            Pending::Close => self.close_now(ctx),
            Pending::Leave(to) => {
                self.wishes.push(Wish::Leave(to));
                // уходят на следующем кадре: этот уже нарисован
                ctx.request_repaint();
            }
            Pending::Lesson => {
                if let Some(lesson) = &mut self.lesson {
                    if let Err(why) = lesson.start(&mut self.editor) {
                        self.editor
                            .notify(NoticeKind::Error, format!("Урок не начался. {why}"));
                    }
                    self.pane.reset();
                }
            }
        }
    }

    // ---- урок ----

    /// Пока идёт урок, окна выбора файла открываются в его папках: проект сохраняют в папку
    /// ученика для этого урока, а записи берут там, где лежит запись урока. Без урока окна
    /// открываются там, где решит система.
    fn keep_dialog_folders(&mut self) {
        let folders = match &self.lesson {
            Some(lesson) => Folders {
                project: lesson.places().map(|places| places.work_dir.clone()),
                audio: lesson
                    .lesson()
                    .material
                    .as_deref()
                    .and_then(Path::parent)
                    .map(Path::to_path_buf),
            },
            None => Folders::default(),
        };
        if folders != self.dialog_folders {
            self.dialogs.set_folders(folders.clone());
            self.dialog_folders = folders;
        }
    }

    /// Как идёт урок: панелью справа или подсказками у мест окна. `None` — урока нет.
    fn lesson_view(&self) -> Option<View> {
        self.lesson.as_ref().map(|lesson| lesson.lesson().view)
    }

    /// Урок-знакомство с окном: вместо панели справа подсказки у тех мест окна, о которых идёт
    /// речь. Рисуется после всех частей окна: тогда их места на этом кадре уже известны.
    fn lesson_tour(&mut self, ctx: &egui::Context) {
        // пока окно спрашивает (сохранить ли, закончить ли урок), подсказка вопросу не мешает
        let asks = self.question.is_some() || self.recovery.is_some() || self.lesson_ask.is_some();
        if asks || self.covered() {
            self.pane.tour_skipped();
            return;
        }
        let Some(lesson) = &self.lesson else {
            return;
        };
        let actions = self.pane.tour(ctx, lesson, &self.editor);
        for action in actions {
            self.act(action, ctx);
        }
    }

    fn chat_panel(&mut self, ui: &mut Ui) {
        let Some(chat) = &self.chat else {
            return;
        };
        for pressed in self.chat_pane.show(ui, chat, &self.editor) {
            match pressed {
                Pressed::Act(act) => self.chat_act(act),
                Pressed::Folder(folder) => (self.opener)(&folder),
                Pressed::Close => self.chat_open = false,
            }
        }
    }

    /// Выполнить то, что сделал человек в чате.
    pub fn chat_act(&mut self, act: Act) {
        if let Some(chat) = &mut self.chat {
            chat.act(&mut self.editor, act);
        }
    }

    fn lesson_pane(&mut self, ui: &mut Ui) {
        let Some(lesson) = &self.lesson else {
            return;
        };
        let actions = self.pane.show(ui, lesson, &self.editor);
        let ctx = ui.ctx().clone();
        for action in actions {
            self.act(action, &ctx);
        }
    }

    /// Выполнить то, что нажали на панели урока.
    pub fn act(&mut self, action: PaneAction, ctx: &egui::Context) {
        let Some(lesson) = &mut self.lesson else {
            return;
        };
        match action {
            PaneAction::Regime(regime) => lesson.set_regime(regime),
            PaneAction::Start => self.guard(Pending::Lesson, ctx),
            PaneAction::OpenTask => lesson.open_task(&self.editor),
            PaneAction::Check => lesson.check(&mut self.editor),
            PaneAction::Hint => {
                if let Some(Hint::Theory(file)) = lesson.hint(&self.editor) {
                    self.pane.open_theory(lesson, &file);
                }
            }
            PaneAction::Solution(true) => {
                lesson.show_solution(&self.editor, false);
            }
            PaneAction::Solution(false) => lesson.hide_solution(),
            PaneAction::Next => {
                lesson.next(&mut self.editor, false);
            }
            PaneAction::AnswerStepQuiz(answers) => {
                lesson.answer_step_quiz(&self.editor, &answers);
            }
            PaneAction::AnswerQuiz(answers) => {
                lesson.answer_quiz(&self.editor, &answers);
            }
            PaneAction::Finish => self.lesson_ask = Some(LessonAsk::Finish { then: None }),
            PaneAction::OpenProject => {
                let file = lesson
                    .session()
                    .and_then(|session| session.project_file())
                    .map(Path::to_path_buf);
                if let Some(file) = file {
                    self.guard(Pending::Open(Some(file)), ctx);
                }
            }
            PaneAction::OpenReport => {
                if let Some(report) = lesson.report() {
                    (self.opener)(report);
                }
            }
            PaneAction::OpenFolder => {
                if let Some(places) = lesson.places() {
                    (self.opener)(&places.student_dir);
                }
            }
            PaneAction::Again | PaneAction::Close if lesson.recording_reference() => {
                self.editor.notify(NoticeKind::Warning, REFERENCE_BUSY);
            }
            PaneAction::Again => {
                lesson.again();
                self.pane.reset();
            }
            // вокруг редактора есть начальный экран: урок закрывают вместе с его проектом
            PaneAction::Close if self.outer.is_some() => self.leave(Leave::Home, ctx),
            PaneAction::Close => self.drop_lesson(),
        }
    }

    /// Действие преподавателя. С PIN-ом в настройках сначала спрашивается он.
    fn teacher(&mut self, action: Teacher) {
        let Some(lesson) = &mut self.lesson else {
            return;
        };
        if !lesson.teacher_allowed() {
            self.lesson_ask = Some(LessonAsk::Pin {
                text: String::new(),
                wrong: false,
                fresh: true,
                then: action,
            });
            return;
        }
        match action {
            Teacher::SaveReference if lesson.has_reference() => self.lesson_ask = Some(LessonAsk::Replace),
            Teacher::SaveReference => self.save_reference(),
            Teacher::Skip => {
                lesson.next(&mut self.editor, true);
            }
            Teacher::Solution => {
                if lesson.show_solution(&self.editor, true) {
                    self.editor
                        .notify(NoticeKind::Info, "Решение преподавателя показано на ленте");
                }
            }
        }
    }

    fn save_reference(&mut self) {
        let Some(lesson) = &mut self.lesson else {
            return;
        };
        match lesson.save_reference(&mut self.editor) {
            Ok(()) => self.editor.notify(
                NoticeKind::Info,
                "Записываю решение преподавателя: собираю его готовый файл",
            ),
            Err(why) => self.editor.notify(NoticeKind::Warning, why),
        }
    }

    /// Ждёт ли окно ответа на вопрос урока.
    pub fn lesson_asking(&self) -> bool {
        self.lesson_ask.is_some()
    }

    /// Окно решило закрыться: вопросов больше нет, система его убирает.
    pub fn closing(&self) -> bool {
        self.closing
    }

    fn ask_lesson(&mut self, ctx: &egui::Context) {
        let Some(ask) = &mut self.lesson_ask else {
            return;
        };
        // что ответили: `Some(true)` — согласие, `Some(false)` — отказ
        let mut answer = None;
        let modal = egui::Modal::new(egui::Id::unique("lesson-ask")).show(ctx, |ui| {
            ui.set_width(400.0);
            match ask {
                LessonAsk::Pin {
                    text, wrong, fresh, ..
                } => {
                    ui.heading("PIN преподавателя");
                    ui.add_space(4.0);
                    ui.label("Это действие преподавателя. Наберите PIN, который он задал в настройках.");
                    ui.add_space(6.0);
                    let field = ui.add(
                        egui::TextEdit::singleline(text)
                            .password(true)
                            .hint_text("PIN")
                            .desired_width(160.0),
                    );
                    if *fresh {
                        *fresh = false;
                        field.request_focus();
                    }
                    if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        answer = Some(true);
                    }
                    if *wrong {
                        ui.label(RichText::new("PIN не подошёл.").color(theme::error()));
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button("Готово").clicked() {
                            answer = Some(true);
                        }
                        if ui.button("Отмена").clicked() {
                            answer = Some(false);
                        }
                    });
                }
                LessonAsk::Replace => {
                    ui.heading("Заменить решение?");
                    ui.add_space(4.0);
                    ui.label(
                        "В папке урока уже есть решение преподавателя. Открытый проект и его готовый файл \
                         встанут на его место.",
                    );
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.button("Заменить").clicked() {
                            answer = Some(true);
                        }
                        if ui.button("Отмена").clicked() {
                            answer = Some(false);
                        }
                    });
                }
                LessonAsk::Finish { .. } => {
                    ui.heading("Закончить урок?");
                    ui.add_space(4.0);
                    ui.label(
                        "Урок пройден не до конца. Шаги, до которых дело не дошло, попадут в отчёт как \
                         пропущенные.",
                    );
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.button("Закончить урок").clicked() {
                            answer = Some(true);
                        }
                        if ui.button("Продолжить урок").clicked() {
                            answer = Some(false);
                        }
                    });
                }
            }
        });
        if modal.should_close() && answer.is_none() {
            answer = Some(false);
        }
        let Some(agreed) = answer else {
            return;
        };
        let Some(ask) = self.lesson_ask.take() else {
            return;
        };
        if !agreed {
            return;
        }
        match ask {
            LessonAsk::Pin { text, then, .. } => {
                if self.lesson.as_mut().is_some_and(|lesson| lesson.unlock(&text)) {
                    self.teacher(then);
                } else {
                    self.lesson_ask = Some(LessonAsk::Pin {
                        text: String::new(),
                        wrong: true,
                        fresh: true,
                        then,
                    });
                }
            }
            LessonAsk::Replace => self.save_reference(),
            LessonAsk::Finish { then } => {
                if let Some(lesson) = &mut self.lesson {
                    lesson.finish(&mut self.editor, "урок закрыт");
                }
                if let Some(then) = then {
                    self.guard(then, ctx);
                }
            }
        }
    }

    fn lesson_menu(&mut self, ui: &mut Ui) {
        let Some(lesson) = &self.lesson else {
            return;
        };
        let running = lesson.stage() == Stage::Running;
        let exporting = lesson.awaiting().is_some() || self.editor.export_progress().is_some();
        let in_project = lesson.in_project(&self.editor);
        let (has_report, started) = (lesson.report().is_some(), lesson.places().is_some());
        // решение показывают поверх проекта урока, и второй раз показывать показанное незачем
        let can_show =
            running && in_project && lesson.has_reference() && lesson.solution(&self.editor).is_none();
        let ctx = ui.ctx().clone();
        if ui.add_enabled(has_report, Button::new("Открыть отчёт")).clicked() {
            ui.close();
            self.act(PaneAction::OpenReport, &ctx);
        }
        if ui
            .add_enabled(started, Button::new("Открыть папку ученика"))
            .clicked()
        {
            ui.close();
            self.act(PaneAction::OpenFolder, &ctx);
        }
        ui.separator();
        if ui
            .add_enabled(
                in_project && !exporting,
                Button::new("Преподавателю: записать решение…"),
            )
            .on_hover_text(
                "Открытый проект и его готовый файл станут решением урока: с ним сравниваются работы учеников.",
            )
            .clicked()
        {
            ui.close();
            self.teacher(Teacher::SaveReference);
        }
        if ui
            .add_enabled(running, Button::new("Преподавателю: пропустить шаг"))
            .clicked()
        {
            ui.close();
            self.teacher(Teacher::Skip);
        }
        if ui
            .add_enabled(can_show, Button::new("Преподавателю: показать решение"))
            .on_hover_text("Решение появится на ленте ученика сразу, сколько бы проверок он ни сделал.")
            .clicked()
        {
            ui.close();
            self.teacher(Teacher::Solution);
        }
        ui.separator();
        if ui.add_enabled(running, Button::new("Закончить урок…")).clicked() {
            ui.close();
            self.act(PaneAction::Finish, &ctx);
        }
    }

    /// Ждёт ли окно ответа на вопрос о несохранённых правках.
    pub fn asking(&self) -> bool {
        self.question.is_some()
    }

    /// Имя какого маркера сейчас набирают на линейке.
    pub fn naming_marker(&self) -> Option<MarkerId> {
        self.timeline.naming()
    }

    /// Имя какого элемента сейчас набирают на ленте.
    pub fn naming_item(&self) -> Option<ItemId> {
        self.timeline.naming_item()
    }

    /// Имя какой дорожки сейчас набирают в её панели.
    pub fn naming_track(&self) -> Option<TrackId> {
        self.timeline.naming_track()
    }

    /// Решение преподавателя, как оно сейчас нарисовано на ленте.
    pub fn solution_on_tape(&self) -> Option<&Ghost> {
        self.timeline.ghost()
    }

    /// Подпись возле указателя, пока на ленте что-то тянут.
    pub fn readout(&self) -> Option<String> {
        self.timeline.readout_text(&self.editor)
    }

    fn ask(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.question.clone() else {
            return;
        };
        let name = self.editor.project_name();
        let mut answer = None;
        let modal = egui::Modal::new(egui::Id::unique("unsaved")).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.heading("Сохранить изменения?");
            ui.add_space(4.0);
            ui.label(format!("В проекте «{name}» есть несохранённые правки."));
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.button("Сохранить").clicked() {
                    answer = Some(Answer::Save);
                }
                if ui.button("Не сохранять").clicked() {
                    answer = Some(Answer::Discard);
                }
                if ui.button("Отмена").clicked() {
                    answer = Some(Answer::Cancel);
                }
            });
        });
        if modal.should_close() && answer.is_none() {
            answer = Some(Answer::Cancel);
        }
        match answer {
            Some(Answer::Save) => {
                self.question = None;
                if self.save() {
                    self.proceed(pending, ctx);
                }
            }
            Some(Answer::Discard) => {
                self.question = None;
                self.proceed(pending, ctx);
            }
            Some(Answer::Cancel) => self.question = None,
            None => {}
        }
    }

    fn ask_recovery(&mut self, ctx: &egui::Context) {
        let Some(recovery) = self.recovery.clone() else {
            return;
        };
        let mut chosen = None;
        let modal = egui::Modal::new(egui::Id::unique("recovery")).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.heading("Есть автосохранение");
            ui.add_space(4.0);
            match &recovery {
                Recovery::Project(copy) => {
                    let name = copy
                        .project
                        .as_deref()
                        .and_then(Path::file_stem)
                        .map(|stem| stem.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    ui.label(format!(
                        "У проекта «{name}» есть автосохранение от {}: в нём правки, которых нет в \
                         файле проекта. Так бывает, когда Studio закрылась, не сохранив их.",
                        copy.when()
                    ));
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.button("Открыть автосохранение").clicked() {
                            chosen = Some(Choice::Copy);
                        }
                        let file = ui.button("Открыть файл проекта").on_hover_text(
                            "Автосохранение останется, пока в проекте не появятся новые правки: \
                             тогда на его место ляжет их копия",
                        );
                        if file.clicked() {
                            chosen = Some(Choice::File);
                        }
                        if ui.button("Отмена").clicked() {
                            chosen = Some(Choice::Cancel);
                        }
                    });
                }
                Recovery::Unsaved(copy) => {
                    ui.label(format!(
                        "Осталось автосохранение от {}: проект так и не сохранили, Studio \
                         закрылась раньше.",
                        copy.when()
                    ));
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.button("Восстановить").clicked() {
                            chosen = Some(Choice::Copy);
                        }
                        if ui.button("Удалить его").clicked() {
                            chosen = Some(Choice::Forget);
                        }
                        let later = ui
                            .button("Не сейчас")
                            .on_hover_text("Studio спросит о нём при следующем запуске");
                        if later.clicked() {
                            chosen = Some(Choice::Cancel);
                        }
                    });
                }
            }
        });
        if modal.should_close() && chosen.is_none() {
            chosen = Some(Choice::Cancel);
        }
        let Some(choice) = chosen else {
            return;
        };
        self.recovery = None;
        match (recovery, choice) {
            (Recovery::Project(copy) | Recovery::Unsaved(copy), Choice::Copy) => {
                self.editor.restore(&copy);
            }
            (Recovery::Project(copy), Choice::File) => {
                if let Some(path) = &copy.project {
                    self.editor.open_project(path);
                }
            }
            (Recovery::Unsaved(copy), Choice::Forget) => self.editor.forget_leftover(&copy),
            _ => {}
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        // пока человек печатает имя или число, клавиши принадлежат полю ввода. Рамка на кнопке,
        // которую переводит Tab, клавиш не отнимает: пробел по-прежнему пускает звук
        if ctx.text_edit_focused() {
            return;
        }
        for command in Command::ALL {
            // нажатие и повторы зажатой клавиши забираются из событий кадра: до кнопок окна они
            // не доходят. Лишние Shift и Alt клавише не мешают, как и в самом egui
            let (pressed, held) = ctx.input_mut(|input| {
                let (mut pressed, mut held) = (false, false);
                input.events.retain(|event| match event {
                    egui::Event::Key {
                        key,
                        modifiers,
                        pressed: true,
                        repeat,
                        ..
                    } if command
                        .shortcuts()
                        .iter()
                        .any(|s| s.logical_key == *key && modifiers.matches_logically(s.modifiers)) =>
                    {
                        if *repeat {
                            held = true;
                        } else {
                            pressed = true;
                        }
                        false
                    }
                    _ => true,
                });
                (pressed, held)
            });
            if (pressed || (held && command.repeats())) && self.enabled(command) {
                self.run(command, ctx);
            } else if pressed
                && matches!(
                    command,
                    Command::DeleteTimeSelection
                        | Command::Region
                        | Command::SplitAtSelection
                        | Command::RenameItem
                        | Command::VolumeEnvelope
                        | Command::Effects
                )
            {
                // клавиша есть, а выделения или выбранной дорожки нет: редактор подскажет, как их
                // сделать
                self.run(command, ctx);
            }
        }
    }

    // ---- части окна ----

    fn menu_item(&mut self, ui: &mut Ui, command: Command) {
        let mut button = Button::new(self.label(command));
        if let Some(keys) = command.shortcut_text() {
            button = button.shortcut_text(keys);
        }
        match command {
            Command::Mixer => button = button.selected(self.editor.mixer_open()),
            Command::Chat => button = button.selected(self.chat_open),
            _ => {}
        }
        if ui.add_enabled(self.enabled(command), button).clicked() {
            ui.close();
            let ctx = ui.ctx().clone();
            self.run(command, &ctx);
        }
    }

    /// Меню разложены так же, как в привычных звуковых редакторах: запись вставляют через
    /// «Вставку», режут и нормализуют через «Элемент». Справа в строке меню частота и длина
    /// проекта и выход звука.
    fn menu(&mut self, ui: &mut Ui) {
        egui::MenuBar::new().ui(ui, |ui| {
            if self.outer.is_some() {
                self.home_button(ui);
            }
            let menu = ui.menu_button("Файл", |ui| {
                for command in [
                    Command::New,
                    Command::Open,
                    Command::Save,
                    Command::SaveAs,
                    Command::CollectMedia,
                ] {
                    self.menu_item(ui, command);
                }
                ui.separator();
                self.menu_item(ui, Command::ProjectSettings);
                ui.separator();
                self.menu_item(ui, Command::Export);
                ui.separator();
                if self.outer.is_some() && ui.button(HOME).clicked() {
                    ui.close();
                    self.leave(Leave::Home, &ui.ctx().clone());
                }
                self.menu_item(ui, Command::Quit);
            });
            anchor::mark(ui.ctx(), Anchor::MenuFile, menu.response.rect);
            let menu = ui.menu_button("Правка", |ui| {
                self.menu_item(ui, Command::Undo);
                self.menu_item(ui, Command::Redo);
                ui.separator();
                for command in [
                    Command::Delete,
                    Command::RippleDelete,
                    Command::DeleteTimeSelection,
                ] {
                    self.menu_item(ui, command);
                }
                ui.separator();
                self.menu_item(ui, Command::SelectAll);
                ui.separator();
                self.snap_switch(ui, None);
                self.crossfade_switch(ui, None);
            });
            anchor::mark(ui.ctx(), Anchor::MenuEdit, menu.response.rect);
            let menu = ui.menu_button("Вид", |ui| {
                for command in [Command::ZoomIn, Command::ZoomOut, Command::ZoomFit] {
                    self.menu_item(ui, command);
                }
                ui.separator();
                for command in [
                    Command::TracksTaller,
                    Command::TracksLower,
                    Command::TracksFit,
                    Command::TracksNormal,
                ] {
                    self.menu_item(ui, command);
                }
                ui.separator();
                ui.menu_button("Масштаб окна", zoom_menu);
                ui.menu_button("Оформление", |ui| self.theme_menu(ui));
                self.spectrogram_switch(ui);
                ui.separator();
                self.menu_item(ui, Command::Mixer);
                if self.chat.is_some() {
                    self.menu_item(ui, Command::Chat);
                }
                self.menu_item(ui, Command::Results);
            });
            anchor::mark(ui.ctx(), Anchor::MenuView, menu.response.rect);
            let menu = ui.menu_button("Вставка", |ui| {
                self.menu_item(ui, Command::Import);
                ui.separator();
                for command in [Command::Marker, Command::NamedMarker, Command::Region] {
                    self.menu_item(ui, command);
                }
                ui.separator();
                self.menu_item(ui, Command::NewTrack);
            });
            anchor::mark(ui.ctx(), Anchor::MenuInsert, menu.response.rect);
            let menu = ui.menu_button("Элемент", |ui| {
                for command in [Command::Split, Command::SplitAtSelection, Command::MoveToCursor] {
                    self.menu_item(ui, command);
                }
                ui.separator();
                self.menu_item(ui, Command::RenameItem);
                self.menu_item(ui, Command::Normalize);
            });
            anchor::mark(ui.ctx(), Anchor::MenuItem, menu.response.rect);
            let menu = ui.menu_button("Дорожка", |ui| {
                for command in [Command::NewTrack, Command::RenameTrack, Command::RemoveTrack] {
                    self.menu_item(ui, command);
                }
                ui.separator();
                self.menu_item(ui, Command::VolumeEnvelope);
                self.menu_item(ui, Command::Effects);
                self.menu_item(ui, Command::TrackDelay);
                ui.separator();
                self.menu_item(ui, Command::MasterEffects);
                ui.separator();
                let track = self.editor.selected_track();
                let mut armed = track.is_some_and(|track| self.editor.armed(track).is_some());
                let ready = ui.add_enabled(
                    track.is_some(),
                    egui::Checkbox::new(&mut armed, "Готова к записи"),
                );
                if let (true, Some(track)) = (ready.clicked(), track) {
                    self.editor.toggle_arm(track);
                }
            });
            anchor::mark(ui.ctx(), Anchor::MenuTrack, menu.response.rect);
            let menu = ui.menu_button("Транспорт", |ui| {
                for command in [
                    Command::PlayStop,
                    Command::StopReturn,
                    Command::GoStart,
                    Command::GoEnd,
                    Command::GoToTime,
                ] {
                    self.menu_item(ui, command);
                }
                ui.separator();
                self.repeat_switch(ui, None);
                ui.separator();
                self.menu_item(ui, Command::Record);
                let inputs = ui.menu_button("Вход для записи", |ui| {
                    timeline::input_choices(ui, &mut self.editor);
                });
                if inputs.response.clicked() || inputs.response.hovered() && inputs.inner.is_none() {
                    self.editor.refresh_inputs();
                }
                timeline::delay_item(ui, &mut self.editor);
            });
            if menu.response.clicked() {
                // какой вход выбран в системе, знает она сама: по нему строка о задержке находит свою
                self.editor.refresh_inputs();
            }
            anchor::mark(ui.ctx(), Anchor::MenuTransport, menu.response.rect);
            if self.lesson.is_some() {
                let menu = ui.menu_button("Урок", |ui| self.lesson_menu(ui));
                anchor::mark(ui.ctx(), Anchor::MenuLesson, menu.response.rect);
            }
            if self.outer.is_some() {
                ui.menu_button("Справка", |ui| self.help_menu(ui));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.update_button(ui);
                let output = self
                    .editor
                    .player()
                    .output_name()
                    .unwrap_or("нет выхода")
                    .to_string();
                ui.label(RichText::new(output).color(theme::text_faint()))
                    .on_hover_text("Куда идёт звук");
                let summary = ui
                    .add(
                        egui::Label::new(RichText::new(self.editor.summary()).color(theme::text_dim()))
                            .sense(Sense::click()),
                    )
                    .on_hover_text(os::keys(
                        "Частота проекта и его длина. Щелчок — параметры проекта (Alt+Enter)",
                    ));
                anchor::mark(ui.ctx(), Anchor::ProjectInfo, summary.rect);
                if summary.clicked() {
                    self.open_project_settings();
                }
            });
        });
    }

    /// Домик в начале строки меню: обратно к урокам и своим проектам.
    fn home_button(&mut self, ui: &mut Ui) {
        let side = ui.spacing().interact_size.y;
        let (rect, response) = ui.allocate_exact_size(vec2(side + 6.0, side), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, HOME));
        let ink = if response.hovered() || response.has_focus() {
            ui.painter().rect_filled(rect, 4.0, theme::button_hover());
            theme::accent()
        } else {
            theme::text_dim()
        };
        let place = Rect::from_center_size(rect.center(), vec2(16.0, 16.0));
        icons::paint(ui.painter(), place, Icon::Home, ink);
        if response
            .on_hover_text("На начальный экран: уроки и проекты")
            .clicked()
        {
            self.leave(Leave::Home, &ui.ctx().clone());
        }
    }

    /// Меню «Справка»: программа вокруг редактора.
    fn help_menu(&mut self, ui: &mut Ui) {
        for (text, wish) in [
            ("Сообщить о проблеме…", Wish::Report),
            ("Обновление…", Wish::Updates),
        ] {
            if ui.button(text).clicked() {
                ui.close();
                self.wishes.push(wish);
            }
        }
        if let Some(outer) = &self.outer {
            ui.separator();
            let mut small = |text: &str| ui.label(RichText::new(text).small().color(theme::text_dim()));
            if let Some(person) = &outer.person {
                small(&format!("Вход через MChat: {person}"));
            }
            small(&outer.about);
        }
    }

    /// Вышла новая версия: кнопка у правого края строки меню.
    fn update_button(&mut self, ui: &mut Ui) {
        let Some(text) = self.outer.as_ref().and_then(|outer| outer.update.as_ref()) else {
            return;
        };
        let button = Button::new(RichText::new(text).color(theme::on_accent()))
            .fill(theme::accent())
            .stroke(Stroke::NONE);
        if ui
            .add(button)
            .on_hover_text("Вышла новая версия Studio")
            .clicked()
        {
            self.wishes.push(Wish::Updates);
        }
    }

    /// Кнопка панели инструментов: значок, а в подсказке название команды и клавиши. Экранный
    /// диктор и тесты зовут её коротким именем `name`.
    fn tool(&mut self, ui: &mut Ui, rect: Rect, command: Command, name: &str, icon: Icon) {
        if let Some(place) = tool_anchor(command) {
            anchor::mark(ui.ctx(), place, rect);
        }
        let hint = match command.shortcut_text() {
            Some(keys) => format!("{} ({keys})", self.label(command)),
            None => self.label(command),
        };
        let enabled = self.enabled(command);
        // огибающая — переключатель: кнопка горит, пока полоса огибающей выбранной дорожки открыта
        let on = (command == Command::VolumeEnvelope).then(|| {
            self.editor
                .envelope_target()
                .is_some_and(|track| self.editor.envelope_shown(track))
        });
        if tool_button(ui, rect, name, &hint, enabled, on, icon).clicked() {
            let ctx = ui.ctx().clone();
            self.run(command, &ctx);
        }
    }

    /// Переключатель автокроссфейда: на панели инструментов кнопка (`place` — её место), которая
    /// горит, пока он включён, в меню галочка.
    fn crossfade_switch(&mut self, ui: &mut Ui, place: Option<Rect>) {
        let on = self.editor.auto_crossfade();
        let hint = format!(
            "Автокроссфейд: стык после «Удалить выделенную область» сходится кроссфейдом {CROSSFADE_MS} мс, \
             куски заходят друг на друга, и стык не щёлкает. Сейчас {}.",
            if on { "включён" } else { "выключен" }
        );
        let clicked = match place {
            Some(rect) => {
                anchor::mark(ui.ctx(), Anchor::ToolCrossfade, rect);
                tool_button(ui, rect, "Кроссфейд", &hint, true, Some(on), Icon::Crossfade).clicked()
            }
            None => {
                let mut checked = on;
                ui.checkbox(&mut checked, "Автокроссфейд на стыках")
                    .on_hover_text(hint)
                    .clicked()
            }
        };
        if clicked {
            self.editor.set_auto_crossfade(!on);
        }
    }

    /// Спектрограмма вместо волны: галочка в меню «Вид».
    fn spectrogram_switch(&mut self, ui: &mut Ui) {
        let on = self.editor.spectrogram();
        let mut checked = on;
        let response = ui
            .checkbox(&mut checked, "Спектрограмма вместо волны")
            .on_hover_text(
                "Спектрограмма (Spectrogram): по высоте частоты, внизу низкие, вверху высокие; чем ярче, \
                 тем громче. Звон микрофона — яркая черта поперёк записи, гул сети — черта у самого низа. \
                 Частота под указателем видна рядом с ним",
            );
        if response.clicked() {
            self.editor.set_spectrogram(!on);
        }
    }

    /// Повтор: кнопка со стрелкой по кругу у пуска, шириной `button`, или галочка в меню
    /// «Транспорт».
    fn repeat_switch(&mut self, ui: &mut Ui, button: Option<f32>) {
        let on = self.editor.repeat();
        let hint = format!(
            "Повтор (R): звук идёт по кругу в выделенном времени, а без выделения — по всему проекту. \
             Сейчас {}.",
            if on { "включён" } else { "выключен" }
        );
        let clicked = if let Some(width) = button {
            let lit = on.then_some(theme::toggle_on());
            let button = transport_button(ui, width, "Повтор", &hint, lit, Icon::Repeat);
            anchor::mark(ui.ctx(), Anchor::Repeat, button.rect);
            button.clicked()
        } else {
            let mut checked = on;
            ui.checkbox(&mut checked, "Повтор по кругу")
                .on_hover_text(hint)
                .clicked()
        };
        if clicked {
            self.editor.set_repeat(!on);
        }
    }

    /// Красная кнопка записи: горит, пока запись идёт, и светится вполсилы, пока открывается вход.
    fn record_button(&mut self, ui: &mut Ui, width: f32) {
        let recording = self.editor.recording();
        let hint = if recording {
            "Закончить запись (Ctrl+R или Пробел): записанное ляжет на дорожку"
        } else {
            "Запись (Ctrl+R) с микрофона или звуковой карты: на дорожки, у которых нажата красная \
             кнопка, а если таких нет — на выбранную или на новую"
        };
        let fill = if recording {
            Some(theme::record())
        } else {
            let waits = self.editor.record_waits();
            waits.then(|| theme::record().gamma_multiply(0.45))
        };
        let button = transport_button(ui, width, "Запись", hint, fill, Icon::Record);
        anchor::mark(ui.ctx(), Anchor::Record, button.rect);
        if button.clicked() {
            self.run(Command::Record, &ui.ctx().clone());
        }
    }

    /// Открыть поле в часах транспорта: в нём прежнее время, выделенное целиком, поверх него
    /// набирают новое.
    fn open_clock(&mut self) {
        let text = format_clock(self.editor.now());
        self.clock = Some(ClockEdit {
            text: text.clone(),
            fresh: true,
            was: text,
        });
    }

    /// Часы транспорта: место курсора, а во время звука — место, которое звучит. Двойной щелчок
    /// по ним или Ctrl+J открывает поле, в котором набирают время курсора. Enter или щелчок мимо
    /// поля ставят курсор, Escape оставляет его на месте.
    fn clock(&mut self, ui: &mut Ui, playing: bool) {
        let font = FontId::monospace(20.0);
        if let Some(edit) = self.clock.as_mut() {
            let mut output = egui::TextEdit::singleline(&mut edit.text)
                .font(font)
                .desired_width(ui.available_width().min(132.0))
                .char_limit(16)
                .hint_text("12:34")
                .show(ui);
            if edit.fresh {
                edit.fresh = false;
                output.response.request_focus();
                let all = egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(edit.text.chars().count()),
                );
                output.state.cursor.set_char_range(Some(all));
                output.state.store(ui.ctx(), output.response.id);
            }
            if output.response.lost_focus() {
                let escaped = ui.input(|i| i.key_pressed(Key::Escape));
                if let Some(edit) = self.clock.take() {
                    if !escaped && edit.text.trim() != edit.was {
                        self.editor.go_to_typed(&edit.text);
                    }
                }
            }
            return;
        }
        let response = ui
            .add(
                egui::Label::new(RichText::new(format_clock(self.editor.now())).font(font).color(
                    match playing {
                        true if self.editor.recording() => theme::record(),
                        true => theme::playhead(),
                        false => theme::text(),
                    },
                ))
                .sense(Sense::click()),
            )
            .on_hover_text(os::keys(
                "Место курсора, а во время звука — место, которое звучит. Двойной щелчок (или Ctrl+J) — \
                 набрать время",
            ));
        if response.double_clicked() {
            self.open_clock();
        }
    }

    /// Микшер: кнопка в строке транспорта, которая горит, пока он открыт.
    fn mixer_switch(&mut self, ui: &mut Ui) {
        let on = self.editor.mixer_open();
        let button = Button::new("Микшер")
            .selected(on)
            .min_size(vec2(72.0, TRANSPORT_BUTTON.y));
        let response = ui.add(button).on_hover_text(os::keys(
            "Микшер (Ctrl+M): у каждой дорожки свой фейдер громкости и индикатор уровня, слева мастер",
        ));
        anchor::mark(ui.ctx(), Anchor::MixerButton, response.rect);
        if response.clicked() {
            self.editor.set_mixer_open(!on);
        }
    }

    /// Чат с ИИ: кнопка у края строки транспорта, которая горит, пока он открыт.
    fn chat_switch(&mut self, ui: &mut Ui) {
        if !self.enabled(Command::Chat) {
            return;
        }
        let button = Button::new("Чат")
            .selected(self.chat_open)
            .min_size(vec2(54.0, TRANSPORT_BUTTON.y));
        let hint = "Чат с ИИ (Ctrl+L): скажите, что сделать с записью, например «нарежь служение»";
        if ui.add(button).on_hover_text(os::keys(hint)).clicked() {
            self.run(Command::Chat, &ui.ctx().clone());
        }
    }

    /// Открыть окно «Параметры проекта» (Alt+Enter). Что его открывали, видно в журнале занятия.
    fn open_project_settings(&mut self) {
        self.settings = Some(ProjectSettings {
            rate: self.editor.project().sample_rate,
        });
        self.editor.note("project-settings");
    }

    /// Открыто ли окно «Параметры проекта».
    pub fn project_settings_open(&self) -> bool {
        self.settings.is_some()
    }

    /// Окно «Параметры проекта»: частота проекта, с которой выходит готовый файл, и частоты его
    /// записей. «ОК» или Enter записывают выбранное, «Отмена» или Escape закрывают окно как было.
    fn project_settings(&mut self, ctx: &egui::Context) {
        let Some(settings) = self.settings.as_mut() else {
            return;
        };
        let project = self.editor.project();
        let mut rates: Vec<(u32, &str)> = RATES.to_vec();
        if !rates.iter().any(|(rate, _)| *rate == project.sample_rate) {
            // частота, которую дала первая запись, а в списке её нет
            rates.push((project.sample_rate, "как у первой записи проекта"));
            rates.sort_unstable();
        }
        let mut answer = None;
        let modal = egui::Modal::new(egui::Id::unique("project-settings")).show(ctx, |ui| {
            ui.set_width(520.0);
            ui.heading("Параметры проекта");
            ui.add_space(8.0);
            ui.label(RichText::new("Частота дискретизации").strong());
            for (rate, why) in &rates {
                ui.horizontal(|ui| {
                    ui.radio_value(&mut settings.rate, *rate, rate_text(*rate));
                    ui.label(RichText::new(*why).color(theme::text_dim()));
                });
            }
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    "С этой частотой выходит готовый файл: WAV, 24 бита, стерео. Записи с другой частотой \
                     пересчитываются при сведении, на ленте ничего не сдвигается.",
                )
                .color(theme::text_dim()),
            );
            if !project.sources.is_empty() {
                ui.add_space(10.0);
                ui.label(RichText::new("Записи проекта").strong());
                egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                    for source in &project.sources {
                        let name = Path::new(&source.path)
                            .file_name()
                            .map_or_else(|| source.path.clone(), |n| n.to_string_lossy().into_owned());
                        let how = if source.sample_rate == settings.rate {
                            "как у проекта"
                        } else {
                            "пересчитывается"
                        };
                        ui.label(format!("{name}: {}, {how}", rate_text(source.sample_rate)));
                    }
                });
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.button("ОК").clicked() {
                    answer = Some(true);
                }
                if ui.button("Отмена").clicked() {
                    answer = Some(false);
                }
            });
        });
        if answer.is_none() {
            if modal.should_close() {
                answer = Some(false);
            } else if ctx.input(|i| i.key_pressed(Key::Enter)) {
                answer = Some(true);
            }
        }
        match answer {
            Some(true) => {
                let rate = settings.rate;
                self.settings = None;
                self.editor.set_project_rate(rate);
            }
            Some(false) => self.settings = None,
            None => {}
        }
    }

    /// Привязка: кнопка на панели инструментов (`place` — её место) или галочка в меню «Правка».
    fn snap_switch(&mut self, ui: &mut Ui, place: Option<Rect>) {
        let on = self.editor.snap();
        let hint = format!(
            "Привязка: края элементов, маркеры, регионы, края выделения и курсор после щелчка по \
             линейке прилипают к маркерам, краям регионов и элементов, курсору и началу проекта. \
             Alt на время жеста меняет её. Сейчас {}.",
            if on {
                "включена"
            } else {
                "выключена"
            }
        );
        let clicked = match place {
            Some(rect) => {
                anchor::mark(ui.ctx(), Anchor::ToolSnap, rect);
                tool_button(ui, rect, "Привязка", &hint, true, Some(on), Icon::Snap).clicked()
            }
            None => {
                let mut checked = on;
                ui.checkbox(&mut checked, "Привязка к маркерам и краям")
                    .on_hover_text(os::keys(&hint))
                    .clicked()
            }
        };
        if clicked {
            self.editor.set_snap(!on);
        }
    }

    /// Панель инструментов в углу над панелями дорожек: две строки значков, как в привычных
    /// звуковых редакторах. Вверху проект, отмена, импорт и экспорт, внизу правка на ленте.
    /// Значки стоят группами, между группами промежуток шире. Название и клавиши каждой кнопки —
    /// в подсказке под указателем.
    fn toolbar(&mut self, ui: &mut Ui) {
        let area = ui.max_rect();
        anchor::mark(ui.ctx(), Anchor::Toolbar, area);
        ui.painter().rect_filled(area, 0.0, theme::bar());
        // вверху: проект (новый, открыть, сохранить, параметры), отмена и возврат, импорт и
        // экспорт; внизу: привязка и кроссфейд, резка и удаление, маркер, регион и огибающая
        const GROUPS: [&[usize]; 2] = [&[4, 2, 2], &[2, 3, 3]];
        let width = |groups: &[usize]| {
            let buttons: usize = groups.iter().sum();
            buttons as f32 * TOOL_SIZE
                + (buttons - groups.len()) as f32 * TOOL_GAP
                + (groups.len() - 1) as f32 * GROUP_GAP
        };
        let grid = vec2(width(GROUPS[0]).max(width(GROUPS[1])), 2.0 * TOOL_SIZE + ROW_GAP);
        let origin = (area.center() - grid / 2.0).round();
        let places = |row: usize| {
            let top = origin.y + row as f32 * (TOOL_SIZE + ROW_GAP);
            let mut left = origin.x;
            let mut places = Vec::new();
            for (group, &buttons) in GROUPS[row].iter().enumerate() {
                if group > 0 {
                    left += GROUP_GAP - TOOL_GAP;
                }
                for _ in 0..buttons {
                    places.push(Rect::from_min_size(pos2(left, top), vec2(TOOL_SIZE, TOOL_SIZE)));
                    left += TOOL_SIZE + TOOL_GAP;
                }
            }
            places
        };
        let (upper, lower) = (places(0), places(1));
        let top = [
            (Command::New, "Новый проект", Icon::New),
            (Command::Open, "Открыть проект", Icon::Open),
            (Command::Save, "Сохранить проект", Icon::Save),
            (
                Command::ProjectSettings,
                "Параметры проекта",
                Icon::ProjectSettings,
            ),
            (Command::Undo, "Отменить", Icon::Undo),
            (Command::Redo, "Вернуть", Icon::Redo),
            (Command::Import, "Импорт", Icon::Import),
            (Command::Export, "Экспорт", Icon::Export),
        ];
        for ((command, name, icon), place) in top.into_iter().zip(upper) {
            self.tool(ui, place, command, name, icon);
        }
        self.snap_switch(ui, Some(lower[0]));
        self.crossfade_switch(ui, Some(lower[1]));
        let bottom = [
            (Command::Split, "Разрезать", Icon::Split),
            (Command::Delete, "Удалить", Icon::Delete),
            (Command::DeleteTimeSelection, "Удалить область", Icon::DeleteTime),
            (Command::Marker, "Маркер", Icon::Marker),
            (Command::Region, "Регион", Icon::Region),
            (Command::VolumeEnvelope, "Огибающая", Icon::Envelope),
        ];
        for ((command, name, icon), place) in bottom.into_iter().zip(lower.into_iter().skip(2)) {
            self.tool(ui, place, command, name, icon);
        }
    }

    /// Пустой проект без дорожек: посреди ленты рамка с приглашением перетащить запись, кнопками
    /// «Импорт записи…» и «Открыть проект…» и подсказкой, что звук можно записать самому.
    /// Пока над окном несут файл, рамка горит.
    fn empty_project(&mut self, ui: &mut Ui, place: Rect) {
        let zone = Rect::from_min_max(
            place.min + vec2(30.0, 40.0),
            pos2(
                place.right() - 30.0,
                (place.top() + 40.0 + EMPTY_HEIGHT).min(place.bottom() - 24.0),
            ),
        );
        if zone.width() < 380.0 || zone.height() < 150.0 {
            return;
        }
        let carried = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
        let (edge, width) = if carried {
            (theme::accent(), 2.0)
        } else {
            (theme::knob_edge(), 1.5)
        };
        let painter = ui.painter_at(zone.expand(2.0));
        painter.rect_filled(zone, 16.0, theme::panel().gamma_multiply(0.55));
        painter.extend(egui::Shape::dashed_line(
            &rounded_outline(zone, 16.0),
            Stroke::new(width, edge),
            6.0,
            5.0,
        ));
        // посреди рамки: приглашение, кнопки, две мелкие приписки
        let content = 20.0 + 14.0 + EMPTY_BUTTON.y + 14.0 + 2.0 * 16.0 + 4.0;
        let mut inner = ui.new_child(
            UiBuilder::new()
                .id_salt("empty-project")
                .max_rect(zone.shrink(16.0))
                .layout(Layout::top_down(Align::Center)),
        );
        inner.add_space(((zone.height() - 32.0 - content) / 2.0).floor().max(0.0));
        inner.label(
            RichText::new("Перетащите сюда запись: WAV, MP3, M4A, FLAC…")
                .size(17.0)
                .color(theme::text_dim()),
        );
        inner.add_space(14.0 - inner.spacing().item_spacing.y);
        let row = vec2(2.0 * EMPTY_BUTTON.x + 12.0, EMPTY_BUTTON.y);
        let ctx = ui.ctx().clone();
        let mut command = None;
        inner.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let import = ui
                .add_enabled(
                    self.enabled(Command::Import),
                    theme::primary_button(RichText::new("Импорт записи…").size(16.0)).min_size(EMPTY_BUTTON),
                )
                .on_hover_text(match Command::Import.shortcut_text() {
                    Some(keys) => format!("Выбрать файл со звуком ({keys})"),
                    None => "Выбрать файл со звуком".to_string(),
                });
            if import.clicked() {
                command = Some(Command::Import);
            }
            let open = ui
                .add_enabled(
                    self.enabled(Command::Open),
                    Button::new(RichText::new("Открыть проект…").size(16.0)).min_size(EMPTY_BUTTON),
                )
                .on_hover_text(match Command::Open.shortcut_text() {
                    Some(keys) => format!("Открыть сохранённый проект ({keys})"),
                    None => "Открыть сохранённый проект".to_string(),
                });
            if open.clicked() {
                command = Some(Command::Open);
            }
        });
        inner.add_space(14.0 - inner.spacing().item_spacing.y);
        inner.spacing_mut().item_spacing.y = 4.0;
        for text in [
            "или запишите голос или инструмент: красная кнопка внизу (Ctrl+R)",
            "или Файл → Новый проект, когда нужен чистый лист",
        ] {
            inner.label(
                RichText::new(os::keys(text))
                    .size(12.5)
                    .color(theme::text_faint()),
            );
        }
        if let Some(command) = command {
            self.run(command, &ctx);
        }
    }

    /// Высота дорожек под их панелями: ниже, ползунок, выше и все на экране.
    fn height_tools(&mut self, ui: &mut Ui) {
        let area = ui.max_rect().shrink2(vec2(3.0, 0.0));
        let button = |left: f32| {
            Rect::from_min_size(pos2(left, area.center().y - ZOOM_BUTTON.y / 2.0), ZOOM_BUTTON).round()
        };
        let lower = button(area.left());
        let fit = button(area.right() - ZOOM_BUTTON.x);
        let taller = button(fit.left() - 2.0 - ZOOM_BUTTON.x);
        self.tool(ui, lower, Command::TracksLower, "Дорожки ниже", Icon::TracksLower);
        let slider = Rect::from_x_y_ranges(lower.right() + 4.0..=taller.left() - 4.0, lower.y_range());
        self.timeline.height_slider(ui, &mut self.editor, slider);
        self.tool(
            ui,
            taller,
            Command::TracksTaller,
            "Дорожки выше",
            Icon::TracksTaller,
        );
        self.tool(
            ui,
            fit,
            Command::TracksFit,
            "Все дорожки на экране",
            Icon::TracksFit,
        );
    }

    /// Кнопки масштаба у правого конца полосы прокрутки: мельче, крупнее, весь проект.
    fn zoom_buttons(&mut self, ui: &mut Ui) {
        let area = ui.max_rect();
        anchor::mark(ui.ctx(), Anchor::Zoom, area);
        ui.painter().rect_filled(area, 0.0, theme::panel());
        let mut left = area.left() + 3.0;
        for (command, name, icon) in [
            (Command::ZoomOut, "Мельче", Icon::ZoomOut),
            (Command::ZoomIn, "Крупнее", Icon::ZoomIn),
            (Command::ZoomFit, "Весь проект", Icon::ZoomFit),
        ] {
            let rect =
                Rect::from_min_size(pos2(left, area.center().y - ZOOM_BUTTON.y / 2.0), ZOOM_BUTTON).round();
            self.tool(ui, rect, command, name, icon);
            left += ZOOM_BUTTON.x + 2.0;
        }
    }

    /// Строка транспорта под дорожками: кнопки, часы, выделение времени; справа сообщение
    /// редактора, ход экспорта и кнопка микшера.
    fn transport(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let playing = self.editor.playing();
        // рядом с панелью урока на ноутбуке строка узкая: кнопки и часы уже, а ход экспорта и
        // сообщение редактора уходят строкой ниже, чтобы ничего не заезжало на часы и кнопку микшера
        let chat = if self.enabled(Command::Chat) {
            CHAT_BUTTON_ROOM
        } else {
            0.0
        };
        let compact = ui.available_width() < FULL_TRANSPORT + chat;
        let gap = if compact { 6.0 } else { 10.0 };
        let width = if compact {
            TRANSPORT_WIDTH_COMPACT
        } else {
            TRANSPORT_BUTTON.x
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let home = transport_button(ui, width, "В начало", "В начало (Home)", None, Icon::ToStart);
            anchor::mark(&ctx, Anchor::Home, home.rect);
            if home.clicked() {
                self.run(Command::GoStart, &ctx);
            }
            let stop = transport_button(
                ui,
                width,
                "Стоп",
                "Стоп (Shift+Пробел): звук останавливается, курсор возвращается туда, откуда начали слушать",
                None,
                Icon::Stop,
            );
            anchor::mark(&ctx, Anchor::Stop, stop.rect);
            if stop.clicked() && playing {
                self.run(Command::StopReturn, &ctx);
            }
            let play = transport_button(
                ui,
                width,
                "Пуск",
                "Пуск (Пробел)",
                playing.then_some(theme::playhead().gamma_multiply(0.35)),
                Icon::Play,
            );
            anchor::mark(&ctx, Anchor::Play, play.rect);
            if play.clicked() && !playing {
                self.run(Command::PlayStop, &ctx);
            }
            if playing {
                // звук пошёл (кнопкой, пробелом или из меню): пауза кончилась
                self.paused_at = None;
            }
            let paused = self.paused_at.is_some_and(|at| at == self.editor.cursor());
            let pause = transport_button(
                ui,
                width,
                "Пауза",
                "Пауза (Пробел): звук останавливается, курсор остаётся на месте. Второе нажатие, \
                 как и пуск, продолжает отсюда",
                paused.then_some(theme::toggle_on()),
                Icon::Pause,
            );
            anchor::mark(&ctx, Anchor::Pause, pause.rect);
            if pause.clicked() {
                if playing {
                    // запись не встаёт на паузу, а кончается: кнопка после неё не горит
                    let recording = self.editor.recording();
                    self.run(Command::PlayStop, &ctx);
                    self.paused_at = (!recording).then(|| self.editor.cursor());
                } else if paused {
                    self.paused_at = None;
                    self.run(Command::PlayStop, &ctx);
                }
            }
            self.record_button(ui, width);
            self.repeat_switch(ui, Some(width));
            let end = transport_button(ui, width, "В конец", "В конец (End)", None, Icon::ToEnd);
            anchor::mark(&ctx, Anchor::End, end.rect);
            // все кнопки транспорта вместе: от «В начало» до «В конец»
            anchor::mark(&ctx, Anchor::Transport, home.rect.union(end.rect));
            if end.clicked() {
                self.run(Command::GoEnd, &ctx);
            }
            ui.add_space(gap);
            self.clock_box(
                ui,
                playing,
                if compact { CLOCK_WIDTH_COMPACT } else { CLOCK_WIDTH },
            );
            // выделение времени числами, если в строке на него хватает места: рядом с панелью
            // урока окно бывает узким, и тогда выделение видно только на линейке
            let room = ui.available_width();
            if room >= SELECTION_WIDTH + MIXER_BUTTON_ROOM + chat + NOTICE_ROOM {
                ui.add_space(10.0);
                self.selection_fields(ui);
            }
            ui.add_space(gap);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.chat_switch(ui);
                self.mixer_switch(ui);
                if compact {
                    return;
                }
                self.progress(ui);
                // сообщение занимает всё место, что осталось между часами и кнопками
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| self.notice(ui));
            });
        });
        if compact {
            let busy = self.editor.export_progress().is_some()
                || self.editor.collect_progress().is_some()
                || self.editor.unpack_progress().is_some();
            let notice = self.fresh_notice(ui);
            if busy || notice {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        self.progress(ui);
                        if notice {
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| self.notice(ui));
                        }
                    });
                });
            }
        }
    }

    /// Ход экспорта, копирования и распаковки записей с кнопками «Отмена» (в строке справа налево).
    fn progress(&mut self, ui: &mut Ui) {
        if let Some(progress) = self.editor.export_progress() {
            if ui.button("Отмена").clicked() {
                self.editor.cancel_export();
            }
            let stage = match self.editor.export_stage() {
                Some(ExportStage::Measuring) => "Измерение",
                _ => "Экспорт",
            };
            ui.add(
                egui::ProgressBar::new(progress)
                    .desired_width(160.0)
                    .text(format!("{stage}: {:.0}%", progress * 100.0)),
            );
        }
        if let Some(progress) = self.editor.collect_progress() {
            if ui
                .button("Отмена")
                .on_hover_text("Остановить копирование записей")
                .clicked()
            {
                self.editor.cancel_collect();
            }
            ui.add(
                egui::ProgressBar::new(progress)
                    .desired_width(160.0)
                    .text(format!("Копирование: {:.0}%", progress * 100.0)),
            );
        }
        if let Some(progress) = self.editor.unpack_progress() {
            // записи открытого проекта распаковываются сами: отменять тут нечего
            if self.editor.importing()
                && ui
                    .button("Отмена")
                    .on_hover_text("Не класть на ленту записи, которые распаковываются")
                    .clicked()
            {
                self.editor.cancel_import();
            }
            ui.add(
                egui::ProgressBar::new(progress)
                    .desired_width(160.0)
                    .text(format!("Распаковка: {:.0}%", progress * 100.0)),
            );
        }
    }

    /// Сообщение редактора: чем кончилась последняя команда. Не влезает — обрезано, а целиком его
    /// показывает подсказка под мышью: у обрезанной надписи egui заводит её сам.
    fn notice(&self, ui: &mut Ui) {
        if let Some(notice) = self.editor.notice() {
            let color = match notice.kind {
                NoticeKind::Info => theme::text_dim(),
                NoticeKind::Warning => theme::warning(),
                NoticeKind::Error => theme::error(),
            };
            let text = os::keys(&notice.text);
            ui.add(egui::Label::new(RichText::new(text).color(color)).truncate());
        }
    }

    /// Показывать ли сообщение строкой под узкой строкой транспорта: простое — первые
    /// `NOTICE_SECONDS` секунд, предупреждение и ошибку — пока их не сменит другое сообщение.
    fn fresh_notice(&mut self, ui: &Ui) -> bool {
        let Some(notice) = self.editor.notice() else {
            self.notice_since = None;
            return false;
        };
        let now = ui.input(|i| i.time);
        if self
            .notice_since
            .as_ref()
            .is_none_or(|(text, _)| *text != notice.text)
        {
            self.notice_since = Some((notice.text.clone(), now));
        }
        if notice.kind != NoticeKind::Info {
            return true;
        }
        let since = self.notice_since.as_ref().map_or(now, |(_, at)| *at);
        let left = NOTICE_SECONDS - (now - since);
        if left <= 0.0 {
            return false;
        }
        // строка уйдёт сама, даже если окно в это время ничем не трогают
        ui.ctx().request_repaint_after(Duration::from_secs_f64(left));
        true
    }

    /// Табло часов: подпись и время курсора крупными цифрами.
    fn clock_box(&mut self, ui: &mut Ui, playing: bool, width: f32) {
        let (rect, _) = ui.allocate_exact_size(vec2(width, 40.0), Sense::hover());
        anchor::mark(ui.ctx(), Anchor::Clock, rect);
        let painter = ui.painter_at(rect.expand(1.0));
        painter.rect(
            rect,
            4.0,
            theme::field(),
            Stroke::new(1.0, theme::field_edge()),
            StrokeKind::Inside,
        );
        let (label, color) = if self.editor.recording() {
            ("ЗАПИСЬ", theme::record())
        } else {
            ("ПОЗИЦИЯ", theme::text_faint())
        };
        painter.text(
            rect.left_top() + vec2(9.0, 4.0),
            Align2::LEFT_TOP,
            label,
            FontId::proportional(9.0),
            color,
        );
        let mut inside = ui.new_child(
            UiBuilder::new()
                .id_salt("clock")
                .max_rect(Rect::from_min_max(
                    rect.min + vec2(8.0, 13.0),
                    rect.max - vec2(6.0, 1.0),
                ))
                .layout(Layout::left_to_right(Align::Center)),
        );
        self.clock(&mut inside, playing);
    }

    /// Выделение времени числами: начало, конец и длина. Без выделения — прочерки.
    fn selection_fields(&mut self, ui: &mut Ui) {
        let label = ui.label(RichText::new("Выделение").size(11.5).color(theme::text_dim()));
        let mut place = label.rect;
        let span = self.editor.time_selection();
        let values = [
            ("Начало выделения", span.map(|(from, _)| from)),
            ("Конец выделения", span.map(|(_, to)| to)),
            ("Длина выделения", span.map(|(from, to)| to - from)),
        ];
        for (name, value) in values {
            let text = value.map_or_else(|| "—".to_string(), format_clock);
            let (rect, response) = ui.allocate_exact_size(vec2(TIME_FIELD_WIDTH, 24.0), Sense::hover());
            place = place.union(rect);
            response.widget_info(|| {
                let mut info = WidgetInfo::labeled(Role::Label, true, name);
                info.current_text_value = Some(text.clone());
                info
            });
            let painter = ui.painter_at(rect.expand(1.0));
            painter.rect(
                rect,
                3.0,
                theme::field(),
                Stroke::new(1.0, theme::field_edge()),
                StrokeKind::Inside,
            );
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                &text,
                FontId::monospace(12.0),
                if value.is_some() {
                    theme::text()
                } else {
                    theme::text_faint()
                },
            );
            response.on_hover_text(name);
        }
        anchor::mark(ui.ctx(), Anchor::Selection, place);
    }
}

/// Место окна у кнопки панели инструментов: на него показывает подсказка урока.
fn tool_anchor(command: Command) -> Option<Anchor> {
    Some(match command {
        Command::New => Anchor::ToolNew,
        Command::Open => Anchor::ToolOpen,
        Command::Save => Anchor::ToolSave,
        Command::ProjectSettings => Anchor::ToolSettings,
        Command::Undo => Anchor::ToolUndo,
        Command::Redo => Anchor::ToolRedo,
        Command::Import => Anchor::ToolImport,
        Command::Export => Anchor::ToolExport,
        Command::Split => Anchor::ToolSplit,
        Command::Delete => Anchor::ToolDelete,
        Command::DeleteTimeSelection => Anchor::ToolDeleteArea,
        Command::Marker => Anchor::ToolMarker,
        Command::Region => Anchor::ToolRegion,
        Command::VolumeEnvelope => Anchor::ToolEnvelope,
        _ => return None,
    })
}

/// Кнопка панели инструментов и её значок.
const TOOL_SIZE: f32 = 26.0;
/// Промежуток между кнопками одной группы, между группами и между двумя строками.
const TOOL_GAP: f32 = 3.0;
const GROUP_GAP: f32 = 10.0;
const ROW_GAP: f32 = 4.0;
/// Кнопка масштаба у полосы прокрутки.
const ZOOM_BUTTON: egui::Vec2 = egui::Vec2::new(22.0, 16.0);
/// Во сколько раз дорожки выше или ниже после одного нажатия клавиши или кнопки.
const HEIGHT_STEP: f32 = 1.25;
/// Сколько секунд высота дорожек стоит, прежде чем её запомнят.
const HEIGHT_REST: f64 = 0.5;
/// Рамка пустого проекта: высота не больше этой, кнопки в ней такого размера.
const EMPTY_HEIGHT: f32 = 380.0;
const EMPTY_BUTTON: egui::Vec2 = egui::Vec2::new(170.0, 40.0);
/// Кнопка транспорта, в узкой строке — поуже.
const TRANSPORT_BUTTON: egui::Vec2 = egui::Vec2::new(36.0, 30.0);
const TRANSPORT_WIDTH_COMPACT: f32 = 31.0;
/// Ширина табло часов, в узкой строке транспорта — поменьше.
const CLOCK_WIDTH: f32 = 150.0;
const CLOCK_WIDTH_COMPACT: f32 = 124.0;
/// Ширина поля начала, конца или длины выделения.
const TIME_FIELD_WIDTH: f32 = 76.0;
/// Сколько места в строке транспорта занимает выделение: подпись и три поля.
const SELECTION_WIDTH: f32 = 70.0 + 3.0 * (TIME_FIELD_WIDTH + 4.0);
/// Место для кнопки микшера и для сообщения редактора: меньше этого выделение не показывается.
const MIXER_BUTTON_ROOM: f32 = 90.0;
const NOTICE_ROOM: f32 = 160.0;
/// Место кнопки «Чат» у тех, кому он открыт.
const CHAT_BUTTON_ROOM: f32 = 60.0;
/// Сколько нужно строке транспорта целиком: семь кнопок, часы, микшер и место для сообщения.
/// Уже — строка узкая: сообщение и ход экспорта уходят строкой ниже.
const FULL_TRANSPORT: f32 =
    7.0 * TRANSPORT_BUTTON.x + 6.0 * 4.0 + 10.0 + CLOCK_WIDTH + 10.0 + MIXER_BUTTON_ROOM + NOTICE_ROOM;
/// Сколько секунд простое сообщение видно строкой под узкой строкой транспорта.
const NOTICE_SECONDS: f64 = 8.0;

/// Какую долю окна по ширине занимает панель урока, когда её открывают, и её пределы.
const LESSON_SHARE: f32 = 0.36;
const LESSON_MIN_WIDTH: f32 = 380.0;
const LESSON_MAX_WIDTH: f32 = 760.0;

/// Масштаб всего окна: как Ctrl+плюс в браузере.
fn zoom_menu(ui: &mut Ui) {
    let now = ui.ctx().zoom_factor();
    for zoom in prefs::ZOOMS {
        let text = format!("{:.0} %", zoom * 100.0);
        if ui.radio((now - zoom).abs() < 0.01, text).clicked() {
            ui.ctx().set_zoom_factor(zoom);
        }
    }
    ui.separator();
    ui.label(
        RichText::new(os::keys("Ctrl+плюс — крупнее, Ctrl+минус — мельче"))
            .small()
            .color(theme::text_dim()),
    );
}

impl EditorApp {
    /// «Вид → Оформление»: светлая, тёмная или как в системе, как в MChat. Выбор общий с окном
    /// MixPilot.
    fn theme_menu(&mut self, ui: &mut Ui) {
        let now = self.look.choice();
        for choice in theme::Choice::ALL {
            if ui.radio(now == choice, choice.title()).clicked() {
                let ctx = ui.ctx().clone();
                self.look.choose(&ctx, choice);
            }
        }
        ui.separator();
        ui.label(
            RichText::new("общее для MixPilot и MixPilot Studio")
                .small()
                .color(theme::text_dim()),
        );
    }
}

/// Сколько мест щелчков показывает окно измерений.
const CLICKS_SHOWN: usize = 4;
/// Сколько звонов показывает окно измерений.
const RINGS_SHOWN: usize = 3;

impl EditorApp {
    /// Окно с измерениями готового файла: что на самом деле легло на диск.
    fn results(&mut self, ctx: &egui::Context) {
        let count = self.editor.export_count();
        if count != self.results_seen {
            // новый готовый файл показывает свои измерения сам
            self.results_seen = count;
            self.results_open = true;
        }
        let Some(exported) = self.editor.last_export() else {
            self.results_open = false;
            return;
        };
        if !self.results_open {
            return;
        }
        let mut open = true;
        let mut jump = None;
        // над строкой транспорта, у правого края
        let corner = ctx.content_rect().right_bottom() - vec2(14.0, 68.0);
        egui::Window::new("Готовый файл")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .pivot(Align2::RIGHT_BOTTOM)
            .default_pos(corner)
            .show(ctx, |ui| jump = results_table(ui, exported));
        self.results_open = open;
        if let Some(time) = jump {
            self.editor.set_cursor(time);
            let width = self.editor.lane_width;
            self.editor.view.reveal(time, width);
        }
    }
}

/// Секунды для показа: два знака и запятая.
fn seconds_text(seconds: f64) -> String {
    format!("{seconds:.2} с").replace('.', ",")
}

/// Частота для показа: «440 Гц», «2,5 кГц».
fn hertz_text(hz: f64) -> String {
    if hz >= 1000.0 {
        format!("{:.1} кГц", hz / 1000.0).replace('.', ",")
    } else {
        format!("{} Гц", hz.round())
    }
}

/// Строки окна измерений. Возвращает место щелчка, на которое нажали: туда нужно поставить курсор.
fn results_table(ui: &mut Ui, exported: &Exported) -> Option<Time> {
    let mut jump = None;
    let name = exported
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    ui.label(RichText::new(name).strong())
        .on_hover_text(exported.path.display().to_string());
    ui.add_space(4.0);
    let row = |ui: &mut Ui, name: &str, hint: &str, value: RichText| {
        ui.label(RichText::new(name).color(theme::text_dim()))
            .on_hover_text(hint);
        ui.label(value);
        ui.end_row();
    };
    egui::Grid::new("results")
        .num_columns(2)
        .spacing(vec2(18.0, 5.0))
        .show(ui, |ui| {
            row(ui, "Длина", "Длина готового файла", format_clock(exported.length).into());
            let Ok(measure) = &exported.measure else {
                return;
            };
            row(
                ui,
                "Громкость",
                "Громкость всего файла по EBU R 128 (интегральная)",
                format!("{} LUFS", db_text(measure.lufs_integrated as f32)).into(),
            );
            row(
                ui,
                "Истинный пик",
                "Наибольшее значение волны, считая и то, что между сэмплами",
                format!("{} dBTP", db_text(measure.true_peak_db as f32)).into(),
            );
            let clipping = if measure.clip_runs == 0 {
                RichText::new("нет")
            } else {
                RichText::new(format!(
                    "мест: {}, сэмплов: {}",
                    measure.clip_runs, measure.clipped_samples
                ))
                .color(theme::warning())
            };
            row(
                ui,
                "Перегруз",
                "Места, где два и больше сэмплов подряд стоят на полной шкале",
                clipping,
            );
            row(
                ui,
                "Тишина в начале",
                "Сколько секунд в начале файла тише −60 дБFS",
                seconds_text(measure.leading_silence).into(),
            );
            row(
                ui,
                "Тишина в конце",
                "Сколько секунд в конце файла тише −60 дБFS",
                seconds_text(measure.trailing_silence).into(),
            );
            ui.label(RichText::new("Щелчки").color(theme::text_dim()))
                .on_hover_text(
                    "Разрывы волны: стык или начало звука без фейда. Нажмите на время, чтобы поставить туда курсор.",
                );
            if measure.clicks == 0 {
                ui.label("нет");
            } else {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(measure.clicks.to_string()).color(theme::warning()));
                    for seconds in measure.click_times.iter().take(CLICKS_SHOWN) {
                        let time = Time::from_secs_f64(*seconds);
                        if ui.link(format_clock(time)).clicked() {
                            jump = Some(time);
                        }
                    }
                    if measure.clicks > CLICKS_SHOWN {
                        ui.label("…");
                    }
                });
            }
            ui.end_row();
            row(
                ui,
                "Фон",
                "Уровень пауз: десятая доля самых тихих окон по 100 мс между началом и концом звука",
                format!("{} дБFS", db_text(measure.noise_floor_db as f32)).into(),
            );
            // гул, который тише фона на 12 дБ и больше, не слышен: в паузах шум, а не сеть
            let hum = if measure.hum_db.is_finite() && measure.hum_db > measure.noise_floor_db - 12.0 {
                format!("{} дБFS, {} Гц", db_text(measure.hum_db as f32), measure.hum_hz)
            } else {
                "нет".to_string()
            };
            row(
                ui,
                "Гул сети",
                "50 или 60 Гц с призвуками в самых тихих местах, там же, где считается фон",
                hum.into(),
            );
            row(
                ui,
                "Полоса речи",
                "Доля 1–4 кГц во всём звуке: здесь живёт разборчивость. Просела — голос стал глухим",
                format!("{} дБ", db_text(measure.speech_band_db as f32)).into(),
            );
            ui.label(RichText::new("Звон").color(theme::text_dim()))
                .on_hover_text(
                    "Узкий свист, который стоит на одной частоте: микрофон завёлся. Нажмите на время, чтобы поставить туда курсор.",
                );
            if measure.ring_count == 0 {
                ui.label("нет");
            } else {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(measure.ring_count.to_string()).color(theme::warning()));
                    for ring in measure.rings.iter().take(RINGS_SHOWN) {
                        let time = Time::from_secs_f64(ring.at);
                        let text = format!("{} на {}", hertz_text(ring.hz), format_clock(time));
                        let link = ui.link(text).on_hover_text(format!(
                            "{} дБFS, {}",
                            db_text(ring.db as f32),
                            seconds_text(ring.dur)
                        ));
                        if link.clicked() {
                            jump = Some(time);
                        }
                    }
                    if measure.ring_count > RINGS_SHOWN {
                        ui.label("…");
                    }
                });
            }
            ui.end_row();
        });
    if let Err(why) = &exported.measure {
        ui.add_space(4.0);
        ui.label(RichText::new(format!("Измерения нет: {why}.")).color(theme::warning()));
    }
    jump
}

impl Drop for EditorApp {
    /// Окно закрылось посреди урока: занятие кончается, сохраняет работу ученика и оставляет
    /// отчёт. После внутренней ошибки этого не делается: проекту в памяти уже нельзя верить, а
    /// всё, что ученик успел сделать, есть в логе занятия.
    fn drop(&mut self) {
        if std::thread::panicking() {
            return;
        }
        if let Some(lesson) = &mut self.lesson {
            lesson.finish(&mut self.editor, "окно закрыто");
        }
        // высоту дорожек поменяли перед самым закрытием, и запомнить её ещё не успели
        let height = self.common_height();
        if let Some(file) = self
            .prefs_file
            .as_ref()
            .filter(|_| height != self.prefs.track_height)
        {
            self.prefs.track_height = height;
            let _ = self.prefs.save(file);
        }
        // окно закрыли как обычно: о несохранённом уже спросили, копия больше не нужна
        self.editor.discard_copy();
    }
}

impl eframe::App for EditorApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.background(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

/// Цвет значка: маркеры и регионы цвета маркеров, огибающая цвета огибающей, пуск зелёный, запись
/// красная.
fn tint(icon: Icon) -> Color32 {
    match icon {
        Icon::Marker | Icon::Region => theme::marker(),
        Icon::Envelope => theme::envelope(),
        Icon::Play => theme::playhead(),
        Icon::Record => theme::record(),
        _ => theme::text(),
    }
}

/// Точки контура прямоугольника `rect` со скруглёнными углами радиуса `radius`, по часовой
/// стрелке и замкнуто: по ним рисуется пунктир.
fn rounded_outline(rect: Rect, radius: f32) -> Vec<egui::Pos2> {
    let radius = radius.min(rect.width() / 2.0).min(rect.height() / 2.0);
    let corners = [
        (rect.right_top() + vec2(-radius, radius), -90.0_f32),
        (rect.right_bottom() + vec2(-radius, -radius), 0.0),
        (rect.left_bottom() + vec2(radius, -radius), 90.0),
        (rect.left_top() + vec2(radius, radius), 180.0),
    ];
    let mut points = Vec::new();
    for (center, from) in corners {
        for step in 0..=6 {
            let angle = (from + step as f32 * 15.0).to_radians();
            points.push(center + radius * vec2(angle.cos(), angle.sin()));
        }
    }
    points.push(points[0]);
    points
}

/// Квадратная кнопка со значком на месте `rect`. `name` — имя для экранного диктора и тестов,
/// `hint` — подсказка под указателем. `on` — у переключателя: включён ли он (тогда кнопка синяя).
fn tool_button(
    ui: &mut Ui,
    rect: Rect,
    name: &str,
    hint: &str,
    enabled: bool,
    on: Option<bool>,
    icon: Icon,
) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let response = ui.interact(rect, ui.scope_id().with(("tool", name)), sense);
    response.widget_info(|| match on {
        Some(on) => WidgetInfo::selected(Role::Button, enabled, on, name),
        None => WidgetInfo::labeled(Role::Button, enabled, name),
    });
    let lit = on == Some(true);
    let fill = if lit {
        theme::toggle_on()
    } else if enabled && response.is_pointer_button_down_on() {
        theme::button_down()
    } else if enabled && response.hovered() {
        theme::button_hover()
    } else {
        theme::tool()
    };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, fill);
    let side = (rect.width().min(rect.height()) - 8.0).clamp(10.0, 18.0);
    let color = if !enabled {
        theme::text_faint()
    } else if lit {
        Color32::WHITE
    } else {
        tint(icon)
    };
    icons::paint(
        &painter,
        Rect::from_center_size(rect.center(), vec2(side, side)),
        icon,
        color,
    );
    response.on_hover_text(os::keys(hint))
}

/// Кнопка транспорта со значком. `fill` — цвет кнопки, пока она горит: пуск, пока звук идёт,
/// пауза, пока звук на ней стоит, запись, пока она идёт, повтор, пока он включён.
fn transport_button(
    ui: &mut Ui,
    width: f32,
    name: &str,
    hint: &str,
    fill: Option<Color32>,
    icon: Icon,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, TRANSPORT_BUTTON.y), Sense::click());
    // повтор, пауза и запись — переключатели: горят, пока включены
    let switch = matches!(icon, Icon::Repeat | Icon::Pause | Icon::Record);
    response.widget_info(|| {
        if switch {
            WidgetInfo::selected(Role::Button, true, fill.is_some(), name)
        } else {
            WidgetInfo::labeled(Role::Button, true, name)
        }
    });
    let color = match fill {
        Some(fill) => fill,
        None if response.is_pointer_button_down_on() => theme::button_down(),
        None if response.hovered() => theme::button_hover(),
        None => theme::button(),
    };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, color);
    let icon_color = if switch && fill.is_some() {
        Color32::WHITE
    } else {
        tint(icon)
    };
    icons::paint(
        &painter,
        Rect::from_center_size(rect.center(), vec2(16.0, 16.0)),
        icon,
        icon_color,
    );
    response.on_hover_text(os::keys(hint))
}
