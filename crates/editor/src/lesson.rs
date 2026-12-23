//! Урок в редакторе: ход занятия из `mixpilot-editor-lesson`, связанный с открытым проектом,
//! экспортом и папкой ученика.
//!
//! Окна здесь нет. [`LessonRun`] умеет всё, что умеет панель урока: начать занятие и собрать
//! проект ученика, пересчитывать живые проверки, по кнопке «Проверить» собрать готовый файл и
//! отдать его проверкам, записать отчёт и поставить итог в очередь MixPilot. Панель (`pane.rs`)
//! только показывает это и зовёт эти же методы, поэтому урок целиком проверяется тестами без экрана.

use crate::editor::{capitalize, Editor, ExportEnd, NoticeKind, Saved};
use mixpilot_editor_audio::{measure_file, Measure, WavFile};
use mixpilot_editor_core::{file, Project};
use mixpilot_editor_lesson::checks::RenderOutcome;
use mixpilot_editor_lesson::data::{self, ResultTrack, Sender};
use mixpilot_editor_lesson::report::{self, ReportInfo};
use mixpilot_editor_lesson::session::{
    safe_name, same_path, CheckStart, Hint, LessonSession, Phase, Places, Regime, Setup, World,
};
use mixpilot_editor_lesson::stamp::{self, Civil};
use mixpilot_editor_lesson::{Lesson, ReferenceFiles, Severity};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::Instant;

/// Переменная окружения пробного режима: с `1` урок идёт без входа через MChat и итог никуда
/// не уходит. Так же называется пробный режим приложения MixPilot.
pub const MOCK_ENV: &str = "MIXPILOT_MOCK";
/// Имя ученика в пробном режиме, если его не назвали.
const MOCK_STUDENT: &str = "Пробный ученик";
/// Что сказать, когда занятие или окно хотят убрать, а решение преподавателя ещё записывается.
pub const REFERENCE_BUSY: &str = "Решение преподавателя ещё записывается. Дождитесь конца записи.";

/// Что сказать до начала урока, у которого ещё нет решения преподавателя. `None` — урок ни с чем
/// работу не сравнивает.
///
/// Без решения обязательная проверка «как у преподавателя» не считается, и в обучении шаг с ней не
/// пройти: об этом лучше узнать заранее.
pub fn without_solution(lesson: &Lesson) -> Option<&'static str> {
    let mut compared = lesson
        .steps
        .iter()
        .flat_map(|step| &step.checks)
        .filter(|check| check.uses_reference())
        .peekable();
    compared.peek()?;
    Some(if compared.any(|check| check.severity == Severity::Hard) {
        "У урока ещё нет решения преподавателя, а с ним сравниваются обязательные проверки: в режиме \
         «Обучение» урок дальше них не пойдёт, выберите «Практику». Преподаватель проходит урок сам и \
         записывает решение в меню «Урок»."
    } else {
        "У урока ещё нет решения преподавателя: проверки «как у преподавателя» останутся без ответа. \
         Преподаватель записывает решение в меню «Урок»."
    })
}

/// Ключи запуска, которые относятся к уроку.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LessonOptions {
    /// Папка урока (`--lesson`).
    pub lesson: PathBuf,
    /// Папка данных MixPilot (`--data`).
    pub data: Option<PathBuf>,
    /// Папка учеников (`--students`).
    pub students: Option<PathBuf>,
    /// Режим (`--regime`). Без него режим выбирают на первом экране урока.
    pub regime: Option<Regime>,
    /// Имя ученика (`--student`): только в пробном режиме.
    pub student: Option<String>,
}

/// Всё, что известно об уроке до его начала.
#[derive(Debug, Clone, PartialEq)]
pub struct LessonSetup {
    pub lesson: Lesson,
    /// Имя ученика, как оно пишется в отчёте.
    pub student: String,
    /// Папка ученика внутри папки учеников.
    pub folder: String,
    pub students_dir: PathBuf,
    /// Где лежат решения, записанные на этом компьютере, по папке на урок. `None` — решение
    /// записывается в папку самого урока.
    ///
    /// Папка уроков установленной Studio меняется целиком с каждым обновлением: решение, записанное
    /// в неё, пропало бы.
    pub solutions: Option<PathBuf>,
    pub regime: Option<Regime>,
    /// Кто ставит итог в очередь MixPilot. В пробном режиме некому: итог никуда не уходит.
    pub sender: Option<Sender>,
    /// PIN преподавателя из настроек MixPilot. Без него действия преподавателя открыты.
    pub teacher_pin: Option<String>,
    pub mock: bool,
}

/// Прочитать урок и узнать, кто его проходит. `env` отдаёт переменные окружения, `program_dir` —
/// папка, где лежит программа, `version` — версия редактора для итога урока.
pub fn prepare(
    options: &LessonOptions,
    env: &dyn Fn(&str) -> Option<String>,
    program_dir: Option<&Path>,
    version: &str,
) -> Result<LessonSetup, String> {
    let lesson = Lesson::load(&options.lesson).map_err(|e| format!("Урок не открылся: {e}"))?;
    let blockers = lesson.blockers();
    if !blockers.is_empty() {
        return Err(format!(
            "Урок «{}» в Studio пока пройти нельзя:\n\n— {}",
            lesson.title,
            blockers.join("\n— ")
        ));
    }
    let mock = env(MOCK_ENV).as_deref() == Some("1");
    let data = data::find_data_root(options.data.as_deref(), env, program_dir);
    let config = match &data {
        Some(data) => {
            Some(data::read_config(data, env).map_err(|e| format!("Настройки MixPilot не читаются: {e}"))?)
        }
        None => None,
    };
    let (student, folder, sender) = if mock {
        let name = options
            .student
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(MOCK_STUDENT);
        (name.to_string(), safe_name(name), None)
    } else {
        if options.student.is_some() {
            return Err(format!(
                "Ключ --student работает только в пробном режиме ({MOCK_ENV}=1). В обычном ученик тот, кто \
                 вошёл в MixPilot через MChat."
            ));
        }
        let Some(data) = &data else {
            return Err(
                "Папка данных MixPilot не найдена. Запустите урок из MixPilot или назовите папку ключом --data."
                    .into(),
            );
        };
        let Some(student) = data::read_account(data).map_err(|e| capitalize(&e))? else {
            return Err(
                "В MixPilot никто не вошёл. Откройте MixPilot, войдите через MChat и запустите урок ещё раз."
                    .into(),
            );
        };
        let Some(install_id) = data::read_install(data) else {
            return Err(
                "В папке данных нет номера установки MixPilot (install.json). Запустите MixPilot один раз и \
                 начните урок снова."
                    .into(),
            );
        };
        let sender = Sender {
            data: data.clone(),
            user_id: student.user_id.clone(),
            identity: student.identity(),
            install_id,
            app_version: version.to_string(),
        };
        (student.display_name, student.folder, Some(sender))
    };
    let students_dir = options
        .students
        .clone()
        .or_else(|| config.as_ref().map(|config| config.students_dir.clone()))
        .or_else(|| program_dir.map(|dir| dir.join("students")))
        .unwrap_or_else(|| PathBuf::from("students"));
    let students_dir = std::path::absolute(&students_dir).unwrap_or(students_dir);
    Ok(LessonSetup {
        lesson,
        student,
        folder,
        students_dir,
        solutions: None,
        regime: options.regime,
        sender,
        teacher_pin: config.and_then(|config| config.teacher_pin),
        mock,
    })
}

/// Часы занятия. Тесты ставят свои, чтобы отчёт и имена файлов были известны заранее.
pub struct Clock {
    /// Миллисекунды от 1970 года.
    pub now_ms: Box<dyn Fn() -> i64>,
    /// Время по часам этого компьютера: им подписаны папка и файлы занятия.
    pub local: Box<dyn Fn() -> Civil>,
}

impl Clock {
    pub fn system() -> Clock {
        Clock {
            now_ms: Box::new(stamp::now_ms),
            local: Box::new(stamp::local_now),
        }
    }
}

/// Чем будить экран, когда фоновая работа урока закончилась.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// На каком экране урок.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Урок ещё не начат: первый экран с описанием и выбором режима.
    Ready,
    Running,
    Finished,
}

/// Какой готовый файл урок сейчас ждёт от редактора.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Awaiting {
    /// Файл ученика для кнопки «Проверить».
    Check,
    /// Файл преподавателя: записывается решение.
    Reference,
}

/// Что стало с итогом урока на пути в MChat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Queued {
    /// Занятие ещё идёт.
    NotYet,
    /// Пробный режим: итог никуда не уходит.
    Mock,
    /// Итог лежит в очереди MixPilot: отправит его приложение.
    Done(PathBuf),
    Failed(String),
}

enum Wanted {
    Check,
    /// Решение преподавателя: проект в том виде, в каком из него собирается готовый файл, и куда
    /// решение записывается.
    Reference(Arc<Project>, ReferenceFiles),
}

struct Waiting {
    wanted: Wanted,
    path: PathBuf,
    /// Сколько экспортов кончилось к началу этого: следующий — наш.
    ends: u64,
    since: Instant,
}

type Measured = Receiver<Result<Measure, String>>;

/// Занятие, которое началось.
struct Live {
    session: LessonSession,
    places: Places,
    started_local: Civil,
    track: ResultTrack,
    waiting: Option<Waiting>,
    /// Фоновые измерения: запись урока и готовый файл преподавателя.
    material: Option<Measured>,
    reference: Option<Measured>,
    /// Останавливает фоновые измерения, когда занятие убирают.
    stop: Arc<AtomicBool>,
    /// Отчёт о законченном занятии записан.
    concluded: bool,
    report: Option<PathBuf>,
    queued: Queued,
    /// Что пошло не так вокруг урока: это видит ученик и преподаватель.
    problems: Vec<String>,
    /// Ответ на последнее нажатие, если оно не удалось: «сначала мини-тест шага».
    flash: Option<String>,
}

impl Drop for Live {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

pub struct LessonRun {
    setup: LessonSetup,
    clock: Clock,
    wake: Wake,
    regime: Regime,
    live: Option<Live>,
    /// Почему урок не начался, когда его начинали в последний раз.
    start_problem: Option<String>,
    /// PIN преподавателя уже назвали.
    teacher: bool,
}

/// Мир, как его видит занятие: открытый проект, курсор и журнал редактора.
fn world(editor: &Editor, now_ms: i64) -> World<'_> {
    let session = editor.session();
    World {
        now_ms,
        project: editor.project(),
        file: session.file(),
        dirty: session.is_dirty(),
        serial: session.serial(),
        epoch: editor.epoch(),
        cursor: editor.cursor().as_secs_f64(),
        time_sel: editor
            .time_selection()
            .map(|(from, to)| (from.as_secs_f64(), to.as_secs_f64())),
        playing: editor.playing(),
        repeat: editor.repeat(),
        journal: session.journal(),
    }
}

/// Последнее сообщение редактора: им объясняется, почему команда не вышла.
fn said(editor: &Editor) -> String {
    editor
        .notice()
        .map(|notice| notice.text.clone())
        .unwrap_or_else(|| "Studio не сказала почему".into())
}

/// Открыт ли в редакторе проект урока. Занятие следит за этим само, но только пока идёт: после
/// конца урока спросить можно только у редактора.
fn project_open(session: &LessonSession, editor: &Editor) -> bool {
    match session.project_file() {
        None => true,
        Some(ours) => editor.session().file().is_some_and(|open| same_path(open, ours)),
    }
}

fn same_place(a: &Path, b: &Path) -> bool {
    let full = |path: &Path| std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    full(a) == full(b)
}

/// Измерить файл WAV в фоне.
fn measure_in_background(path: PathBuf, stop: Arc<AtomicBool>, wake: Wake) -> Measured {
    let (sender, done) = channel();
    let work = move || {
        let measured = WavFile::open(&path).map_err(|e| e.to_string()).and_then(|file| {
            match measure_file(&file, &AtomicU32::new(0), &stop) {
                Ok(Some(measure)) => Ok(measure),
                Ok(None) => Err("измерение прервано".to_string()),
                Err(e) => Err(e.to_string()),
            }
        });
        let _ = sender.send(measured);
        wake();
    };
    // поток не запустился: получатель увидит, что отправителя нет, и скажет «не измерено»
    let _ = std::thread::Builder::new()
        .name("mixpilot-editor-measure".into())
        .spawn(work);
    done
}

/// Собрать проект ученика и открыть его. С готовым стартовым проектом урока берётся он, без
/// него запись урока кладётся целиком на одну дорожку.
fn build_project(editor: &mut Editor, lesson: &Lesson, target: &Path) -> Result<(), String> {
    match &lesson.template {
        Some(template) => {
            let project =
                file::load(template).map_err(|e| format!("Стартовый проект урока не открылся. {e}"))?;
            file::save(target, &project).map_err(|e| format!("Проект ученика не сохранился. {e}"))?;
        }
        None => {
            editor.new_project();
            if let Some(material) = &lesson.material {
                if editor.import_files(std::slice::from_ref(material)) != 1 {
                    return Err(format!("Запись урока не легла на ленту. {}", said(editor)));
                }
            }
            if !editor.save_as(target) {
                return Err(said(editor));
            }
        }
    }
    // проект открывается заново, с чистой историей: «Отменить» у ученика не уберёт запись урока
    // с ленты, а журнал действий начинается с его первой правки
    if !editor.open_project(target) {
        return Err(said(editor));
    }
    Ok(())
}

impl LessonRun {
    pub fn new(setup: LessonSetup, clock: Clock, wake: Wake) -> LessonRun {
        let regime = setup.regime.unwrap_or(Regime::Learn);
        LessonRun {
            setup,
            clock,
            wake,
            regime,
            live: None,
            start_problem: None,
            teacher: false,
        }
    }

    // ---- что показывать ----

    pub fn setup(&self) -> &LessonSetup {
        &self.setup
    }

    pub fn lesson(&self) -> &Lesson {
        &self.setup.lesson
    }

    pub fn regime(&self) -> Regime {
        self.regime
    }

    /// Режим можно выбрать, пока урок не начат и его не назвали при запуске.
    pub fn regime_open(&self) -> bool {
        self.live.is_none() && self.setup.regime.is_none()
    }

    pub fn set_regime(&mut self, regime: Regime) {
        if self.regime_open() {
            self.regime = regime;
        }
    }

    pub fn stage(&self) -> Stage {
        match &self.live {
            None => Stage::Ready,
            Some(live) if live.session.phase() == Phase::Finished => Stage::Finished,
            Some(_) => Stage::Running,
        }
    }

    /// Занятие, если оно начато.
    pub fn session(&self) -> Option<&LessonSession> {
        self.live.as_ref().map(|live| &live.session)
    }

    /// Папка и файлы этого занятия.
    pub fn places(&self) -> Option<&Places> {
        self.live.as_ref().map(|live| &live.places)
    }

    /// Какой готовый файл урок ждёт от редактора.
    pub fn awaiting(&self) -> Option<Awaiting> {
        let waiting = self.live.as_ref()?.waiting.as_ref()?;
        Some(match waiting.wanted {
            Wanted::Check => Awaiting::Check,
            Wanted::Reference(..) => Awaiting::Reference,
        })
    }

    /// Идут фоновые измерения: экрану стоит перерисоваться, когда они кончатся.
    pub fn busy(&self) -> bool {
        self.live
            .as_ref()
            .is_some_and(|live| live.material.is_some() || live.reference.is_some())
    }

    /// Ответ на последнее нажатие, которое не удалось.
    pub fn flash(&self) -> Option<&str> {
        self.live.as_ref()?.flash.as_deref()
    }

    pub fn problems(&self) -> &[String] {
        self.live
            .as_ref()
            .map(|live| live.problems.as_slice())
            .unwrap_or_default()
    }

    /// Страница отчёта, когда она записана.
    pub fn report(&self) -> Option<&Path> {
        self.live.as_ref()?.report.as_deref()
    }

    pub fn queued(&self) -> &Queued {
        self.live
            .as_ref()
            .map(|live| &live.queued)
            .unwrap_or(&Queued::NotYet)
    }

    /// Записано ли решение преподавателя: без него проверки «как у преподавателя» молчат.
    pub fn has_reference(&self) -> bool {
        match &self.live {
            Some(live) => live.session.reference().is_some(),
            None => self.reference().recorded(),
        }
    }

    /// Решение, с которым сравнивается работа: записанное на этом компьютере главнее того, что
    /// пришло с уроком.
    fn reference(&self) -> ReferenceFiles {
        let own = self.own_reference();
        if own.recorded() {
            own
        } else {
            self.setup.lesson.reference.clone()
        }
    }

    /// Куда преподаватель записывает своё решение.
    fn own_reference(&self) -> ReferenceFiles {
        let lesson = &self.setup.lesson;
        match &self.setup.solutions {
            Some(dir) => ReferenceFiles::in_dir(&dir.join(&lesson.id)),
            None => lesson.reference.clone(),
        }
    }

    /// Текст файла теории из папки урока. Пустой, если файла нет.
    pub fn theory(&self, file: &str) -> String {
        std::fs::read_to_string(self.setup.lesson.theory_dir.join(file)).unwrap_or_default()
    }

    /// Открыт ли сейчас проект урока: и пока урок идёт, и после его конца.
    pub fn in_project(&self, editor: &Editor) -> bool {
        self.live
            .as_ref()
            .is_some_and(|live| project_open(&live.session, editor))
    }

    // ---- преподаватель ----

    /// Действия преподавателя открыты: PIN не задан или его уже назвали.
    pub fn teacher_allowed(&self) -> bool {
        self.teacher || self.setup.teacher_pin.is_none()
    }

    /// Назвать PIN преподавателя. Возвращает, подошёл ли он.
    pub fn unlock(&mut self, pin: &str) -> bool {
        if self.setup.teacher_pin.as_deref() == Some(pin.trim()) {
            self.teacher = true;
        }
        self.teacher_allowed()
    }

    // ---- ход урока ----

    /// Почему урок не начался, когда его начинали в последний раз.
    pub fn start_problem(&self) -> Option<&str> {
        self.start_problem.as_deref()
    }

    /// Начать занятие: завести папку, собрать и открыть проект ученика, прочитать решение
    /// преподавателя. Несохранённое в открытом проекте пропадает: спросить о нём — дело экрана.
    pub fn start(&mut self, editor: &mut Editor) -> Result<(), String> {
        let started = self.begin(editor);
        self.start_problem = started.clone().err();
        started
    }

    fn begin(&mut self, editor: &mut Editor) -> Result<(), String> {
        if self.live.is_some() {
            return Err("Урок уже идёт.".into());
        }
        let lesson = &self.setup.lesson;
        let started_local = (self.clock.local)();
        let places = Places::new(
            &self.setup.students_dir,
            &self.setup.folder,
            &lesson.id,
            &stamp::file_stamp(&started_local),
        );
        std::fs::create_dir_all(&places.work_dir)
            .map_err(|e| format!("Папка ученика {} не создалась: {e}", places.work_dir.display()))?;
        let project_file = if lesson.own_project {
            let target = places.work_dir.join(format!("{}.{}", lesson.id, file::EXTENSION));
            build_project(editor, lesson, &target)?;
            Some(target)
        } else {
            None
        };
        let mut problems = Vec::new();
        for source in &editor.project().sources {
            if let Some(why) = editor.missing(source.id) {
                problems.push(format!("Запись {} не открылась: {why}", source.path));
            }
        }
        // варианты ответа в тестах у каждого занятия стоят по-своему: порядок берётся от времени
        // начала, и верный ответ не угадать по месту ни с первого раза, ни при повторе урока
        let shuffle = (self.clock.now_ms)() as u64;
        let mut session = LessonSession::new(
            lesson.clone(),
            Setup {
                student: self.setup.student.clone(),
                regime: self.regime,
                work_dir: places.work_dir.clone(),
                project_file,
                shuffle: Some(shuffle),
            },
        );
        let stop = Arc::new(AtomicBool::new(false));
        let reference = self.reference();
        let mut solution = None;
        if reference.recorded() {
            match file::load(&reference.project) {
                Ok(project) => solution = Some(project),
                Err(e) => problems.push(format!("Решение преподавателя не читается. {e}")),
            }
        }
        // готовый файл преподавателя уже измерен, когда записывали решение; если измерения нет или
        // оно не читается, а сам файл здесь, он измеряется заново
        let measured = reference.load_measure();
        let wav = reference.wav.exists();
        let reference_job = (wav && !matches!(measured, Some(Ok(_))))
            .then(|| measure_in_background(reference.wav.clone(), stop.clone(), self.wake.clone()));
        let measure = match measured {
            Some(Ok(measure)) => Some(measure),
            Some(Err(why)) if !wav => {
                problems.push(format!("Измерение решения преподавателя не читается: {why}"));
                None
            }
            _ => None,
        };
        session.set_reference(solution, measure);
        let material_job = match &lesson.material {
            Some(material) if lesson.uses_material_measure() => Some(measure_in_background(
                material.clone(),
                stop.clone(),
                self.wake.clone(),
            )),
            _ => None,
        };
        session.start(&world(editor, (self.clock.now_ms)()));
        let mut live = Live {
            session,
            places,
            started_local,
            track: ResultTrack::new(),
            waiting: None,
            material: material_job,
            reference: reference_job,
            stop,
            concluded: false,
            report: None,
            queued: Queued::NotYet,
            problems,
            flash: None,
        };
        live.flush();
        self.live = Some(live);
        Ok(())
    }

    /// Вызывается перед каждым кадром, после `Editor::tick`: забирает готовые измерения и готовый
    /// файл, пересчитывает живые проверки, дописывает лог.
    pub fn tick(&mut self, editor: &mut Editor) {
        let now = (self.clock.now_ms)();
        let Some(live) = &mut self.live else {
            return;
        };
        live.poll_measures();
        live.poll_export(editor, now);
        live.session.observe(&world(editor, now));
        live.flush();
        self.conclude_once(editor, now);
    }

    /// Задание шага появилось на экране после объяснений (урок подсказками): с этой минуты
    /// занятие считает, что ученик сделал на шаге. Нажатое за объяснениями не засчитано.
    pub fn open_task(&mut self, editor: &Editor) {
        let now = (self.clock.now_ms)();
        let Some(live) = &mut self.live else {
            return;
        };
        live.session.open_task(&world(editor, now));
        live.flush();
    }

    /// «Проверить»: посчитать проверки шага. Если среди них есть проверки по готовому файлу,
    /// редактор сначала собирает его; ответ придёт, когда экспорт кончится.
    pub fn check(&mut self, editor: &mut Editor) {
        let now = (self.clock.now_ms)();
        let Some(live) = &mut self.live else {
            return;
        };
        if live.waiting.is_some() {
            return;
        }
        if editor.export_progress().is_some() {
            live.flash = Some("Идёт экспорт: дождись его конца и нажми «Проверить» ещё раз.".into());
            return;
        }
        let started = live.session.begin_check(&world(editor, now));
        match started {
            Ok(CheckStart::Done(_)) => live.flash = None,
            Ok(CheckStart::Render(path)) => {
                live.flash = None;
                let ends = editor.export_ends();
                if editor.export_wav(&path) {
                    live.waiting = Some(Waiting {
                        wanted: Wanted::Check,
                        path,
                        ends,
                        since: Instant::now(),
                    });
                } else {
                    // экспорт не начался (на ленте пусто): проверки по готовому файлу не выполнены
                    let outcome = RenderOutcome {
                        path,
                        exists: false,
                        measure: None,
                        bits: None,
                        error: Some(said(editor)),
                    };
                    if let Err(why) = live.session.finish_check(&world(editor, now), outcome, 0) {
                        live.flash = Some(capitalize(&why));
                    }
                }
            }
            Err(why) => live.flash = Some(capitalize(&why)),
        }
        live.flush();
    }

    /// «Подсказка». Текст подсказки занятие запоминает само; сюда возвращается то, что экрану
    /// нужно показать сверх этого: файл теории.
    pub fn hint(&mut self, editor: &Editor) -> Option<Hint> {
        let now = (self.clock.now_ms)();
        let live = self.live.as_mut()?;
        let hint = match live.session.hint(&world(editor, now)) {
            Ok(Hint::Nothing(text)) => {
                live.flash = Some(capitalize(&text));
                Some(Hint::Nothing(text))
            }
            Ok(hint) => {
                live.flash = None;
                Some(hint)
            }
            Err(why) => {
                live.flash = Some(capitalize(&why));
                None
            }
        };
        live.flush();
        hint
    }

    /// «Показать решение»: решение преподавателя появляется на ленте. С `force` его показывает
    /// преподаватель, не дожидаясь неудачных проверок. Возвращает, показано ли оно.
    pub fn show_solution(&mut self, editor: &Editor, force: bool) -> bool {
        let now = (self.clock.now_ms)();
        let Some(live) = &mut self.live else {
            return false;
        };
        let shown = live.session.show_solution(&world(editor, now), force);
        live.answered(shown)
    }

    /// Убрать решение преподавателя с ленты.
    pub fn hide_solution(&mut self) {
        if let Some(live) = &mut self.live {
            live.session.hide_solution();
        }
    }

    /// Решение преподавателя, которое сейчас показано на ленте. Над чужим проектом его нет:
    /// рисовать его можно только поверх проекта урока.
    pub fn solution(&self, editor: &Editor) -> Option<&Project> {
        let session = &self.live.as_ref()?.session;
        if session.solution_shown() && project_open(session, editor) {
            session.reference()
        } else {
            None
        }
    }

    /// «Дальше»; с `force` — пропуск шага преподавателем. Возвращает, перешли ли. С последнего
    /// шага «Дальше» заканчивает урок.
    pub fn next(&mut self, editor: &mut Editor, force: bool) -> bool {
        let now = (self.clock.now_ms)();
        let Some(live) = &mut self.live else {
            return false;
        };
        let moved = match live.session.next(&world(editor, now), force) {
            Ok(()) => {
                live.flash = None;
                true
            }
            Err(why) => {
                live.flash = Some(capitalize(&why));
                false
            }
        };
        live.flush();
        self.conclude_once(editor, now);
        moved
    }

    /// Ответы на мини-тест шага: номер варианта на каждый вопрос.
    pub fn answer_step_quiz(&mut self, editor: &Editor, answers: &[Option<usize>]) -> bool {
        let now = (self.clock.now_ms)();
        let Some(live) = &mut self.live else {
            return false;
        };
        let result = live
            .session
            .answer_step_quiz(&world(editor, now), answers)
            .map(|_| ());
        live.answered(result)
    }

    /// Ответы на тест после урока. Отчёт переписывается: в нём появляется тест.
    pub fn answer_quiz(&mut self, editor: &Editor, answers: &[Option<usize>]) -> bool {
        let now = (self.clock.now_ms)();
        let Some(live) = &mut self.live else {
            return false;
        };
        let result = live.session.answer_quiz(&world(editor, now), answers).map(|_| ());
        let answered = live.answered(result);
        if answered {
            self.conclude(now);
        }
        answered
    }

    /// Закончить занятие раньше последнего шага. Готовый файл, который собирался для «Проверить»,
    /// больше не нужен.
    pub fn finish(&mut self, editor: &mut Editor, reason: &str) {
        let now = (self.clock.now_ms)();
        let Some(live) = &mut self.live else {
            return;
        };
        if live.session.phase() != Phase::Running {
            return;
        }
        if matches!(&live.waiting, Some(waiting) if matches!(waiting.wanted, Wanted::Check)) {
            live.waiting = None;
            editor.cancel_export();
        }
        live.session.finish(&world(editor, now), reason);
        live.flash = None;
        live.flush();
        self.conclude_once(editor, now);
    }

    /// Записывается решение преподавателя: собирается его готовый файл. Пока он собирается,
    /// занятие нельзя убирать: проект решения сохраняется вслед за файлом, и без занятия в папке
    /// урока остались бы готовый файл от нового решения и проект от старого.
    pub fn recording_reference(&self) -> bool {
        self.awaiting() == Some(Awaiting::Reference)
    }

    /// Убрать законченное занятие и вернуться к первому экрану: урок можно пройти ещё раз.
    /// Возвращает, убрано ли оно: пока записывается решение преподавателя, занятие остаётся.
    pub fn again(&mut self) -> bool {
        let free = self.stage() == Stage::Finished && !self.recording_reference();
        if free {
            self.live = None;
        }
        free
    }

    /// Записать открытый проект как решение преподавателя: сам проект, его готовый файл и измерение
    /// этого файла. Файл собирается в фоне; с его концом проверки «как у преподавателя» начинают
    /// считаться.
    pub fn save_reference(&mut self, editor: &mut Editor) -> Result<(), String> {
        let files = self.own_reference();
        let Some(live) = &mut self.live else {
            return Err("Сначала начните урок: решение записывается из проекта урока.".into());
        };
        if !project_open(&live.session, editor) {
            return Err("Открыт не проект урока: решение записывается из него.".into());
        }
        if live.waiting.is_some() || editor.export_progress().is_some() {
            return Err("Идёт экспорт: дождитесь его конца.".into());
        }
        if let Some(dir) = files.project.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("Папка для решения {} не создалась: {e}", dir.display()))?;
        }
        let project = editor.session().snapshot();
        let ends = editor.export_ends();
        if !editor.export_wav(&files.wav) {
            return Err(said(editor));
        }
        live.waiting = Some(Waiting {
            path: files.wav.clone(),
            wanted: Wanted::Reference(project, files),
            ends,
            since: Instant::now(),
        });
        Ok(())
    }

    /// Урок кончился: один раз сохранить работу ученика и записать отчёт.
    fn conclude_once(&mut self, editor: &mut Editor, now: i64) {
        let Some(live) = &mut self.live else {
            return;
        };
        if live.session.phase() != Phase::Finished || live.concluded {
            return;
        }
        // работа ученика остаётся в его проекте: отчёт ссылается на то, что он сделал, а не на
        // проект, каким его собрал урок
        let own = live.session.project_file().is_some() && project_open(&live.session, editor);
        if own && editor.session().is_dirty() && editor.save() != Saved::Done {
            live.problems
                .push(format!("Проект ученика не сохранён. {}", said(editor)));
        }
        self.conclude(now);
    }

    /// Записать отчёт и поставить итог урока в очередь MixPilot. После теста по уроку вызывается
    /// ещё раз: отчёт переписывается, в очередь уходит следующая запись того же итога.
    fn conclude(&mut self, now: i64) {
        let reference_wav = self.reference().wav;
        let Some(live) = &mut self.live else {
            return;
        };
        live.concluded = true;
        let lesson = &self.setup.lesson;
        let info = ReportInfo {
            places: &live.places,
            started_local: live.started_local,
            reference_wav: reference_wav.exists().then_some(reference_wav.as_path()),
        };
        match report::write(&live.session, &info) {
            Ok(page) => live.report = Some(page),
            Err(e) => live.problems.push(format!("Отчёт не записался: {e}")),
        }
        live.queued = match &self.setup.sender {
            None => Queued::Mock,
            Some(sender) => {
                let summary = report::summary(&live.session);
                let finished = live.session.finished_ms();
                match sender.send(&summary, &lesson.rev, finished, &mut live.track, now) {
                    Ok(file) => Queued::Done(file),
                    Err(e) => Queued::Failed(capitalize(&e)),
                }
            }
        };
    }
}

impl Live {
    /// Дописать новые события занятия в лог. Лог не записался — об этом говорится один раз.
    fn flush(&mut self) {
        let log = self.places.log();
        if let Err(e) = report::append_log(&log, self.session.take_events()) {
            let problem = format!("Лог занятия не пишется: {e}");
            if !self.problems.contains(&problem) {
                self.problems.push(problem);
            }
        }
    }

    fn answered(&mut self, result: Result<(), String>) -> bool {
        let answered = match result {
            Ok(()) => {
                self.flash = None;
                true
            }
            Err(why) => {
                self.flash = Some(capitalize(&why));
                false
            }
        };
        self.flush();
        answered
    }

    fn poll_measures(&mut self) {
        let take = |job: &mut Option<Measured>| -> Option<Result<Measure, String>> {
            let result = match job.as_ref()?.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => Err("поток измерения оборвался".into()),
            };
            *job = None;
            Some(result)
        };
        match take(&mut self.material) {
            Some(Ok(measure)) => self.session.set_material_measure(Some(measure)),
            Some(Err(why)) => self.problems.push(format!("Запись урока не измерена: {why}")),
            None => {}
        }
        match take(&mut self.reference) {
            Some(Ok(measure)) => {
                let project = self.session.reference().cloned();
                self.session.set_reference(project, Some(measure));
            }
            Some(Err(why)) => self
                .problems
                .push(format!("Готовый файл преподавателя не измерен: {why}")),
            None => {}
        }
    }

    /// Экспорт, которого ждал урок, кончился: отдать готовый файл проверкам или записать решение.
    fn poll_export(&mut self, editor: &mut Editor, now: i64) {
        if !matches!(&self.waiting, Some(waiting) if editor.export_ends() != waiting.ends) {
            return;
        }
        let Some(waiting) = self.waiting.take() else {
            return;
        };
        let end = match editor.export_ended() {
            Some(ended) if same_place(&ended.path, &waiting.path) => ended.end.clone(),
            _ => ExportEnd::Failed("Studio записала другой файл".into()),
        };
        match waiting.wanted {
            Wanted::Check => {
                let took = waiting.since.elapsed().as_millis() as u64;
                let outcome = |exists, measure, error| RenderOutcome {
                    path: waiting.path.clone(),
                    exists,
                    measure,
                    bits: exists.then_some(24),
                    error,
                };
                let outcome = match end {
                    ExportEnd::Cancelled => {
                        self.session.cancel_check(&world(editor, now));
                        self.flash = Some("Проверка остановлена: готовый файл не собран.".into());
                        return;
                    }
                    ExportEnd::Failed(why) => outcome(false, None, Some(why)),
                    ExportEnd::Written(Ok(measure)) => outcome(true, Some(measure), None),
                    ExportEnd::Written(Err(why)) => outcome(true, None, Some(why)),
                };
                if let Err(why) = self.session.finish_check(&world(editor, now), outcome, took) {
                    self.flash = Some(capitalize(&why));
                }
            }
            Wanted::Reference(project, files) => {
                let measure = match end {
                    ExportEnd::Cancelled => {
                        return editor.notify(NoticeKind::Info, "Запись решения остановлена");
                    }
                    ExportEnd::Failed(why) => {
                        return editor.notify(
                            NoticeKind::Error,
                            format!("Решение не записано: готовый файл не получился. {why}"),
                        );
                    }
                    ExportEnd::Written(measure) => measure,
                };
                // прежнее измерение относилось к прежнему файлу
                let _ = std::fs::remove_file(&files.measure);
                if let Err(e) = file::save(&files.project, &project) {
                    return editor.notify(
                        NoticeKind::Error,
                        format!("Решение не записано: проект преподавателя не сохранился. {e}"),
                    );
                }
                let kept = match &measure {
                    Ok(measure) => files
                        .save_measure(measure)
                        .map_err(|e| format!("измерение его готового файла не сохранилось: {e}")),
                    Err(why) => Err(format!("его готовый файл не измерен: {why}")),
                };
                let place = files.project.parent().unwrap_or(&files.project).display();
                match kept {
                    Ok(()) => editor.notify(
                        NoticeKind::Info,
                        format!("Решение преподавателя записано в папку {place}"),
                    ),
                    Err(why) => editor.notify(
                        NoticeKind::Warning,
                        format!("Решение записано в папку {place}, но {why}"),
                    ),
                }
                // прежнее фоновое измерение относилось к старому файлу
                self.reference = None;
                self.session
                    .set_reference(Some(Project::clone(&project)), measure.ok());
            }
        }
    }
}
