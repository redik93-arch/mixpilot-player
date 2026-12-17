//! Ход занятия: шаги, живые галочки, «Проверить», подсказки, тесты.
//!
//! Занятие само ничего не читает и не пишет: редактор показывает ему мир (`World`: проект, курсор,
//! журнал действий), а оно отвечает состоянием для экрана и событиями для лога. Часы тоже приходят
//! снаружи, поэтому один и тот же ход занятия всегда даёт один и тот же отчёт.
//!
//! Правила хода те же, что в приложении MixPilot:
//!
//! - живые проверки шага считаются по ходу работы: до первого «Проверить» невыполненная просто
//!   ждёт, после — показывается ошибкой (жёсткая) или замечанием (мягкая);
//! - «Проверить» считает всё, а если у шага есть проверки по готовому файлу, сначала просит
//!   редактор собрать его;
//! - в режиме «Обучение» дальше пускают, когда жёсткие проверки шага выполнены; в «Практике» и на
//!   «Экзамене» остановок нет, на экзамене нет и подсказок;
//! - проект поменяли после готового файла — его проверки ждут новой кнопки «Проверить».
//!
//! Два правила у редактора свои:
//!
//! - в уроке подсказками объяснения шага всплывают раньше задания, и то, что ученик нажимал, пока
//!   их читал, шагу не засчитывается: счёт идёт с той минуты, когда задание появилось
//!   (`open_task`);
//! - варианты ответа в тестах у каждого занятия стоят по-своему (`Setup::shuffle`): верный ответ
//!   нельзя угадать по месту.

use crate::checks::{describe_target, evaluate, ActionDone, Context, RenderOutcome, Seen, Verdict};
use crate::lesson::{Anchor, Lesson, Question, Severity, Slide, View, When};
use crate::report::measure_summary;
use crate::stamp;
use mixpilot_editor_audio::Measure;
use mixpilot_editor_core::{JournalEntry, JournalEvent, Project};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

/// Режим урока.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Regime {
    /// Дальше только когда жёсткие проверки шага выполнены.
    Learn,
    /// Без остановок, разбор в конце.
    Practice,
    /// Без остановок и без подсказок.
    Exam,
}

impl Regime {
    pub const ALL: [Regime; 3] = [Regime::Learn, Regime::Practice, Regime::Exam];

    /// Как режим пишется в отчёте и в командной строке.
    pub fn name(self) -> &'static str {
        match self {
            Regime::Learn => "learn",
            Regime::Practice => "practice",
            Regime::Exam => "exam",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Regime::Learn => "Обучение",
            Regime::Practice => "Практика",
            Regime::Exam => "Экзамен",
        }
    }

    /// Чем режим отличается, одной строкой для ученика.
    pub fn about(self) -> &'static str {
        match self {
            Regime::Learn => "Дальше пускает, когда шаг сделан. Есть подсказки.",
            Regime::Practice => "Без остановок: ошибки разберём в отчёте. Есть подсказки.",
            Regime::Exam => "Без остановок и без подсказок.",
        }
    }

    pub fn parse(text: &str) -> Option<Regime> {
        Regime::ALL.into_iter().find(|regime| regime.name() == text)
    }
}

/// Что с проверкой сейчас.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Пока нельзя сказать: нет готового файла или решения преподавателя.
    Pending,
    /// Ещё не выполнена, но «Проверить» на шаге не нажимали: ошибкой не считается.
    Watching,
    Ok,
    /// Жёсткая проверка не выполнена.
    Fail,
    /// Мягкая проверка не выполнена: замечание.
    Warn,
    /// До проверки не дошли.
    Skipped,
}

impl Status {
    pub fn name(self) -> &'static str {
        match self {
            Status::Pending => "pending",
            Status::Watching => "watching",
            Status::Ok => "ok",
            Status::Fail => "fail",
            Status::Warn => "warn",
            Status::Skipped => "skipped",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CheckState {
    pub id: String,
    /// Шаг, которому принадлежит проверка.
    pub step: String,
    /// Вид проверки, как в файле урока.
    pub kind: &'static str,
    pub severity: Severity,
    pub message: String,
    pub theory: Option<String>,
    pub when: When,
    /// На что проверка смотрит: «дорожка 1, первый элемент».
    pub target: String,
    pub status: Status,
    /// Что сейчас.
    pub value: String,
    /// Что нужно.
    pub detail: String,
}

/// Мягкая проверка урока, которую редактор пока не умеет считать. В счёт она не идёт, но ученик
/// и преподаватель её видят.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unchecked {
    pub id: String,
    pub step: String,
    pub message: String,
    pub why: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepStatus {
    Pending,
    Active,
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuizItem {
    pub q: String,
    /// Варианты ответа, как они записаны в уроке.
    pub options: Vec<String>,
    /// В каком порядке варианты стоят на экране: номера из `options`, каждый один раз. Ответ
    /// ученика, верный вариант, лог и отчёт называют вариант его номером в `options`, а не местом
    /// на экране.
    pub order: Vec<usize>,
    /// Что выбрал ученик; `None` — без ответа.
    pub chosen: Option<usize>,
    /// Верный вариант и разбор открываются после ответа.
    pub answer: Option<usize>,
    pub correct: Option<bool>,
    pub why: String,
    pub theory: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuizState {
    pub answered: bool,
    pub correct: usize,
    pub items: Vec<QuizItem>,
}

/// Перемешивание вариантов ответа. Зерно приходит снаружи, как и часы: одно и то же занятие
/// всегда даёт один и тот же порядок.
struct Shuffle(u64);

impl Shuffle {
    /// Следующее число (SplitMix64): соседние зёрна дают непохожие ряды, поэтому зерном годится
    /// и время начала занятия.
    fn number(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Порядок `count` вариантов: каждый стоит на любом месте с равной вероятностью.
    fn order(&mut self, count: usize) -> Vec<usize> {
        let mut order: Vec<usize> = (0..count).collect();
        for last in (1..count).rev() {
            let pick = (self.number() % (last as u64 + 1)) as usize;
            order.swap(last, pick);
        }
        order
    }
}

impl QuizState {
    /// `shuffle` — чем перемешать варианты на экране; без него они стоят как в уроке.
    fn new(questions: &[Question], shuffle: &mut Option<Shuffle>) -> Option<QuizState> {
        if questions.is_empty() {
            return None;
        }
        Some(QuizState {
            answered: false,
            correct: 0,
            items: questions
                .iter()
                .map(|question| QuizItem {
                    q: question.q.clone(),
                    options: question.options.clone(),
                    order: match shuffle {
                        Some(shuffle) => shuffle.order(question.options.len()),
                        None => (0..question.options.len()).collect(),
                    },
                    chosen: None,
                    answer: None,
                    correct: None,
                    why: String::new(),
                    theory: question.theory.clone(),
                })
                .collect(),
        })
    }

    pub fn total(&self) -> usize {
        self.items.len()
    }

    /// Проставить ответы ученика: что выбрал, что верно, разбор.
    fn grade(&mut self, questions: &[Question], answers: &[Option<usize>]) -> Result<usize, String> {
        if answers.len() != self.items.len() {
            return Err(format!(
                "ответов нужно {}, а пришло {}",
                self.items.len(),
                answers.len()
            ));
        }
        self.correct = 0;
        for ((item, question), answer) in self.items.iter_mut().zip(questions).zip(answers) {
            item.chosen = answer.filter(|chosen| *chosen < item.options.len());
            item.answer = Some(question.answer);
            item.why = question.why.clone();
            let correct = item.chosen == Some(question.answer);
            item.correct = Some(correct);
            self.correct += usize::from(correct);
        }
        self.answered = true;
        Ok(self.correct)
    }

    fn log_answers(&self) -> Value {
        self.items
            .iter()
            .map(|item| json!({ "chosen": item.chosen, "answer": item.answer, "correct": item.correct }))
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StepState {
    pub id: String,
    pub title: String,
    /// Задание.
    pub text: String,
    pub theory: Option<String>,
    pub slides: Vec<Slide>,
    /// У какого места окна всплывает задание, когда урок идёт подсказками.
    pub anchor: Option<Anchor>,
    /// Мини-тест после задания.
    pub quiz: Option<QuizState>,
    pub status: StepStatus,
    /// Сколько раз на шаге нажимали «Проверить» и сколько из них с невыполненной жёсткой проверкой.
    pub attempts: u32,
    pub failures: u32,
    pub hints_total: usize,
    pub hints_shown: Vec<String>,
    /// На этом шаге смотрели решение преподавателя.
    pub solution: bool,
    /// Шаг зачтён: при переходе дальше все жёсткие проверки были выполнены.
    pub passed: bool,
    /// Шаг пропущен преподавателем.
    pub forced: bool,
    /// Сколько секунд провели на шаге.
    pub seconds: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Ready,
    Running,
    Finished,
}

/// Готовый файл ученика, как о нём знает экран и отчёт.
#[derive(Debug, Clone, PartialEq)]
pub struct ResultState {
    pub file: PathBuf,
    pub exists: bool,
    pub measure: Option<Measure>,
    /// Когда собран, миллисекунды от 1970 года.
    pub at_ms: i64,
    /// Проект менялся после того, как файл собран.
    pub stale: bool,
    pub error: Option<String>,
}

/// Что редактор показывает занятию.
#[derive(Clone, Copy)]
pub struct World<'a> {
    /// Сколько сейчас времени, миллисекунды от 1970 года.
    pub now_ms: i64,
    pub project: &'a Project,
    /// Файл открытого проекта.
    pub file: Option<&'a Path>,
    pub dirty: bool,
    /// Номер состояния проекта: меняется с каждой правкой.
    pub serial: u64,
    /// Номер открытого проекта: меняется, когда редактор открывает другой проект или новый.
    /// У каждого открытого проекта свой журнал.
    pub epoch: u64,
    /// Курсор, секунды.
    pub cursor: f64,
    /// Выделение времени на линейке: начало и конец, секунды.
    pub time_sel: Option<(f64, f64)>,
    pub playing: bool,
    /// Повтор включён.
    pub repeat: bool,
    pub journal: &'a [JournalEntry],
}

/// С чем занятие начинается.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setup {
    /// Имя ученика для отчёта.
    pub student: String,
    pub regime: Regime,
    /// Папка ученика для этого урока: сюда ложатся проект и готовые файлы.
    pub work_dir: PathBuf,
    /// Проект ученика. `None` — урок идёт в том проекте, который открыт.
    pub project_file: Option<PathBuf>,
    /// Зерно, по которому перемешаны варианты ответа в тестах: у каждого занятия своё, чтобы
    /// верный ответ не стоял на одном и том же месте. `None` — варианты стоят как в уроке.
    pub shuffle: Option<u64>,
}

/// Чем кончилось «Проверить».
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckReport {
    /// Жёсткие проверки шага выполнены.
    pub ok: bool,
    /// Одна строка для ученика.
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckStart {
    /// У шага есть проверки по готовому файлу: редактор собирает его сюда и зовёт `finish_check`.
    Render(PathBuf),
    /// Готовый файл не нужен: вердикты уже выставлены.
    Done(CheckReport),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hint {
    /// Подсказка из урока.
    Text(String),
    /// Подсказки кончились: файл теории из папки `theory`.
    Theory(String),
    /// Больше подсказать нечего.
    Nothing(String),
}

const STALE: &str = "после сборки готового файла проект менялся: нажми «Проверить» ещё раз";
const OTHER_PROJECT: &str =
    "в редакторе открыт другой проект: открой проект урока и нажми «Проверить» ещё раз";

/// «2 неудачных проверок», «1 неудачной проверки»: после стольких решение открывается.
pub fn failed_checks(count: u32) -> String {
    if count % 10 == 1 && count % 100 != 11 {
        format!("{count} неудачной проверки")
    } else {
        format!("{count} неудачных проверок")
    }
}

/// Отпечаток мира: пока он тот же, живые проверки пересчитывать незачем.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Mark {
    serial: u64,
    epoch: u64,
    journal: usize,
    cursor: u64,
    time_sel: Option<(u64, u64)>,
    playing: bool,
    dirty: bool,
    file: u64,
}

impl Mark {
    fn of(world: &World) -> Mark {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        world.file.hash(&mut hasher);
        Mark {
            serial: world.serial,
            epoch: world.epoch,
            journal: world.journal.len(),
            cursor: world.cursor.to_bits(),
            time_sel: world.time_sel.map(|(from, to)| (from.to_bits(), to.to_bits())),
            playing: world.playing,
            dirty: world.dirty,
            file: hasher.finish(),
        }
    }
}

/// Два пути ведут к одному файлу: косая черта и регистр букв не важны (Windows их не различает).
pub fn same_path(a: &Path, b: &Path) -> bool {
    let plain = |path: &Path| path.to_string_lossy().replace('\\', "/").to_lowercase();
    plain(a) == plain(b)
}

pub struct LessonSession {
    lesson: Lesson,
    student: String,
    regime: Regime,
    work_dir: PathBuf,
    project_file: Option<PathBuf>,

    phase: Phase,
    active: usize,
    steps: Vec<StepState>,
    checks: Vec<CheckState>,
    unchecked: Vec<Unchecked>,
    /// Место проверки урока в `checks`: по шагу и номеру проверки в нём. `None` — непосчитанная.
    slots: Vec<Vec<Option<usize>>>,
    quiz: Option<QuizState>,
    can_advance: bool,
    checking: bool,
    /// Открыт проект урока, а не чужой.
    project_active: bool,
    /// Проект урока уже видели: первое его появление возвращением не считается.
    saw_project: bool,
    last_message: String,
    started_ms: i64,
    finished_ms: i64,
    step_started_ms: i64,

    /// Задание активного шага уже перед учеником. В уроке подсказками объяснения шага всплывают
    /// раньше задания: пока оно не появилось, сделанное на шаге не копится.
    task_open: bool,
    // что накоплено за шаг — с той минуты, когда появилось его задание
    actions: BTreeSet<ActionDone>,
    seen: BTreeSet<Seen>,
    render: Option<RenderOutcome>,
    /// Из какого состояния проекта собран готовый файл: номер открытого проекта и номер правки.
    render_at: Option<(u64, u64)>,
    pending_at: (u64, u64),
    renders: u32,
    result: Option<ResultState>,
    /// Последний готовый файл за всё занятие: он идёт в отчёт, даже если шаг с ним уже позади.
    last_result: Option<ResultState>,

    reference: Option<Project>,
    reference_measure: Option<Measure>,
    material_measure: Option<Measure>,
    /// Решение преподавателя сейчас показано на ленте.
    solution_shown: bool,

    epoch: u64,
    /// Номер последней прочитанной записи журнала.
    journal_seen: u64,
    mark: Option<Mark>,
    events: Vec<Value>,
    flushed: usize,
}

impl LessonSession {
    pub fn new(lesson: Lesson, setup: Setup) -> LessonSession {
        let fill = |text: &str| {
            text.replace("{workDir}", &setup.work_dir.to_string_lossy())
                .replace("{student}", &setup.student)
        };
        let mut shuffle = setup.shuffle.map(Shuffle);
        let steps = lesson
            .steps
            .iter()
            .enumerate()
            .map(|(index, step)| StepState {
                id: step.id.clone(),
                title: fill(&step.title),
                text: fill(&step.text),
                theory: step.theory.clone(),
                slides: step
                    .slides
                    .iter()
                    .map(|slide| Slide {
                        image: slide.image.clone(),
                        text: fill(&slide.text),
                        anchor: slide.anchor,
                    })
                    .collect(),
                anchor: step.anchor,
                quiz: QuizState::new(&step.quiz, &mut shuffle),
                status: if index == 0 {
                    StepStatus::Active
                } else {
                    StepStatus::Pending
                },
                attempts: 0,
                failures: 0,
                hints_total: step.hints.len(),
                hints_shown: Vec::new(),
                solution: false,
                passed: false,
                forced: false,
                seconds: 0,
            })
            .collect();
        let mut checks = Vec::new();
        let mut unchecked = Vec::new();
        let mut slots = Vec::new();
        for step in &lesson.steps {
            let mut row = Vec::new();
            for check in &step.checks {
                if let Some(why) = check.unsupported() {
                    unchecked.push(Unchecked {
                        id: check.id.clone(),
                        step: step.id.clone(),
                        message: fill(&check.message),
                        why,
                    });
                    row.push(None);
                    continue;
                }
                row.push(Some(checks.len()));
                checks.push(CheckState {
                    id: check.id.clone(),
                    step: step.id.clone(),
                    kind: check.type_name(),
                    severity: check.severity,
                    message: fill(&check.message),
                    theory: check.theory.clone(),
                    when: check.when,
                    target: describe_target(check),
                    status: Status::Pending,
                    value: String::new(),
                    detail: String::new(),
                });
            }
            slots.push(row);
        }
        LessonSession {
            quiz: QuizState::new(&lesson.quiz, &mut shuffle),
            lesson,
            student: setup.student,
            regime: setup.regime,
            work_dir: setup.work_dir,
            project_file: setup.project_file,
            phase: Phase::Ready,
            active: 0,
            steps,
            checks,
            unchecked,
            slots,
            can_advance: false,
            checking: false,
            project_active: true,
            saw_project: false,
            last_message: String::new(),
            started_ms: 0,
            finished_ms: 0,
            step_started_ms: 0,
            task_open: true,
            actions: BTreeSet::new(),
            seen: BTreeSet::new(),
            render: None,
            render_at: None,
            pending_at: (0, 0),
            renders: 0,
            result: None,
            last_result: None,
            reference: None,
            reference_measure: None,
            material_measure: None,
            solution_shown: false,
            epoch: 0,
            journal_seen: 0,
            mark: None,
            events: Vec::new(),
            flushed: 0,
        }
    }

    // ------------------------------------------------------------ что видно снаружи

    pub fn lesson(&self) -> &Lesson {
        &self.lesson
    }

    pub fn student(&self) -> &str {
        &self.student
    }

    pub fn regime(&self) -> Regime {
        self.regime
    }

    pub fn work_dir(&self) -> &Path {
        &self.work_dir
    }

    pub fn project_file(&self) -> Option<&Path> {
        self.project_file.as_deref()
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// Номер активного шага, с нуля.
    pub fn active(&self) -> usize {
        self.active
    }

    pub fn steps(&self) -> &[StepState] {
        &self.steps
    }

    pub fn step(&self) -> &StepState {
        &self.steps[self.active]
    }

    /// Все проверки урока, которые редактор считает, по порядку шагов.
    pub fn checks(&self) -> &[CheckState] {
        &self.checks
    }

    pub fn checks_of<'a>(&'a self, step: &'a str) -> impl Iterator<Item = &'a CheckState> {
        self.checks.iter().filter(move |check| check.step == step)
    }

    pub fn unchecked(&self) -> &[Unchecked] {
        &self.unchecked
    }

    pub fn quiz(&self) -> Option<&QuizState> {
        self.quiz.as_ref()
    }

    pub fn can_advance(&self) -> bool {
        self.can_advance
    }

    /// Задание активного шага уже перед учеником: сделанное на шаге копится. В уроке подсказками
    /// у шага с объяснениями это так с вызова `open_task`, у остальных шагов — с начала шага.
    pub fn task_open(&self) -> bool {
        self.task_open
    }

    /// Идёт «Проверить»: редактор собирает готовый файл.
    pub fn checking(&self) -> bool {
        self.checking
    }

    /// Открыт проект урока. Пока открыт чужой, проверки не считаются.
    pub fn project_active(&self) -> bool {
        self.project_active
    }

    pub fn last_message(&self) -> &str {
        &self.last_message
    }

    /// Готовый файл этого шага.
    pub fn result(&self) -> Option<&ResultState> {
        self.result.as_ref()
    }

    /// Последний готовый файл за занятие.
    pub fn last_result(&self) -> Option<&ResultState> {
        self.last_result.as_ref()
    }

    pub fn started_ms(&self) -> i64 {
        self.started_ms
    }

    pub fn finished_ms(&self) -> i64 {
        self.finished_ms
    }

    pub fn reference(&self) -> Option<&Project> {
        self.reference.as_ref()
    }

    pub fn reference_measure(&self) -> Option<&Measure> {
        self.reference_measure.as_ref()
    }

    /// Решение преподавателя ученику есть что предложить: оно записано, и идёт не экзамен.
    /// Открывается оно не сразу, см. `can_show_solution`.
    pub fn solution_offered(&self) -> bool {
        self.phase == Phase::Running && self.regime != Regime::Exam && self.reference.is_some()
    }

    /// Ученик может посмотреть решение: на шаге набралось столько неудачных проверок, сколько
    /// просит урок.
    pub fn can_show_solution(&self) -> bool {
        self.solution_offered() && self.steps[self.active].failures >= self.lesson.solution_after
    }

    /// Решение преподавателя сейчас показано на ленте.
    pub fn solution_shown(&self) -> bool {
        self.solution_shown
    }

    /// Все события занятия по порядку: из них пишется лог.
    pub fn events(&self) -> &[Value] {
        &self.events
    }

    /// События, которых ещё не отдавали: редактор дописывает их в файл лога.
    pub fn take_events(&mut self) -> &[Value] {
        let from = self.flushed;
        self.flushed = self.events.len();
        &self.events[from..]
    }

    /// Решение преподавателя: записано до урока или прямо во время него.
    pub fn set_reference(&mut self, project: Option<Project>, measure: Option<Measure>) {
        self.reference = project;
        self.reference_measure = measure;
        self.solution_shown &= self.reference.is_some();
        self.mark = None;
    }

    /// Измерение записи урока: нужно проверкам «разница с записью».
    pub fn set_material_measure(&mut self, measure: Option<Measure>) {
        self.material_measure = measure;
        self.mark = None;
    }

    // ------------------------------------------------------------ внутреннее

    fn log(&mut self, world: &World, attempt: u32, kind: &str, extra: Value) {
        let mut line = Map::new();
        line.insert("t".into(), json!(stamp::iso(world.now_ms)));
        line.insert("type".into(), json!(kind));
        line.insert("pos".into(), json!((world.cursor * 1000.0).round() / 1000.0));
        line.insert("attempt".into(), json!(attempt));
        if let Value::Object(extra) = extra {
            line.extend(extra);
        }
        self.events.push(Value::Object(line));
    }

    fn context<'a>(&'a self, world: &World<'a>) -> Context<'a> {
        Context {
            project: world.project,
            file: world.file,
            dirty: world.dirty,
            cursor: world.cursor,
            time_sel: world.time_sel,
            reference: self.reference.as_ref(),
            reference_measure: self.reference_measure.as_ref(),
            material_measure: self.material_measure.as_ref(),
            render: self.render.as_ref(),
            actions: &self.actions,
            seen: &self.seen,
            work_dir: Some(&self.work_dir),
        }
    }

    fn is_mine(&self, world: &World) -> bool {
        match &self.project_file {
            None => true,
            Some(ours) => world.file.is_some_and(|open| same_path(open, ours)),
        }
    }

    /// Шаг начинается с объяснений, а его задание появляется после них: так идёт урок
    /// подсказками. В уроке с панелью задание видно с начала шага, рядом с объяснением.
    fn explains_first(&self, step: usize) -> bool {
        self.lesson.view == View::Tour && !self.lesson.steps[step].slides.is_empty()
    }

    fn running(&self) -> Result<(), String> {
        if self.phase == Phase::Running {
            Ok(())
        } else {
            Err("урок не идёт".into())
        }
    }

    /// Вердикты проверок активного шага: место в `checks` и что вышло. Проверка с полем `after`
    /// ждёт названную в нём: пока та не выполнена, эта не выполнена тоже, что бы ни было в проекте.
    fn verdicts_of_step(&self, world: &World, live_only: bool) -> Vec<(usize, Verdict)> {
        let ctx = self.context(world);
        // что вышло у проверок шага, стоящих выше: место в `checks` и выполнена ли
        let mut above: Vec<(&str, usize, bool)> = Vec::new();
        let mut verdicts = Vec::new();
        for (check, slot) in self.lesson.steps[self.active]
            .checks
            .iter()
            .zip(&self.slots[self.active])
        {
            let Some(slot) = *slot else {
                continue;
            };
            if live_only && check.when != When::Live {
                continue;
            }
            // проверку, которую редактор не считает, не ждут: иначе шаг было бы не пройти
            let waits_for = check.after.as_deref().and_then(|first| {
                above
                    .iter()
                    .find(|(id, _, ok)| *id == first && !ok)
                    .map(|(_, slot, _)| *slot)
            });
            let verdict = match waits_for {
                Some(first) => Verdict {
                    ok: Some(false),
                    value: "пока нет".into(),
                    detail: format!("сначала — «{}»", self.checks[first].message),
                },
                None => evaluate(check, &ctx),
            };
            above.push((&check.id, slot, verdict.ok == Some(true)));
            verdicts.push((slot, verdict));
        }
        verdicts
    }

    /// Живые проверки активного шага: до первого «Проверить» невыполненная ждёт, после —
    /// ошибка или замечание.
    fn evaluate_live(&mut self, world: &World) {
        let attempted = self.steps[self.active].attempts > 0;
        for (slot, verdict) in self.verdicts_of_step(world, true) {
            let check = &mut self.checks[slot];
            check.status = match verdict.ok {
                None => Status::Pending,
                Some(true) => Status::Ok,
                Some(false) if !attempted => Status::Watching,
                Some(false) if check.severity == Severity::Soft => Status::Warn,
                Some(false) => Status::Fail,
            };
            check.value = verdict.value;
            check.detail = verdict.detail;
        }
        self.update_flags();
    }

    fn hard_ok(&self) -> bool {
        let step = &self.steps[self.active].id;
        self.checks
            .iter()
            .filter(|check| check.step == *step && check.severity == Severity::Hard)
            .all(|check| check.status == Status::Ok)
    }

    fn update_flags(&mut self) {
        self.can_advance = self.phase == Phase::Running && (self.regime != Regime::Learn || self.hard_ok());
    }

    // ------------------------------------------------------------ ход занятия

    /// Начать занятие. Проект ученика к этому времени открыт.
    pub fn start(&mut self, world: &World) {
        if self.phase != Phase::Ready {
            return;
        }
        self.phase = Phase::Running;
        self.started_ms = world.now_ms;
        self.step_started_ms = world.now_ms;
        self.task_open = !self.explains_first(0);
        // всё, что уже есть в журнале, сделал редактор, когда собирал проект, а не ученик
        self.epoch = world.epoch;
        self.journal_seen = world.journal.last().map_or(0, |entry| entry.seq);
        self.project_active = self.is_mine(world);
        self.log(
            world,
            1,
            "session_start",
            json!({
                "student": self.student,
                "lesson": self.lesson.id,
                "mode": "editor",
                "regime": self.regime.name(),
                "project": self.project_file.as_ref().map(|path| path.to_string_lossy()),
                "reference": self.reference.is_some(),
            }),
        );
        self.log(world, 1, "step_start", json!({ "step": self.steps[0].id }));
        self.observe(world);
    }

    /// Посмотреть на мир: что ученик сделал, не устарел ли готовый файл, как дела у живых
    /// проверок. Редактор зовёт это на каждом кадре; `true` — на экране есть что обновить.
    pub fn observe(&mut self, world: &World) -> bool {
        if self.phase != Phase::Running {
            return false;
        }
        if !self.is_mine(world) {
            if !self.project_active {
                return false;
            }
            self.project_active = false;
            self.mark = None;
            let file = world.file.map(|path| path.to_string_lossy().into_owned());
            self.log(world, 1, "project_switch", json!({ "file": file }));
            return true;
        }
        let mut changed = false;
        if !self.project_active {
            self.project_active = true;
            if self.saw_project {
                self.log(world, 1, "project_back", json!({}));
            }
            changed = true;
        }
        self.saw_project = true;

        // журнал: какие действия ученик сделал с прошлого раза
        if world.epoch != self.epoch {
            self.epoch = world.epoch;
            self.journal_seen = 0;
        }
        let step = self.steps[self.active].id.clone();
        let attempts = self.steps[self.active].attempts;
        let (before_actions, before_seen) = (self.actions.len(), self.seen.len());
        // записи журнала идут по порядку номеров: новые лежат в хвосте
        let fresh = world
            .journal
            .partition_point(|entry| entry.seq <= self.journal_seen);
        for entry in &world.journal[fresh..] {
            let done = match &entry.event {
                JournalEvent::Do {
                    code,
                    action,
                    error: None,
                } => Some((code.clone(), action.label())),
                JournalEvent::Undo { .. } => Some(("undo".to_string(), "Отменить")),
                JournalEvent::Redo { .. } => Some(("redo".to_string(), "Вернуть")),
                JournalEvent::Note { code } => {
                    if self.task_open {
                        match code.as_str() {
                            "play" => self.seen.insert(Seen::Playing),
                            "cursor" | "seek" => self.seen.insert(Seen::CursorMoved),
                            "repeat" => self.seen.insert(Seen::Repeat),
                            _ => false,
                        };
                    }
                    None
                }
                // действие не выполнилось: проект не менялся
                JournalEvent::Do { error: Some(_), .. } => None,
            };
            if let Some((code, label)) = done {
                // в лог действие идёт всегда, а шагу засчитывается, только когда задание уже показано
                self.log(
                    world,
                    attempts,
                    "action",
                    json!({ "step": step, "action": label, "code": code, "serial": world.serial }),
                );
                if self.task_open {
                    self.actions.insert(ActionDone {
                        code,
                        label: label.to_string(),
                    });
                }
            }
            self.journal_seen = entry.seq;
        }
        if self.task_open {
            self.notice(world);
        }
        changed |= self.actions.len() != before_actions || self.seen.len() != before_seen;

        // проект менялся после готового файла: его проверки ждут новой кнопки «Проверить»
        if let (Some(result), Some(built_at)) = (&mut self.result, self.render_at) {
            if !result.stale && (world.epoch, world.serial) != built_at && !self.checking {
                result.stale = true;
                if let Some(last) = &mut self.last_result {
                    last.stale = true;
                }
                for check in self.checks.iter_mut().filter(|check| check.step == step) {
                    let decided = matches!(check.status, Status::Ok | Status::Fail | Status::Warn);
                    if check.when == When::Check && decided {
                        check.status = Status::Pending;
                        check.detail = STALE.into();
                    }
                }
                changed = true;
            }
        }

        let mark = Mark::of(world);
        if !changed && self.mark == Some(mark) {
            return false;
        }
        self.mark = Some(mark);
        self.evaluate_live(world);
        true
    }

    /// Что видно прямо сейчас: кнопки горят, ручки сдвинуты, звук идёт, время выделено. То, что
    /// осталось включённым к появлению задания, тоже считается: оно включено и при нём.
    fn notice(&mut self, world: &World) {
        if world.playing {
            self.seen.insert(Seen::Playing);
        }
        if world.time_sel.is_some_and(|(from, to)| to > from) {
            self.seen.insert(Seen::TimeSel);
        }
        if world.repeat {
            self.seen.insert(Seen::Repeat);
        }
        for track in &world.project.tracks {
            if track.mute {
                self.seen.insert(Seen::Mute(track.id));
            }
            if track.solo {
                self.seen.insert(Seen::Solo(track.id));
            }
            if track.pan.abs() > 0.05 {
                self.seen.insert(Seen::Pan(track.id));
            }
            if track.gain_db.abs() > 0.5 {
                self.seen.insert(Seen::Vol(track.id));
            }
        }
        if world.project.master.mute {
            self.seen.insert(Seen::MasterMute);
        }
        if world.project.master.gain_db.abs() > 0.5 {
            self.seen.insert(Seen::MasterVol);
        }
    }

    /// Задание активного шага появилось перед учеником. В уроке подсказками объяснения шага
    /// всплывают раньше задания, а окно под ними работает: ученик пробует кнопки, пока читает.
    /// Заданию это не засчитывается — счёт сделанного на шаге начинается отсюда. Экран зовёт это,
    /// когда показывает задание; второй раз на том же шаге вызов ничего не меняет, и «объяснение
    /// ещё раз» счёт не сбрасывает.
    pub fn open_task(&mut self, world: &World) {
        if self.phase != Phase::Running || self.task_open {
            return;
        }
        // всё, что есть в журнале к этой минуте, сделано за объяснениями
        self.observe(world);
        self.task_open = true;
        let (attempts, step) = (
            self.steps[self.active].attempts,
            self.steps[self.active].id.clone(),
        );
        self.log(world, attempts, "task_start", json!({ "step": step }));
        self.mark = None;
        self.observe(world);
    }

    /// «Проверить». Если шагу нужен готовый файл, возвращает, куда его собрать; тогда занятие
    /// ждёт `finish_check` или `cancel_check`.
    pub fn begin_check(&mut self, world: &World) -> Result<CheckStart, String> {
        self.running()?;
        if self.checking {
            return Err("проверка уже идёт".into());
        }
        self.observe(world);
        if !self.project_active {
            return Err(OTHER_PROJECT.into());
        }
        self.steps[self.active].attempts += 1;
        self.last_message.clear();
        let needs_render = self.lesson.steps[self.active]
            .checks
            .iter()
            .zip(&self.slots[self.active])
            .any(|(check, slot)| check.when == When::Check && slot.is_some());
        if !needs_render {
            return Ok(CheckStart::Done(self.verdicts(world, false)));
        }
        self.renders += 1;
        let name = format!("{}_попытка-{}.wav", self.lesson.id, self.renders);
        self.checking = true;
        self.pending_at = (world.epoch, world.serial);
        let (attempts, step) = (
            self.steps[self.active].attempts,
            self.steps[self.active].id.clone(),
        );
        self.log(
            world,
            attempts,
            "render_start",
            json!({ "step": step, "name": name }),
        );
        Ok(CheckStart::Render(self.work_dir.join(name)))
    }

    /// Готовый файл собран (или не получился): выставить вердикты.
    pub fn finish_check(
        &mut self,
        world: &World,
        outcome: RenderOutcome,
        took_ms: u64,
    ) -> Result<CheckReport, String> {
        self.running()?;
        if !self.checking {
            return Err("готовый файл никто не ждал: сначала «Проверить»".into());
        }
        if !self.is_mine(world) {
            // пока файл собирался, открыли другой проект: считать проверки не по чему
            self.cancel_check(world);
            return Err(OTHER_PROJECT.into());
        }
        self.checking = false;
        let result = ResultState {
            file: outcome.path.clone(),
            exists: outcome.exists,
            measure: outcome.measure.clone(),
            at_ms: world.now_ms,
            stale: false,
            error: outcome.error.clone(),
        };
        let (attempts, step) = (
            self.steps[self.active].attempts,
            self.steps[self.active].id.clone(),
        );
        self.log(
            world,
            attempts,
            "render_done",
            json!({
                "step": step,
                "file": outcome.path.to_string_lossy(),
                "exists": outcome.exists,
                "ms": took_ms,
                "measure": outcome.measure.as_ref().map(measure_summary),
                "error": outcome.error,
            }),
        );
        self.last_result = Some(result.clone());
        self.result = Some(result);
        self.render = Some(outcome);
        self.render_at = Some(self.pending_at);
        Ok(self.verdicts(world, true))
    }

    /// Сборку готового файла отменили: эта попытка не считается.
    pub fn cancel_check(&mut self, world: &World) {
        if !self.checking {
            return;
        }
        self.checking = false;
        self.renders = self.renders.saturating_sub(1);
        let step = &mut self.steps[self.active];
        step.attempts = step.attempts.saturating_sub(1);
        let (attempts, step) = (step.attempts, step.id.clone());
        self.log(world, attempts, "render_cancelled", json!({ "step": step }));
        self.mark = None;
    }

    /// Все проверки шага против нынешнего мира; счёт неудач и строка для ученика.
    fn verdicts(&mut self, world: &World, rendered: bool) -> CheckReport {
        let (attempts, step) = (
            self.steps[self.active].attempts,
            self.steps[self.active].id.clone(),
        );
        let verdicts = self.verdicts_of_step(world, false);
        let total = verdicts.len();
        let (mut hard_fail, mut soft_fail, mut unknown) = (0, 0, 0);
        // что сказать ученику первым: невыполненная жёсткая проверка важнее замечания
        let mut first_failed: Option<(Severity, String)> = None;
        for (slot, verdict) in verdicts {
            let check = &mut self.checks[slot];
            check.value = verdict.value;
            check.detail = verdict.detail;
            check.status = match verdict.ok {
                None => {
                    unknown += 1;
                    Status::Pending
                }
                Some(true) => Status::Ok,
                Some(false) => {
                    let hard_after_soft =
                        check.severity == Severity::Hard && matches!(first_failed, Some((Severity::Soft, _)));
                    if first_failed.is_none() || hard_after_soft {
                        first_failed = Some((check.severity, format!("{}: {}", check.message, check.value)));
                    }
                    if check.severity == Severity::Soft {
                        soft_fail += 1;
                        Status::Warn
                    } else {
                        hard_fail += 1;
                        Status::Fail
                    }
                }
            };
            let line = json!({
                "step": step,
                "check": check.id,
                "status": check.status.name(),
                "value": check.value,
                "detail": check.detail,
                "severity": check.severity.name(),
            });
            self.log(world, attempts, "check", line);
        }
        if hard_fail > 0 {
            self.steps[self.active].failures += 1;
        }
        self.update_flags();
        let done = total - hard_fail - soft_fail - unknown;
        let message = if hard_fail > 0 {
            let more = match hard_fail + soft_fail {
                0 | 1 => String::new(),
                n => format!(" (и ещё {})", n - 1),
            };
            let first = first_failed.map(|(_, text)| text).unwrap_or_default();
            format!("Пока не всё: выполнено {done} из {total}. {first}{more}")
        } else if soft_fail > 0 {
            format!("Шаг выполнен, есть замечания ({soft_fail}): можно идти дальше или поправить.")
        } else if unknown > 0 {
            format!("Выполнено {done} из {total}; {unknown} проверить нельзя: смотри подробности.")
        } else if total > 0 {
            "Всё выполнено. Жми «Дальше».".to_string()
        } else {
            "На этом шаге нечего проверять. Жми «Дальше».".to_string()
        };
        self.last_message = message.clone();
        let failures = self.steps[self.active].failures;
        self.log(
            world,
            attempts,
            "check_done",
            json!({
                "step": step,
                "hardFail": hard_fail,
                "softFail": soft_fail,
                "unknown": unknown,
                "failures": failures,
                "rendered": rendered,
            }),
        );
        self.mark = None;
        CheckReport {
            ok: hard_fail == 0,
            message,
        }
    }

    /// Следующая подсказка шага: сначала по списку урока, потом теория невыполненной проверки.
    pub fn hint(&mut self, world: &World) -> Result<Hint, String> {
        self.running()?;
        if self.regime == Regime::Exam {
            return Err("на экзамене подсказок нет: думай сам, разбор будет в отчёте".into());
        }
        let step = &self.lesson.steps[self.active];
        let shown = self.steps[self.active].hints_shown.len();
        let hint = if let Some(text) = step.hints.get(shown) {
            let text = text
                .replace("{workDir}", &self.work_dir.to_string_lossy())
                .replace("{student}", &self.student);
            self.steps[self.active].hints_shown.push(text.clone());
            Hint::Text(text)
        } else {
            let failing = self
                .checks
                .iter()
                .filter(|check| check.step == step.id)
                .filter(|check| matches!(check.status, Status::Fail | Status::Warn | Status::Watching))
                .find_map(|check| check.theory.clone());
            match failing.or_else(|| step.theory.clone()) {
                Some(file) => Hint::Theory(file),
                None if self.can_show_solution() => Hint::Nothing(
                    "Подсказок больше нет. Можно посмотреть решение преподавателя: кнопка «Показать решение»."
                        .into(),
                ),
                None => Hint::Nothing(
                    "Подсказок больше нет. Нажми «Проверить»: невыполненные строки скажут, что именно не так."
                        .into(),
                ),
            }
        };
        let (kind, theory) = match &hint {
            Hint::Text(_) => ("hint", None),
            Hint::Theory(file) => ("theory", Some(file.clone())),
            Hint::Nothing(_) => ("none", None),
        };
        let state = &self.steps[self.active];
        let (attempts, id, index) = (state.attempts, state.id.clone(), state.hints_shown.len());
        self.log(
            world,
            attempts,
            "hint",
            json!({ "step": id, "kind": kind, "index": index, "theory": theory }),
        );
        Ok(hint)
    }

    /// «Показать решение»: решение преподавателя появляется на ленте. `force` — его показывает
    /// преподаватель: не дожидаясь неудачных проверок и на экзамене тоже.
    pub fn show_solution(&mut self, world: &World, force: bool) -> Result<(), String> {
        self.running()?;
        if self.reference.is_none() {
            return Err("решение преподавателя для этого урока ещё не записано".into());
        }
        if !force {
            if self.regime == Regime::Exam {
                return Err("на экзамене решение не показывается".into());
            }
            let (failures, after) = (self.steps[self.active].failures, self.lesson.solution_after);
            if failures < after {
                return Err(format!(
                    "решение откроется после {} шага, пока неудачных {failures}",
                    failed_checks(after)
                ));
            }
        }
        if !self.solution_shown {
            self.solution_shown = true;
            let step = &mut self.steps[self.active];
            step.solution = true;
            let (attempts, id) = (step.attempts, step.id.clone());
            self.log(
                world,
                attempts,
                "solution",
                json!({ "step": id, "forced": force }),
            );
        }
        Ok(())
    }

    /// Убрать решение преподавателя с ленты.
    pub fn hide_solution(&mut self) {
        self.solution_shown = false;
    }

    /// «Дальше». `force` — преподаватель пропускает шаг, не глядя на проверки и мини-тест.
    pub fn next(&mut self, world: &World, force: bool) -> Result<(), String> {
        self.running()?;
        if self.checking {
            return Err("идёт проверка: дождись её конца".into());
        }
        self.observe(world);
        if !self.can_advance && !force {
            return Err("в режиме «Обучение» дальше можно, когда жёсткие проверки шага выполнены".into());
        }
        let quiz_waits = self.steps[self.active]
            .quiz
            .as_ref()
            .is_some_and(|quiz| !quiz.answered);
        if quiz_waits && !force {
            return Err("сначала мини-тест шага: ответь на вопросы, потом «Дальше»".into());
        }
        self.finalize_step(world, force, false);
        if self.active + 1 >= self.steps.len() {
            self.finish(world, "все шаги пройдены");
            return Ok(());
        }
        self.active += 1;
        self.steps[self.active].status = StepStatus::Active;
        self.task_open = !self.explains_first(self.active);
        self.actions.clear();
        self.seen.clear();
        self.render = None;
        self.render_at = None;
        self.result = None;
        self.last_message.clear();
        // решение показывали к прошлому шагу: к новому его просят заново
        self.solution_shown = false;
        self.step_started_ms = world.now_ms;
        let step = self.steps[self.active].id.clone();
        self.log(world, 1, "step_start", json!({ "step": step }));
        self.mark = None;
        self.observe(world);
        Ok(())
    }

    /// Закрыть шаг: нерешённое становится ошибкой (жёсткое) или замечанием (мягкое); брошенный
    /// шаг — пропущенным.
    fn finalize_step(&mut self, world: &World, force: bool, abandoned: bool) {
        let id = self.steps[self.active].id.clone();
        for check in self.checks.iter_mut().filter(|check| check.step == id) {
            if check.status == Status::Ok {
                continue;
            }
            if abandoned {
                check.status = Status::Skipped;
                if check.detail.is_empty() {
                    check.detail = "урок закончен раньше".into();
                }
                continue;
            }
            if matches!(check.status, Status::Watching | Status::Pending) {
                check.status = if check.severity == Severity::Soft {
                    Status::Warn
                } else {
                    Status::Fail
                };
            }
            if check.status == Status::Fail && force {
                let gap = if check.detail.is_empty() { "" } else { " · " };
                check.detail = format!("{}{gap}шаг пропущен преподавателем", check.detail);
            }
        }
        let passed = !abandoned && self.hard_ok();
        let seconds = ((world.now_ms - self.step_started_ms).max(0) as f64 / 1000.0).round() as u64;
        let step = &mut self.steps[self.active];
        step.seconds = seconds;
        step.passed = passed;
        step.forced = force && !passed;
        step.status = StepStatus::Done;
        let line = json!({
            "step": id,
            "passed": step.passed,
            "forced": step.forced,
            "abandoned": abandoned,
            "seconds": step.seconds,
            "failures": step.failures,
            "hints": step.hints_shown.len(),
        });
        let attempts = step.attempts;
        self.log(world, attempts, "step_end", line);
    }

    /// Закончить занятие: после последнего шага или раньше, когда урок закрывают.
    pub fn finish(&mut self, world: &World, reason: &str) {
        if self.phase != Phase::Running {
            return;
        }
        if self.checking {
            self.cancel_check(world);
        }
        self.observe(world);
        if self.steps[self.active].status == StepStatus::Active {
            // шаг брошен, если его не довели до «можно дальше», а без остановок — если его и не проверяли
            let abandoned = match self.regime {
                Regime::Learn => !self.can_advance,
                _ => self.steps[self.active].attempts == 0,
            };
            self.finalize_step(world, false, abandoned);
        }
        for step in self
            .steps
            .iter_mut()
            .filter(|step| step.status == StepStatus::Pending)
        {
            step.status = StepStatus::Done;
            for check in self.checks.iter_mut().filter(|check| check.step == step.id) {
                check.status = Status::Skipped;
                check.detail = "до шага не дошли".into();
            }
        }
        self.phase = Phase::Finished;
        self.can_advance = false;
        self.solution_shown = false;
        self.finished_ms = world.now_ms;
        self.log(world, 1, "session_end", json!({ "reason": reason }));
    }

    /// Ответы на мини-тест активного шага: номер варианта на каждый вопрос, `None` — без ответа.
    pub fn answer_step_quiz(
        &mut self,
        world: &World,
        answers: &[Option<usize>],
    ) -> Result<&QuizState, String> {
        self.running()?;
        let questions = &self.lesson.steps[self.active].quiz;
        let step = &mut self.steps[self.active];
        let Some(quiz) = &mut step.quiz else {
            return Err("у этого шага нет мини-теста".into());
        };
        if quiz.answered {
            return Err("на мини-тест этого шага уже отвечали".into());
        }
        let correct = quiz.grade(questions, answers)?;
        let line = json!({ "step": step.id, "correct": correct, "total": quiz.total(), "answers": quiz.log_answers() });
        self.log(world, 1, "quiz", line);
        Ok(self.steps[self.active]
            .quiz
            .as_ref()
            .expect("мини-тест только что проверен"))
    }

    /// Ответы на тест после последнего шага.
    pub fn answer_quiz(&mut self, world: &World, answers: &[Option<usize>]) -> Result<&QuizState, String> {
        let Some(quiz) = &mut self.quiz else {
            return Err("в этом уроке теста нет".into());
        };
        if self.phase != Phase::Finished {
            return Err("тест идёт после последнего шага".into());
        }
        if quiz.answered {
            return Err("на тест уже отвечали".into());
        }
        let correct = quiz.grade(&self.lesson.quiz, answers)?;
        let line = json!({ "correct": correct, "total": quiz.total(), "answers": quiz.log_answers() });
        self.log(world, 1, "quiz", line);
        Ok(self.quiz.as_ref().expect("тест только что проверен"))
    }
}

/// Имя папки или файла из имени ученика: без знаков, которых не терпит Windows.
///
/// Правило то же, что у приложения MixPilot для папок учеников: подряд идущие запретные и
/// управляющие знаки дают один `_`, подряд идущие пробелы — один пробел, точки и пробелы по краям
/// отбрасываются (Windows отбрасывает их сама, а имя из одних точек увело бы из папки учеников),
/// от имени остаётся не больше 60 знаков. Имена устройств Windows (CON, NUL, COM1…) папкой быть
/// не могут и получают `_` в начале. Пустое имя — «ученик».
pub fn safe_name(name: &str) -> String {
    let mut out = String::new();
    let (mut last_forbidden, mut last_space) = (false, false);
    for c in name.chars() {
        let forbidden = "\\/:*?\"<>|".contains(c) || c < ' ';
        let space = !forbidden && c.is_whitespace();
        if forbidden {
            if !last_forbidden {
                out.push('_');
            }
        } else if space {
            if !last_space {
                out.push(' ');
            }
        } else {
            out.push(c);
        }
        (last_forbidden, last_space) = (forbidden, space);
    }
    let edge = [' ', '.'];
    let short: String = out.trim_matches(edge).chars().take(60).collect();
    let short = short.trim_end_matches(edge);
    let lower = short.to_lowercase();
    let numbered = |prefix: &str| {
        lower
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.len() == 1 && rest.as_bytes()[0].is_ascii_digit())
    };
    if short.is_empty() {
        "ученик".into()
    } else if matches!(lower.as_str(), "con" | "prn" | "aux" | "nul") || numbered("com") || numbered("lpt") {
        format!("_{short}")
    } else {
        short.into()
    }
}

/// Где лежат файлы занятия.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Places {
    /// Папка ученика: `students/<имя>`.
    pub student_dir: PathBuf,
    /// Общее начало имён лога, отчёта и сводки: `2026-11-28T19-05_edit-trim-01_editor`.
    pub base: String,
    /// Папка этого урока у ученика: `students/<имя>/edit-trim-01_2026-11-28T19-05`.
    pub work_dir: PathBuf,
}

impl Places {
    /// `folder` — имя папки ученика, `stamp` — метка времени начала (`stamp::file_stamp`).
    pub fn new(students_dir: &Path, folder: &str, lesson_id: &str, stamp: &str) -> Places {
        let student_dir = students_dir.join(safe_name(folder));
        Places {
            work_dir: student_dir.join(format!("{lesson_id}_{stamp}")),
            base: format!("{stamp}_{lesson_id}_editor"),
            student_dir,
        }
    }

    pub fn log(&self) -> PathBuf {
        self.student_dir.join(format!("{}.jsonl", self.base))
    }

    pub fn report(&self) -> PathBuf {
        self.student_dir.join(format!("{}.html", self.base))
    }

    pub fn summary(&self) -> PathBuf {
        self.student_dir.join(format!("{}.summary.json", self.base))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_made_safe_for_files() {
        assert_eq!(safe_name("  Анна   Петрова "), "Анна Петрова");
        assert_eq!(safe_name("a/b\\c:d*e?f\"g<h>i|j"), "a_b_c_d_e_f_g_h_i_j");
        assert_eq!(safe_name("кто??? <я>"), "кто_ _я_");
        assert_eq!(safe_name(""), "ученик");
        assert_eq!(safe_name("   "), "ученик");
        assert_eq!(safe_name(&"я".repeat(80)).chars().count(), 60);
        // точки и пробелы в конце Windows отбрасывает сама; «..» не должно увести из папки учеников
        assert_eq!(safe_name(".."), "ученик");
        assert_eq!(safe_name("Иван П."), "Иван П");
        assert_eq!(
            safe_name(&format!("{} хвост", "я".repeat(59))).chars().count(),
            59
        );
        // уже безопасное имя не меняется: папка из учётной записи приходит готовой
        assert_eq!(safe_name("кто_ _я_"), "кто_ _я_");
        // управляющие знаки — как запретные; точки и пробелы в начале тоже лишние
        assert_eq!(safe_name("Анна\tПетрова\n"), "Анна_Петрова_");
        assert_eq!(safe_name(" .. Анна"), "Анна");
        // имена устройств Windows папкой быть не могут
        assert_eq!(safe_name("NUL"), "_NUL");
        assert_eq!(safe_name("com7"), "_com7");
        assert_eq!(safe_name("com"), "com");
        assert_eq!(safe_name("com12"), "com12");
        assert_eq!(safe_name("Конь"), "Конь");
    }

    #[test]
    fn files_of_a_lesson_are_named_by_time_and_lesson() {
        let places = Places::new(
            Path::new("/data/students"),
            "Анна Петрова",
            "edit-trim-01",
            "2026-11-28T19-05",
        );
        assert_eq!(places.student_dir, Path::new("/data/students/Анна Петрова"));
        assert_eq!(
            places.work_dir,
            Path::new("/data/students/Анна Петрова/edit-trim-01_2026-11-28T19-05")
        );
        assert_eq!(places.base, "2026-11-28T19-05_edit-trim-01_editor");
        assert_eq!(
            places.log(),
            Path::new("/data/students/Анна Петрова/2026-11-28T19-05_edit-trim-01_editor.jsonl")
        );
        assert!(places.report().to_string_lossy().ends_with("_editor.html"));
        assert!(places
            .summary()
            .to_string_lossy()
            .ends_with("_editor.summary.json"));
    }

    #[test]
    fn paths_are_compared_the_windows_way() {
        assert!(same_path(
            Path::new(r"C:\Курс\Урок.mixproj"),
            Path::new("c:/курс/урок.MIXPROJ")
        ));
        assert!(!same_path(Path::new("/a/b.mixproj"), Path::new("/a/c.mixproj")));
        assert_eq!(Regime::parse("exam"), Some(Regime::Exam));
        assert_eq!(Regime::parse("Экзамен"), None);
    }
}
