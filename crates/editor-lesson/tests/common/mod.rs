//! Общее для тестов уроков: выдуманный урок и диск, которого нет.
//!
//! Уроки курса лежат у автора и в открытый код не попадают: тесты идут на выдуманном уроке,
//! в котором есть проверка каждого вида.

#![allow(dead_code)]

use mixpilot_editor_audio::Measure;
use mixpilot_editor_core::{Action, ItemId, Outcome, Project, Session, Time, TrackId};
use mixpilot_editor_lesson::checks::{ActionDone, Context, RenderOutcome, Seen, Verdict};
use mixpilot_editor_lesson::lesson::{AudioFormat, Check, Disk, Lesson};
use mixpilot_editor_lesson::session::{
    CheckReport, CheckStart, Hint, LessonSession, QuizState, Regime, Setup, World,
};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Диск для чтения урока: есть всё, кроме названного в `missing`.
pub struct FakeDisk {
    pub missing: Vec<PathBuf>,
    pub format: Result<AudioFormat, String>,
}

impl Default for FakeDisk {
    fn default() -> FakeDisk {
        FakeDisk {
            // шаблона редактора у выдуманного урока нет: проект ученика собирается из записи
            missing: vec![lesson_dir().join("template.mixproj")],
            format: Ok(AudioFormat {
                sample_rate: 48_000,
                channels: 2,
                bits: 24,
            }),
        }
    }
}

impl Disk for FakeDisk {
    fn exists(&self, path: &Path) -> bool {
        !self.missing.iter().any(|missing| missing == path)
    }

    fn audio_format(&self, _path: &Path) -> Result<AudioFormat, String> {
        self.format.clone()
    }
}

pub fn lesson_dir() -> PathBuf {
    PathBuf::from("/lessons/probe-cut-01")
}

/// Урок целиком.
pub fn lesson() -> Lesson {
    parse(LESSON).expect("выдуманный урок читается")
}

pub fn parse(text: &str) -> Result<Lesson, String> {
    Lesson::parse(&lesson_dir(), text, &FakeDisk::default()).map_err(|e| e.0)
}

/// Урок с одной заменой в тексте: место замены обязано найтись, иначе тест проверял бы не то.
pub fn changed(from: &str, to: &str) -> String {
    assert!(LESSON.contains(from), "в выдуманном уроке нет строки {from:?}");
    LESSON.replacen(from, to, 1)
}

pub const LESSON: &str = r#"version: 2
kind: editor
id: probe-cut-01
title: Пробный монтаж
description: Выдуманный урок для автотестов редактора.
module: Проба
order: 9.1
material: ../media/talk.wav
template: template.mixproj
screencast: screen.mp4
solutionAfter: 3
ribbon: false
render:
  format: wav
  bounds: project
  target: { lufs: -16, truePeak: -1.0 }
steps:
  - id: listen
    title: Послушай запись {material.name}
    text: |
      Запись **{material.name}**: {material.srate} Гц, каналов: {material.channels}, {material.bits} бит.

      1. Нажми пробел.
      2. Дослушай до конца.

      ![Запись на ленте](img/wave.png)
    theory: basics.md
    screencast: { from: 0, to: 42.5 }
    hints:
      - Пробел включает воспроизведение.
      - Щёлкни по линейке, чтобы переставить курсор.
    slides:
      - image: img/wave.png
        text: Так запись выглядит на ленте.
      - text: А это подпись без картинки.
    checks:
      - type: seen
        what: playing
        severity: soft
        message: Запись прослушана
      - id: one-item
        type: item
        track: 1
        prop: count
        equals: 1
        message: На дорожке один элемент
        theory: basics.md
    quiz:
      - q: Чем включается воспроизведение?
        options: [Пробелом, Клавишей M]
        answer: 0
        why: Пробел включает и останавливает воспроизведение.
        theory: basics.md
  - id: cut
    title: Убери лишнее
    text: Отрежь тишину в начале и поставь маркеры.
    checks:
      - id: src-start
        type: item
        track: Речь
        item: first
        prop: srcStart
        near: ref
        tolerance: 0.25
        message: Начало подрезано там же, где у преподавателя
      - type: item
        track: 1
        item: 2
        prop: name
        matches: 'talk\.wav$'
        severity: soft
        message: Второй элемент из записи урока
      - type: gap
        track: 1
        max: 0.05
        message: Между элементами нет дыр
      - type: overlap
        track: 1
        max: 0
        message: Элементы не наложены
      - type: marker
        name: начало
        message: Есть маркер «начало»
      - type: marker
        name: начало
        prop: pos
        near: 1.5
        tolerance: 0.5
        severity: soft
        message: Маркер «начало» стоит у первой фразы
      - type: marker
        max: 4
        message: Маркеров не больше четырёх
      - type: region
        name: вступление
        prop: length
        min: 2
        message: Регион «вступление» не короче двух секунд
      - type: track
        prop: count
        equals: 1
        message: В проекте одна дорожка
      - type: track
        track: 1
        prop: mute
        equals: false
        message: Дорожка не заглушена
      - type: project
        prop: srate
        equals: material
        message: Частота проекта как у записи
      - type: project
        prop: saved
        equals: true
        message: Проект сохранён
      - type: action
        name: [Разрезать, split]
        message: Сделан разрез
      - type: action
        name: Удалить
        used: false
        message: Ничего не удалено клавишей Delete
      - type: seen
        what: mute
        track: 1
        message: Кнопка M нажималась
      - type: relative
        a: { track: 1 }
        b: { track: 2, prop: pan }
        min: -3
        max: 3
        severity: soft
        message: Дорожки звучат вровень
      - type: source
        track: 1
        message: Вырезанное преподавателем не звучит
      - type: source
        track: 1
        prop: kept
        intervals: [[1.5, 10], [12, 20.5]]
        file: talk.wav
        tolerance: 0.4
        message: Нужные куски на месте
      - type: source
        track: 1
        prop: order
        message: Куски идут по порядку
  - id: export
    title: Собери готовый файл
    text: Собери готовый файл и проверь громкость.
    checks:
      - type: render
        prop: exists
        message: Готовый файл собран
      - type: result
        prop: lufs
        near: -16
        tolerance: 1
        message: Громкость около −16 LUFS
      - type: result
        prop: truePeak
        max: -1
        message: Пики не выше −1 dBTP
      - type: result
        prop: clicks
        vs: material
        max: 0
        severity: soft
        message: Щелчков не больше, чем в записи
      - type: result
        prop: duration
        vs: ref
        near: 0
        tolerance: 1
        severity: soft
        message: Длина как у преподавателя
      - type: track
        track: 1
        prop: sends
        equals: 0
        severity: soft
        message: Посылов с дорожки нет
      - type: envelope
        track: 1
        name: Pan
        severity: soft
        message: Нарисована огибающая панорамы
      - type: track
        track: 1
        prop: armed
        equals: true
        severity: soft
        message: Дорожка готова к записи
quiz:
  - q: Что показывает LUFS?
    options: [Громкость на слух, Пик сигнала, Длину файла]
    answer: 0
    why: LUFS показывает громкость так, как её слышит человек.
  - q: Сколько бит в записи {material.name}?
    options: ['{material.bits}', '8']
    answer: 0
"#;

/// Тот же урок с парой «нажми и верни как было» у шага «Убери лишнее»: проверка `released`
/// («M выключена обратно») ждёт проверку `pressed` («Кнопка M нажималась») — поле `after`.
pub fn lesson_with_a_return() -> String {
    changed(
        "      - type: seen\n        what: mute\n        track: 1\n        message: Кнопка M нажималась\n",
        "      - id: pressed\n        type: seen\n        what: mute\n        track: 1\n        \
         message: Кнопка M нажималась\n      - id: released\n        type: track\n        track: 1\n        \
         prop: mute\n        equals: false\n        after: pressed\n        message: M выключена обратно\n",
    )
}

/// Одна проверка, записанная как в файле урока: `type: item, track: 1, prop: count, equals: 1`.
pub fn check(fields: &str) -> Check {
    let text = format!(
        "version: 2\nkind: editor\nid: probe-cut-01\ntitle: Т\nmaterial: ../media/talk.wav\nrender:\n  format: wav\n\
         steps:\n  - id: s\n    title: Ш\n    checks:\n      - {{ {fields}, message: m }}\n"
    );
    let lesson = parse(&text).unwrap_or_else(|e| panic!("проверка «{fields}» не читается: {e}"));
    lesson.steps[0].checks[0].clone()
}

pub fn secs(seconds: f64) -> Time {
    Time::from_secs_f64(seconds)
}

/// Начало занятий в тестах: 28 ноября 2026 года, 12:05:00 по Гринвичу.
pub const START_MS: i64 = 1_795_867_500_000;

/// Папка ученика для выдуманного урока.
pub const WORK_DIR: &str = "/students/Иван Петров/probe-cut-01_2026-11-28T19-05";

/// Файл в папке ученика, как его пишет система: в Windows черта перед именем обратная.
pub fn in_work_dir(name: &str) -> String {
    Path::new(WORK_DIR).join(name).to_string_lossy().into_owned()
}

/// Стол ученика: проект и всё остальное, на что смотрят проверки.
pub struct Desk {
    pub session: Session,
    pub cursor: f64,
    /// Выделение времени на линейке, секунды.
    pub time_sel: Option<(f64, f64)>,
    pub reference: Option<Project>,
    pub reference_measure: Option<Measure>,
    pub material_measure: Option<Measure>,
    pub render: Option<RenderOutcome>,
    pub actions: BTreeSet<ActionDone>,
    pub seen: BTreeSet<Seen>,
    pub work_dir: Option<PathBuf>,
    /// Часы стола, миллисекунды от 1970 года.
    pub now_ms: i64,
    /// Номер открытого проекта.
    pub epoch: u64,
    pub playing: bool,
    pub repeat: bool,
}

impl Default for Desk {
    fn default() -> Desk {
        Desk::new()
    }
}

impl Desk {
    pub fn new() -> Desk {
        Desk {
            session: Session::new(Project::new(48_000)),
            cursor: 0.0,
            time_sel: None,
            reference: None,
            reference_measure: None,
            material_measure: None,
            render: None,
            actions: BTreeSet::new(),
            seen: BTreeSet::new(),
            work_dir: None,
            now_ms: START_MS,
            epoch: 1,
            playing: false,
            repeat: false,
        }
    }

    /// Стол с записью урока (минута звука) на первой дорожке.
    pub fn with_talk() -> (Desk, ItemId) {
        let mut desk = Desk::new();
        let item = desk.import("/lessons/media/talk.wav", 60.0, None);
        (desk, item)
    }

    pub fn apply(&mut self, action: Action) -> Outcome {
        let text = format!("{action:?}");
        self.session
            .apply(action)
            .unwrap_or_else(|e| panic!("{text}: {e}"))
    }

    /// Положить запись на ленту целиком; без дорожки — на новую.
    pub fn import(&mut self, path: &str, seconds: f64, track: Option<TrackId>) -> ItemId {
        let outcome = self.apply(Action::ImportFile {
            path: path.into(),
            sample_rate: 48_000,
            channels: 2,
            frames: (seconds * 48_000.0) as u64,
            track,
            pos: Time::ZERO,
        });
        outcome.items[0]
    }

    pub fn project(&self) -> &Project {
        self.session.project()
    }

    /// Номер дорожки по порядку сверху вниз, с нуля.
    pub fn track(&self, index: usize) -> TrackId {
        self.project().tracks[index].id
    }

    /// Элементы дорожки по порядку на ленте.
    pub fn items(&self, track: usize) -> Vec<ItemId> {
        self.project().tracks[track]
            .items
            .iter()
            .map(|item| item.id)
            .collect()
    }

    /// Решение преподавателя: тот же стол, как он выглядит сейчас.
    pub fn keep_as_reference(&mut self) {
        self.reference = Some(self.project().clone());
    }

    pub fn context(&self) -> Context<'_> {
        Context {
            project: self.session.project(),
            file: self.session.file(),
            dirty: self.session.is_dirty(),
            cursor: self.cursor,
            time_sel: self.time_sel,
            reference: self.reference.as_ref(),
            reference_measure: self.reference_measure.as_ref(),
            material_measure: self.material_measure.as_ref(),
            render: self.render.as_ref(),
            actions: &self.actions,
            seen: &self.seen,
            work_dir: self.work_dir.as_deref(),
        }
    }

    /// Мир, каким его видит занятие.
    pub fn world(&self) -> World<'_> {
        World {
            now_ms: self.now_ms,
            project: self.session.project(),
            file: self.session.file(),
            dirty: self.session.is_dirty(),
            serial: self.session.serial(),
            epoch: self.epoch,
            cursor: self.cursor,
            time_sel: self.time_sel,
            playing: self.playing,
            repeat: self.repeat,
            journal: self.session.journal(),
        }
    }

    pub fn verdict(&self, fields: &str) -> Verdict {
        mixpilot_editor_lesson::checks::evaluate(&check(fields), &self.context())
    }

    /// Вердикт коротко: выполнено ли и что показано.
    #[track_caller]
    pub fn see(&self, fields: &str) -> (Option<bool>, String) {
        let verdict = self.verdict(fields);
        (verdict.ok, verdict.value)
    }
}

/// Измерение обычного готового файла: десять секунд речи на −16 LUFS.
pub fn measure() -> Measure {
    Measure {
        sample_rate: 48_000,
        channels: 2,
        frames: 480_000,
        sample_peak_db: -3.2,
        true_peak_db: -2.9,
        clipped_samples: 0,
        clip_runs: 0,
        lufs_integrated: -16.2,
        lufs_momentary_max: -11.0,
        lufs_short_term_max: -13.5,
        loudness_range: 6.4,
        leading_silence: 0.12,
        trailing_silence: 0.3,
        noise_floor_db: -62.0,
        dc_offset: vec![0.0004, -0.0012],
        segment_rms_db: vec![
            -22.0, -20.0, -19.0, -24.0, -18.0, -21.0, -23.0, -20.5, -19.5, -70.0,
        ],
        clicks: 0,
        click_times: Vec::new(),
        channel_rms_db: vec![-20.4, -20.9],
        correlation: 0.97,
        speech_band_db: -6.1,
        hum_db: -78.0,
        hum_hz: 50,
        rings: Vec::new(),
        ring_count: 0,
        ring_db: f64::NEG_INFINITY,
    }
}

/// Готовый файл на месте и измерен.
pub fn rendered(measure: Measure) -> RenderOutcome {
    RenderOutcome {
        path: PathBuf::from("/students/ivan/probe-cut-01_попытка-1.wav"),
        exists: true,
        measure: Some(measure),
        bits: Some(24),
        error: None,
    }
}

/// Монтаж записи урока: начало подрезано до `from`, кусок `hole` вырезан и стык подтянут, конец
/// подрезан до `to`. Всё время — в записи. Удаления нет: урок его запрещает.
pub fn cut(desk: &mut Desk, talk: ItemId, from: f64, hole: (f64, f64), to: f64) {
    desk.apply(Action::TrimStart {
        item: talk,
        to: secs(from),
    });
    let right = desk
        .apply(Action::Split {
            items: vec![talk],
            at: secs(hole.0),
        })
        .items[0];
    desk.apply(Action::TrimStart {
        item: right,
        to: secs(hole.1),
    });
    desk.apply(Action::Move {
        items: vec![right],
        delta: secs(hole.0 - hole.1),
        track_delta: 0,
    });
    desk.apply(Action::TrimEnd {
        item: right,
        to: secs(to - (hole.1 - hole.0)),
    });
}

/// Решение преподавателя для выдуманного урока.
pub fn teacher_project() -> Project {
    let (mut desk, talk) = Desk::with_talk();
    let track = desk.track(0);
    desk.apply(Action::RenameTrack {
        track,
        name: "Речь".into(),
    });
    cut(&mut desk, talk, 1.5, (10.0, 12.0), 20.5);
    desk.project().clone()
}

/// Занятие по выдуманному уроку: стол ученика и ход урока.
pub struct Class {
    pub desk: Desk,
    pub run: LessonSession,
    /// Запись на ленте, с которой ученик начинает.
    pub talk: ItemId,
}

impl Class {
    pub fn project_file() -> PathBuf {
        Path::new(WORK_DIR).join("probe-cut-01.mixproj")
    }

    pub fn new(regime: Regime) -> Class {
        Class::with_lesson(lesson(), regime)
    }

    /// Проект ученика собран из записи и сохранён, занятие начато.
    pub fn with_lesson(lesson: Lesson, regime: Regime) -> Class {
        let (mut desk, talk) = Desk::with_talk();
        let track = desk.track(0);
        desk.apply(Action::RenameTrack {
            track,
            name: "Речь".into(),
        });
        desk.session.mark_saved(Class::project_file());
        let setup = Setup {
            student: "Иван Петров".into(),
            regime,
            work_dir: WORK_DIR.into(),
            project_file: Some(Class::project_file()),
            shuffle: None,
        };
        let mut run = LessonSession::new(lesson, setup);
        run.start(&desk.world());
        Class { desk, run, talk }
    }

    /// Занятие смотрит на стол; `true` — на экране есть что обновить.
    pub fn look(&mut self) -> bool {
        let world = self.desk.world();
        self.run.observe(&world)
    }

    /// Прошло столько секунд.
    pub fn pass(&mut self, seconds: f64) {
        self.desk.now_ms += (seconds * 1000.0) as i64;
        self.look();
    }

    /// Ученик сделал действие.
    pub fn act(&mut self, action: Action) -> Outcome {
        let outcome = self.desk.apply(action);
        self.look();
        outcome
    }

    pub fn save(&mut self) {
        self.desk.session.mark_saved(Class::project_file());
        self.look();
    }

    /// «Проверить». Если шагу нужен готовый файл, он собран за две секунды и измерен так.
    pub fn check(&mut self, built: Option<Measure>) -> CheckReport {
        let world = self.desk.world();
        match self.run.begin_check(&world).expect("«Проверить» принято") {
            CheckStart::Done(report) => report,
            CheckStart::Render(path) => {
                let outcome = RenderOutcome {
                    path,
                    exists: built.is_some(),
                    bits: built.as_ref().map(|_| 24),
                    error: built.is_none().then(|| "диск переполнен".to_string()),
                    measure: built,
                };
                self.desk.now_ms += 2_000;
                let world = self.desk.world();
                self.run
                    .finish_check(&world, outcome, 2_000)
                    .expect("готовый файл принят")
            }
        }
    }

    pub fn next(&mut self) -> Result<(), String> {
        let world = self.desk.world();
        self.run.next(&world, false)
    }

    /// Урок подсказками: объяснения шага пролистаны, на экране появилось его задание.
    pub fn open_task(&mut self) {
        let world = self.desk.world();
        self.run.open_task(&world);
    }

    pub fn hint(&mut self) -> Result<Hint, String> {
        let world = self.desk.world();
        self.run.hint(&world)
    }

    /// «Показать решение»; с `force` его показывает преподаватель.
    pub fn show_solution(&mut self, force: bool) -> Result<(), String> {
        let world = self.desk.world();
        self.run.show_solution(&world, force)
    }

    /// Ответы на мини-тест шага.
    pub fn answer_step(&mut self, answers: &[Option<usize>]) -> Result<QuizState, String> {
        let world = self.desk.world();
        self.run.answer_step_quiz(&world, answers).cloned()
    }

    /// Ответы на тест после урока.
    pub fn answer(&mut self, answers: &[Option<usize>]) -> Result<QuizState, String> {
        let world = self.desk.world();
        self.run.answer_quiz(&world, answers).cloned()
    }

    /// Урок закрывают.
    pub fn finish(&mut self, reason: &str) {
        let world = self.desk.world();
        self.run.finish(&world, reason);
    }

    /// Преподаватель пропускает шаг.
    pub fn skip(&mut self) {
        let world = self.desk.world();
        self.run.next(&world, true).expect("преподаватель пропускает шаг");
    }

    /// Шаг «Убери лишнее» сделан как надо: монтаж, маркер, регион, кнопка M, сохранение.
    pub fn solve_cut(&mut self) {
        self.solve_cut_without_the_button();
        let track = self.desk.track(0);
        self.act(Action::SetTrackMute { track, mute: true });
        self.act(Action::SetTrackMute { track, mute: false });
        self.save();
    }

    /// То же, но кнопку M ученик не трогал: монтаж, маркер, регион, сохранение.
    pub fn solve_cut_without_the_button(&mut self) {
        cut(&mut self.desk, self.talk, 1.6, (10.1, 12.0), 20.4);
        self.desk.apply(Action::AddMarker {
            pos: secs(1.6),
            name: "начало".into(),
        });
        self.desk.apply(Action::AddRegion {
            from: secs(1.6),
            to: secs(5.0),
            name: "вступление".into(),
        });
        self.save();
    }

    /// Что с проверкой: по номеру шага (с нуля) и номеру проверки в нём среди посчитанных.
    pub fn status(&self, step: usize, check: usize) -> &'static str {
        let id = &self.run.steps()[step].id;
        self.run
            .checks_of(id)
            .nth(check)
            .unwrap_or_else(|| panic!("у шага {id} нет проверки {check}"))
            .status
            .name()
    }

    /// Статусы всех проверок шага одной строкой: «ok watching pending».
    pub fn statuses(&self, step: usize) -> String {
        let id = &self.run.steps()[step].id;
        let names: Vec<&str> = self.run.checks_of(id).map(|check| check.status.name()).collect();
        names.join(" ")
    }

    /// Виды событий лога по порядку.
    pub fn log_types(&self) -> Vec<String> {
        self.run
            .events()
            .iter()
            .map(|event| event["type"].as_str().unwrap_or("?").to_string())
            .collect()
    }
}
