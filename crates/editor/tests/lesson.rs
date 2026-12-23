//! Урок в редакторе без окна: от первого экрана до отчёта, решение преподавателя, очередь MChat.
//!
//! Урок здесь выдуманный (`mixpilot_editor::probe`): уроки курса лежат отдельно от кода редактора.

mod common;

use common::{editor, scratch, secs, tone, Card, RATE};
use mixpilot_editor::editor::{Editor, NoticeKind, Saved};
use mixpilot_editor::lesson::{prepare, Awaiting, Clock, LessonOptions, LessonRun, Queued, Stage, MOCK_ENV};
use mixpilot_editor::probe;
use mixpilot_editor_core::{Action, ItemId, Time};
use mixpilot_editor_lesson::session::{Hint, Regime, Status};
use mixpilot_editor_lesson::stamp::Civil;
use mixpilot_editor_lesson::ReferenceFiles;
use serde_json::Value;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Начало занятий в тестах: 28 ноября 2026 года, 12:05:00 по Гринвичу. Часы ученика идут на
/// семь часов вперёд: на них 19:05.
const START_MS: i64 = 1_795_867_500_000;
const ZONE_MS: i64 = 7 * 3_600_000;

fn mock(name: &str) -> Option<String> {
    (name == MOCK_ENV).then(|| "1".to_string())
}

fn no_env(_name: &str) -> Option<String> {
    None
}

/// Занятие в тесте: редактор, урок и часы, которые идут, только когда их двигает тест.
struct Class {
    editor: Editor,
    _card: Card,
    run: LessonRun,
    now: Rc<Cell<i64>>,
    dir: PathBuf,
    lesson_dir: PathBuf,
}

/// Пробный урок в пустой папке теста.
fn class(name: &str, regime: Regime) -> Class {
    let dir = scratch(name);
    let lesson_dir = probe::write(&dir.join("lessons")).unwrap();
    class_in(&dir, &lesson_dir, regime, "Иван Петров")
}

/// Занятие по уроку, который уже лежит на диске.
fn class_in(dir: &Path, lesson_dir: &Path, regime: Regime, student: &str) -> Class {
    let options = LessonOptions {
        lesson: lesson_dir.to_path_buf(),
        students: Some(dir.join("students")),
        regime: Some(regime),
        student: Some(student.to_string()),
        ..Default::default()
    };
    let setup = prepare(&options, &mock, None, "0.0.0-test").unwrap();
    with_setup(dir, lesson_dir, setup)
}

fn with_setup(dir: &Path, lesson_dir: &Path, setup: mixpilot_editor::lesson::LessonSetup) -> Class {
    let (editor, card) = editor();
    let now = Rc::new(Cell::new(START_MS));
    let (universal, local) = (now.clone(), now.clone());
    let clock = Clock {
        now_ms: Box::new(move || universal.get()),
        local: Box::new(move || Civil::from_unix_ms(local.get() + ZONE_MS)),
    };
    Class {
        editor,
        _card: card,
        run: LessonRun::new(setup, clock, Arc::new(|| {})),
        now,
        dir: dir.to_path_buf(),
        lesson_dir: lesson_dir.to_path_buf(),
    }
}

impl Class {
    /// Один кадр окна: сначала редактор, потом урок.
    fn tick(&mut self) {
        self.editor.tick();
        self.run.tick(&mut self.editor);
    }

    fn pass(&mut self, seconds: i64) {
        self.now.set(self.now.get() + seconds * 1000);
    }

    fn start(&mut self) {
        self.run.start(&mut self.editor).unwrap();
        self.tick();
    }

    fn status(&self, id: &str) -> Status {
        self.check(id).0
    }

    /// Статус проверки и то, что она говорит ученику.
    fn check(&self, id: &str) -> (Status, String) {
        let session = self.run.session().expect("урок начат");
        let check = session
            .checks()
            .iter()
            .find(|check| check.id == id)
            .unwrap_or_else(|| panic!("проверки {id} нет"));
        (check.status, format!("{} · {}", check.value, check.detail))
    }

    fn step(&self) -> usize {
        self.run.session().expect("урок начат").active()
    }

    fn item(&self) -> ItemId {
        self.editor.project().tracks[0].items[0].id
    }

    fn trim(&mut self, seconds: f64) {
        let item = self.item();
        assert!(self
            .editor
            .apply(Action::TrimStart {
                item,
                to: secs(seconds)
            })
            .is_some());
        self.tick();
    }

    /// Подвинуть элемент к началу проекта.
    fn move_to_start(&mut self) {
        let item = self.item();
        let delta = Time::ZERO - self.editor.project().tracks[0].items[0].pos;
        assert!(self
            .editor
            .apply(Action::Move {
                items: vec![item],
                delta,
                track_delta: 0
            })
            .is_some());
        self.tick();
    }

    /// Дождаться готового файла, который урок попросил у редактора.
    fn wait_export(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while self.run.awaiting().is_some() {
            self.tick();
            assert!(Instant::now() < deadline, "готовый файл не собрался за минуту");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Дождаться фоновых измерений: записи урока и готового файла преподавателя.
    fn wait_measures(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while self.run.busy() {
            self.tick();
            assert!(Instant::now() < deadline, "измерение не кончилось за минуту");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn work_dir(&self) -> PathBuf {
        self.run.places().expect("урок начат").work_dir.clone()
    }

    fn notice(&self) -> (NoticeKind, String) {
        let notice = self.editor.notice().expect("редактор что-то сказал");
        (notice.kind, notice.text.clone())
    }
}

#[test]
fn the_lesson_is_walked_from_the_first_screen_to_the_report() {
    let mut class = class("lesson-walk", Regime::Learn);
    assert_eq!(class.run.stage(), Stage::Ready);
    assert!(class.run.session().is_none() && class.run.places().is_none());
    assert!(!class.run.regime_open(), "режим назван при запуске");

    class.start();
    assert_eq!(class.run.stage(), Stage::Running);
    // папка занятия подписана часами ученика
    let work = class
        .dir
        .join("students")
        .join("Иван Петров")
        .join("probe-trim-01_2026-11-28T19-05");
    assert_eq!(class.work_dir(), work);
    // проект ученика собран из записи урока, сохранён и открыт с чистой историей
    let project = work.join("probe-trim-01.mixproj");
    assert_eq!(class.editor.session().file(), Some(project.as_path()));
    assert!(project.exists());
    let opened = class.editor.project();
    assert_eq!(
        (opened.sample_rate, opened.tracks.len(), opened.item_count()),
        (probe::RATE, 1, 1)
    );
    assert_eq!(
        opened.end(),
        Time::from_frames((probe::RATE * probe::SECONDS) as i64, probe::RATE)
    );
    let session = class.editor.session();
    assert!(!session.can_undo() && !session.is_dirty() && session.journal().is_empty());
    assert!(class.run.problems().is_empty(), "{:?}", class.run.problems());
    assert!(!class.run.has_reference());

    // шаг 1: живая проверка считается по ходу работы
    assert_eq!(class.status("m-start"), Status::Watching);
    class.editor.set_cursor(secs(1.0));
    let marker = class.editor.add_marker().unwrap();
    class.tick();
    assert_eq!(class.status("m-start"), Status::Watching, "маркер ещё без имени");
    class.editor.rename_marker(marker, "начало");
    class.pass(40);
    class.tick();
    assert_eq!(class.status("m-start"), Status::Ok);
    // без мини-теста дальше не пускают; ответ на него открывает дорогу
    assert!(!class.run.next(&mut class.editor, false));
    assert_eq!(
        class.run.flash(),
        Some("Сначала мини-тест шага: ответь на вопросы, потом «Дальше»")
    );
    assert!(class.run.answer_step_quiz(&class.editor, &[Some(0)]));
    assert_eq!(class.run.flash(), None);
    assert!(class.run.next(&mut class.editor, false));
    assert_eq!(class.step(), 1);
    // запись не слушали: мягкая проверка осталась замечанием
    assert_eq!(class.status("played"), Status::Warn);

    // шаг 2: в режиме «Обучение» дальше нельзя, пока жёсткая проверка не выполнена
    assert!(!class.run.next(&mut class.editor, false));
    assert!(class
        .run
        .flash()
        .unwrap()
        .starts_with("В режиме «Обучение» дальше можно"));
    class.trim(0.7);
    class.move_to_start();
    assert_eq!(class.status("src-start"), Status::Ok);
    class.run.check(&mut class.editor);
    assert_eq!(
        class.run.awaiting(),
        None,
        "у шага нет проверок по готовому файлу"
    );
    // решения преподавателя нет: проверка «как у преподавателя» ждёт
    assert_eq!(class.status("like-teacher"), Status::Pending);
    assert!(class.run.next(&mut class.editor, false));

    // шаг 3: «Проверить» собирает готовый файл и отдаёт его проверкам
    class.pass(30);
    class.run.check(&mut class.editor);
    assert_eq!(class.run.awaiting(), Some(Awaiting::Check));
    assert!(class.run.session().unwrap().checking());
    // пока файл собирается, второе нажатие ничего не меняет
    class.run.check(&mut class.editor);
    class.wait_export();
    let built = work.join("probe-trim-01_попытка-1.wav");
    assert!(built.exists());
    for id in ["built", "length", "no-clips"] {
        assert_eq!(class.status(id), Status::Ok, "{id}: {}", class.check(id).1);
    }
    let session = class.run.session().unwrap();
    let result = session.result().expect("готовый файл запомнен");
    assert_eq!(
        (result.file.as_path(), result.exists, result.stale),
        (built.as_path(), true, false)
    );
    let measure = result.measure.as_ref().expect("готовый файл измерен");
    assert!((measure.duration() - 3.3).abs() < 0.01, "{}", measure.duration());
    assert!(session.can_advance());

    // последний шаг: «Дальше» заканчивает урок и пишет отчёт
    class.pass(20);
    assert!(
        class.editor.session().is_dirty(),
        "ученик свой проект не сохранял"
    );
    assert!(class.run.next(&mut class.editor, false));
    assert_eq!(class.run.stage(), Stage::Finished);
    // работа ученика сохранена в его проект: отчёт ссылается на то, что он сделал
    assert!(!class.editor.session().is_dirty());
    let kept = mixpilot_editor_core::file::load(&project).unwrap();
    assert_eq!(kept.markers.len(), 1);
    assert_eq!(kept.tracks[0].items[0].offset, secs(0.7));
    assert!(class.run.problems().is_empty(), "{:?}", class.run.problems());
    let report = class.run.report().expect("отчёт записан").to_path_buf();
    let student_dir = class.dir.join("students").join("Иван Петров");
    assert_eq!(
        report,
        student_dir.join("2026-11-28T19-05_probe-trim-01_editor.html")
    );
    let page = std::fs::read_to_string(&report).unwrap();
    assert!(
        page.contains("Пробная обрезка") && page.contains("Иван Петров"),
        "{page}"
    );
    let summary: Value = serde_json::from_str(
        &std::fs::read_to_string(student_dir.join("2026-11-28T19-05_probe-trim-01_editor.summary.json"))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(summary["lesson"], "probe-trim-01");
    assert_eq!(summary["regime"], "learn");
    assert_eq!(summary["completed"], true);
    assert_eq!(summary["startedAt"], "2026-11-28T12:05:00.000Z");
    assert_eq!(summary["counts"]["ok"], 5);
    // в пробном режиме итог никуда не уходит
    assert_eq!(*class.run.queued(), Queued::Mock);

    // лог занятия дописывался по ходу: по строке на событие
    let log =
        std::fs::read_to_string(student_dir.join("2026-11-28T19-05_probe-trim-01_editor.jsonl")).unwrap();
    let kinds: Vec<String> = log
        .lines()
        .map(|line| {
            serde_json::from_str::<Value>(line).unwrap()["type"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    assert_eq!(kinds.first().map(String::as_str), Some("session_start"));
    assert_eq!(kinds.last().map(String::as_str), Some("session_end"));
    assert!(kinds.iter().any(|kind| kind == "render_done"), "{kinds:?}");

    // тест после урока: отчёт переписывается вместе с ним
    assert!(!page.contains("Запись становится короче"));
    assert!(class.run.answer_quiz(&class.editor, &[Some(1)]));
    let page = std::fs::read_to_string(&report).unwrap();
    assert!(page.contains("Запись становится короче"), "{page}");
    assert!(!class.run.answer_quiz(&class.editor, &[Some(0)]));
    assert_eq!(class.run.flash(), Some("На тест уже отвечали"));

    // законченное занятие убирается, урок можно пройти ещё раз
    class.run.again();
    assert_eq!(class.run.stage(), Stage::Ready);
    class.pass(120);
    class.start();
    assert_eq!(
        class.work_dir(),
        student_dir.join("probe-trim-01_2026-11-28T19-08")
    );
    assert_eq!(class.editor.project().markers.len(), 0, "проект собран заново");
}

#[test]
fn a_cut_of_selected_time_passes_the_joint_checks() {
    let dir = scratch("lesson-cut");
    let lesson_dir = probe::write(&dir.join("lessons")).unwrap();
    // второй шаг пробного урока заменён вырезанием куска: проверки стыка как в уроках монтажа
    let yaml = lesson_dir.join("lesson.yaml");
    let text = std::fs::read_to_string(&yaml).unwrap();
    let (from, to) = (
        text.find("  - id: trim").unwrap(),
        text.find("  - id: export").unwrap(),
    );
    let cut = "  - id: cut
    title: Вырежи лишнее
    text: Выдели время на линейке и удали его.
    checks:
      - id: selected
        type: seen
        what: timeSel
        severity: soft
        message: Время выделяли
      - id: selection
        type: project
        prop: timeSel
        max: 0
        severity: soft
        message: Выделенное вырезано
      - id: cut-action
        type: action
        name: [Удалить выделенную область]
        severity: soft
        message: Вырезано с подтягиванием
      - id: joint
        type: overlap
        track: 1
        min: 0.004
        max: 0.25
        message: На стыке кроссфейд
      - id: tight
        type: gap
        track: 1
        max: 0.05
        message: Дыр нет
";
    std::fs::write(&yaml, format!("{}{cut}{}", &text[..from], &text[to..])).unwrap();
    let mut class = class_in(&dir, &lesson_dir, Regime::Practice, "Иван Петров");
    class.start();
    assert!(class.run.answer_step_quiz(&class.editor, &[Some(0)]));
    assert!(
        class.run.next(&mut class.editor, false),
        "{:?}",
        class.run.flash()
    );
    assert_eq!(class.step(), 1);
    assert_eq!(class.status("cut-action"), Status::Watching);
    assert_eq!(class.status("selected"), Status::Watching);

    // выделение видно урокам: что оно было и какой оно длины
    class.editor.select_time(secs(1.0), secs(1.5));
    class.tick();
    assert_eq!(class.status("selected"), Status::Ok);
    assert_eq!(class.status("selection"), Status::Watching);
    assert!(
        class.check("selection").1.starts_with("0:01,0–0:01,5 (500 мс)"),
        "{:?}",
        class.check("selection")
    );

    // без автокроссфейда куски встают встык: дыры нет, а кроссфейда тоже нет
    class.editor.set_auto_crossfade(false);
    class.editor.delete_time_selection();
    class.tick();
    assert_eq!(class.status("selection"), Status::Ok);
    assert!(class.check("selection").1.starts_with("нет выделения"));
    assert_eq!(class.status("cut-action"), Status::Ok);
    assert_eq!(class.status("tight"), Status::Ok);
    assert_eq!(
        class.status("joint"),
        Status::Watching,
        "{:?}",
        class.check("joint")
    );

    // с автокроссфейдом тот же разрез проходит и проверку стыка
    class.editor.undo();
    class.editor.set_auto_crossfade(true);
    class.editor.select_time(secs(1.0), secs(1.5));
    class.editor.delete_time_selection();
    class.tick();
    assert_eq!(class.status("joint"), Status::Ok, "{:?}", class.check("joint"));
    assert_eq!(class.status("tight"), Status::Ok);
    assert!(
        class.check("joint").1.contains("10 мс"),
        "{:?}",
        class.check("joint")
    );
}

#[test]
fn repeat_left_on_from_the_step_before_is_seen() {
    let dir = scratch("lesson-repeat");
    let lesson_dir = probe::write(&dir.join("lessons")).unwrap();
    // второй шаг пробного урока заменён прослушиванием по кругу
    let yaml = lesson_dir.join("lesson.yaml");
    let text = std::fs::read_to_string(&yaml).unwrap();
    let (from, to) = (
        text.find("  - id: trim").unwrap(),
        text.find("  - id: export").unwrap(),
    );
    let listen = "  - id: listen
    title: Послушай по кругу
    text: Выдели время и включи повтор.
    checks:
      - id: looped
        type: seen
        what: repeat
        severity: soft
        message: Повтор включали
";
    std::fs::write(&yaml, format!("{}{listen}{}", &text[..from], &text[to..])).unwrap();
    let mut class = class_in(&dir, &lesson_dir, Regime::Practice, "Иван Петров");
    class.start();
    // повтор включили ещё на первом шаге: на втором он так и включён, и шаг это видит
    class.editor.set_repeat(true);
    class.tick();
    assert!(class.run.answer_step_quiz(&class.editor, &[Some(0)]));
    assert!(
        class.run.next(&mut class.editor, false),
        "{:?}",
        class.run.flash()
    );
    assert_eq!(class.step(), 1);
    class.tick();
    assert_eq!(class.status("looped"), Status::Ok, "{:?}", class.check("looped"));
}

#[test]
fn hints_come_in_order_and_then_the_theory() {
    let mut class = class("lesson-hints", Regime::Learn);
    assert!(class.run.hint(&class.editor).is_none(), "урок ещё не начат");
    class.start();
    assert_eq!(
        class.run.hint(&class.editor),
        Some(Hint::Text("Маркер ставится клавишей M.".into()))
    );
    assert!(matches!(class.run.hint(&class.editor), Some(Hint::Text(_))));
    assert_eq!(class.run.session().unwrap().step().hints_shown.len(), 2);
    // подсказки кончились: дальше теория шага
    assert_eq!(
        class.run.hint(&class.editor),
        Some(Hint::Theory("basics.md".into()))
    );
    assert!(class.run.theory("basics.md").starts_with("# Маркеры и края"));
    assert_eq!(class.run.theory("нет такого.md"), "");

    // на экзамене подсказок нет
    let mut exam = class_in(&class.dir, &class.lesson_dir, Regime::Exam, "Пётр");
    exam.start();
    assert_eq!(exam.run.hint(&exam.editor), None);
    assert_eq!(
        exam.run.flash(),
        Some("На экзамене подсказок нет: думай сам, разбор будет в отчёте")
    );
}

#[test]
fn a_stopped_or_failed_export_is_not_a_checked_step() {
    let mut class = class("lesson-export", Regime::Practice);
    class.start();
    // до третьего шага доходим пропуском преподавателя
    assert!(class.run.next(&mut class.editor, true) && class.run.next(&mut class.editor, true));
    assert_eq!(class.step(), 2);
    // длинная запись: экспорт не успеет кончиться раньше, чем его остановят
    let long = class.dir.join("долгая.wav");
    tone(&long, RATE, 2, 20.0);
    assert_eq!(class.editor.import_files(&[long]), 1);

    class.run.check(&mut class.editor);
    assert_eq!(class.run.awaiting(), Some(Awaiting::Check));
    class.editor.cancel_export();
    class.tick();
    assert_eq!(class.run.awaiting(), None);
    assert_eq!(
        class.run.flash(),
        Some("Проверка остановлена: готовый файл не собран.")
    );
    let session = class.run.session().unwrap();
    assert!(!session.checking());
    assert_eq!((session.step().attempts, session.result().is_some()), (0, false));
    assert_eq!(class.status("built"), Status::Pending);

    // свой экспорт ученика уроку не мешает, но «Проверить» ждёт его конца
    class.editor.export_wav(&class.dir.join("своё.wav"));
    class.run.check(&mut class.editor);
    assert_eq!(class.run.awaiting(), None);
    assert!(class.run.flash().unwrap().starts_with("Идёт экспорт"));
    class.editor.cancel_export();
    class.tick();
    assert_eq!(class.run.session().unwrap().step().attempts, 0);

    // папка занятия пропала: файл не записался, проверки по нему не выполнены
    std::fs::remove_dir_all(class.work_dir()).unwrap();
    class.run.check(&mut class.editor);
    class.wait_export();
    let (status, said) = class.check("built");
    assert_eq!(status, Status::Fail, "{said}");
    assert!(said.contains("готовый файл не получился"), "{said}");
    let session = class.run.session().unwrap();
    assert_eq!(session.step().attempts, 1);
    assert!(session.result().is_some_and(|result| !result.exists));
}

#[test]
fn closing_early_stops_the_export_and_still_writes_the_report() {
    let mut class = class("lesson-close", Regime::Learn);
    class.start();
    assert!(class.run.next(&mut class.editor, true) && class.run.next(&mut class.editor, true));
    let long = class.dir.join("долгая.wav");
    tone(&long, RATE, 2, 20.0);
    assert_eq!(class.editor.import_files(&[long]), 1);
    class.run.check(&mut class.editor);
    assert_eq!(class.run.awaiting(), Some(Awaiting::Check));

    class.pass(15);
    class.run.finish(&mut class.editor, "урок закрыт");
    assert_eq!(class.run.stage(), Stage::Finished);
    assert_eq!(
        (class.run.awaiting(), class.editor.export_progress()),
        (None, None)
    );
    assert!(!class.work_dir().join("probe-trim-01_попытка-1.wav").exists());
    assert!(class.run.report().is_some_and(Path::exists));
    assert_eq!(class.status("built"), Status::Skipped);
    // второй раз занятие не кончается
    class.run.finish(&mut class.editor, "ещё раз");
    let log = std::fs::read_to_string(class.run.places().unwrap().log()).unwrap();
    assert_eq!(log.matches("\"session_end\"").count(), 1, "{log}");
    assert!(log.contains("урок закрыт"));
    // незаконченное занятие не убирается кнопкой «ещё раз» раньше времени
    let mut fresh = class_in(&class.dir, &class.lesson_dir, Regime::Learn, "Пётр");
    fresh.start();
    fresh.run.again();
    assert_eq!(fresh.run.stage(), Stage::Running);
}

#[test]
fn another_project_pauses_the_lesson() {
    let mut class = class("lesson-other", Regime::Practice);
    class.start();
    let own = class.editor.session().file().unwrap().to_path_buf();
    class.editor.new_project();
    class.tick();
    assert!(!class.run.session().unwrap().project_active());
    class.run.check(&mut class.editor);
    assert_eq!(
        class.run.flash(),
        Some("В Studio открыт другой проект: открой проект урока и нажми «Проверить» ещё раз")
    );
    assert!(class.run.save_reference(&mut class.editor).is_err());
    assert!(class.editor.open_project(&own));
    class.tick();
    assert!(class.run.session().unwrap().project_active());
    class.run.check(&mut class.editor);
    assert_eq!(class.run.flash(), None);

    // урок кончается при чужом проекте: чужое не сохраняется, и проект урока им не затирается
    class.trim(0.6);
    class.editor.new_project();
    class.editor.add_marker();
    class.tick();
    class.run.finish(&mut class.editor, "урок закрыт");
    assert_eq!(class.run.stage(), Stage::Finished);
    assert!(class.editor.session().is_dirty() && class.editor.session().file().is_none());
    assert!(class.run.problems().is_empty(), "{:?}", class.run.problems());
    let kept = mixpilot_editor_core::file::load(&own).unwrap();
    assert_eq!(
        (kept.markers.len(), kept.tracks[0].items[0].offset),
        (0, secs(0.0))
    );
}

#[test]
fn the_teacher_records_the_solution_and_students_are_compared_with_it() {
    let mut teacher = class("lesson-reference", Regime::Practice);
    let lesson_dir = teacher.lesson_dir.clone();
    let files = ReferenceFiles::in_dir(&lesson_dir);
    assert!(!teacher.run.has_reference());
    assert_eq!(
        teacher.run.save_reference(&mut teacher.editor).unwrap_err(),
        "Сначала начните урок: решение записывается из проекта урока."
    );
    teacher.start();
    teacher.trim(0.6);
    let own = teacher.editor.session().file().unwrap().to_path_buf();
    teacher.run.save_reference(&mut teacher.editor).unwrap();
    assert_eq!(teacher.run.awaiting(), Some(Awaiting::Reference));
    assert!(
        teacher.run.save_reference(&mut teacher.editor).is_err(),
        "решение уже пишется"
    );
    // правка после нажатия в решение не попадает: оно то, из чего собран готовый файл
    teacher.trim(2.0);
    teacher.wait_export();
    assert!(files.project.exists() && files.wav.exists() && files.measure.exists());
    let (kind, text) = teacher.notice();
    assert_eq!(kind, NoticeKind::Info, "{text}");
    assert_eq!(
        text,
        format!("Решение преподавателя записано в папку {}", lesson_dir.display())
    );
    let saved = mixpilot_editor_core::file::load(&files.project).unwrap();
    assert_eq!(saved.tracks[0].items[0].offset, secs(0.6));
    // проект преподавателя остался его проектом: решение — копия
    assert_eq!(teacher.editor.session().file(), Some(own.as_path()));
    assert!(teacher.editor.session().is_dirty());
    // проверки «как у преподавателя» сразу считаются по новому решению
    assert!(teacher.run.has_reference());
    let session = teacher.run.session().unwrap();
    assert!(session.reference_measure().is_some());
    assert_eq!(teacher.status("like-teacher"), Status::Pending, "шаг ещё не тот");

    // ученик: решение читается с диска вместе с измерением, готовый файл заново не измеряется
    let mut student = class_in(&teacher.dir, &lesson_dir, Regime::Practice, "Анна");
    assert!(student.run.has_reference());
    student.start();
    assert!(student.run.session().unwrap().reference_measure().is_some());
    student.wait_measures();
    assert!(student.run.problems().is_empty(), "{:?}", student.run.problems());
    assert!(student.run.session().unwrap().reference_measure().is_some());
    assert!(student.run.next(&mut student.editor, true));
    student.trim(0.8);
    assert_eq!(
        student.status("like-teacher"),
        Status::Ok,
        "{}",
        student.check("like-teacher").1
    );
    student.trim(1.5);
    student.run.check(&mut student.editor);
    assert_eq!(student.status("like-teacher"), Status::Warn);
    student.trim(0.5);
    assert!(student.run.next(&mut student.editor, false));
    student.run.check(&mut student.editor);
    student.wait_export();
    assert_eq!(
        student.status("loud-as-teacher"),
        Status::Ok,
        "{}",
        student.check("loud-as-teacher").1
    );
    assert!(student.run.next(&mut student.editor, false));
    let page = std::fs::read_to_string(student.run.report().unwrap()).unwrap();
    assert!(
        page.contains("reference.wav"),
        "в отчёте есть готовый файл преподавателя"
    );
}

/// Занятие в самостоятельной Studio: решения, записанные на этом компьютере, лежат в `solutions`.
fn installed(dir: &Path, lesson_dir: &Path, solutions: &str) -> Class {
    let options = LessonOptions {
        lesson: lesson_dir.to_path_buf(),
        students: Some(dir.join("students")),
        regime: Some(Regime::Practice),
        ..Default::default()
    };
    let mut setup = prepare(&options, &mock, None, "0.0.0-test").unwrap();
    setup.solutions = Some(dir.join(solutions));
    with_setup(dir, lesson_dir, setup)
}

/// Дойти до шага «Убери лишнее»: на нём работа сравнивается с решением преподавателя.
fn compared(class: &mut Class, trimmed: f64) -> (Status, String) {
    assert!(class.run.next(&mut class.editor, true));
    class.trim(trimmed);
    class.run.check(&mut class.editor);
    class.check("like-teacher")
}

#[test]
fn an_installed_studio_keeps_the_solution_outside_the_lessons() {
    let dir = scratch("lesson-own-solution");
    let lesson_dir = probe::write(&dir.join("lessons")).unwrap();
    let shipped = ReferenceFiles::in_dir(&lesson_dir);
    let mut teacher = installed(&dir, &lesson_dir, "solutions");
    teacher.start();
    teacher.trim(0.6);
    teacher.run.save_reference(&mut teacher.editor).unwrap();
    teacher.wait_export();
    let own = ReferenceFiles::in_dir(&dir.join("solutions").join(probe::ID));
    let (kind, text) = teacher.notice();
    assert_eq!(kind, NoticeKind::Info, "{text}");
    assert!(
        own.project.exists() && own.wav.exists() && own.measure.exists(),
        "{text}"
    );
    // папка уроков меняется с обновлением целиком: в неё ничего не записано
    assert!(!shipped.recorded() && !shipped.wav.exists() && !shipped.measure.exists());
    assert!(installed(&dir, &lesson_dir, "solutions").run.has_reference());
    assert!(!installed(&dir, &lesson_dir, "another-computer")
        .run
        .has_reference());

    // с выпуском к ученикам уходят проект и измерение, большой готовый файл — нет
    std::fs::copy(&own.project, &shipped.project).unwrap();
    std::fs::copy(&own.measure, &shipped.measure).unwrap();
    let mut student = installed(&dir, &lesson_dir, "another-computer");
    assert!(student.run.has_reference());
    student.start();
    assert!(student.run.problems().is_empty(), "{:?}", student.run.problems());
    assert!(student.run.session().unwrap().reference_measure().is_some());
    let (status, told) = compared(&mut student, 0.8);
    assert_eq!(status, Status::Ok, "{told}");
    student.trim(0.5);
    assert!(student.run.next(&mut student.editor, false));
    student.run.check(&mut student.editor);
    student.wait_export();
    let (status, told) = student.check("loud-as-teacher");
    assert_eq!(status, Status::Ok, "{told}");
    assert!(student.run.next(&mut student.editor, false));
    let page = std::fs::read_to_string(student.run.report().unwrap()).unwrap();
    assert!(
        !page.contains("reference.wav"),
        "готового файла преподавателя у ученика нет, и ссылки на него тоже"
    );

    // преподаватель записал решение заново: на его компьютере оно главнее того, что пришло с уроком
    let mut again = installed(&dir, &lesson_dir, "solutions");
    again.start();
    again.trim(2.0);
    again.run.save_reference(&mut again.editor).unwrap();
    again.wait_export();
    let mut here = installed(&dir, &lesson_dir, "solutions");
    here.start();
    assert_eq!(compared(&mut here, 0.8).0, Status::Warn);
    let mut there = installed(&dir, &lesson_dir, "another-computer");
    there.start();
    assert_eq!(compared(&mut there, 0.8).0, Status::Ok);
}

#[test]
fn an_unreadable_measurement_is_taken_again_or_told_about() {
    let dir = scratch("lesson-measure");
    let lesson_dir = probe::write(&dir.join("lessons")).unwrap();
    let files = ReferenceFiles::in_dir(&lesson_dir);
    let mut teacher = class_in(&dir, &lesson_dir, Regime::Practice, "Преподаватель");
    teacher.start();
    teacher.run.save_reference(&mut teacher.editor).unwrap();
    teacher.wait_export();

    // готовый файл рядом: измеряется заново, говорить не о чем
    std::fs::write(&files.measure, "{}").unwrap();
    let mut near = class_in(&dir, &lesson_dir, Regime::Practice, "Анна");
    near.start();
    assert!(near.run.session().unwrap().reference_measure().is_none());
    near.wait_measures();
    assert!(near.run.session().unwrap().reference_measure().is_some());
    assert!(near.run.problems().is_empty(), "{:?}", near.run.problems());

    // готового файла нет: сравнивать не с чем, и об этом сказано
    std::fs::remove_file(&files.wav).unwrap();
    let mut far = class_in(&dir, &lesson_dir, Regime::Practice, "Борис");
    far.start();
    far.wait_measures();
    assert!(far.run.session().unwrap().reference_measure().is_none());
    let problems = far.run.problems();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].starts_with("Измерение решения преподавателя не читается: "),
        "{problems:?}"
    );
    assert!(
        far.run.has_reference(),
        "с проектом преподавателя сравнивать можно"
    );
}

#[test]
fn the_solution_is_shown_after_failed_checks_and_only_over_the_lesson_project() {
    let mut teacher = class("lesson-solution", Regime::Practice);
    let lesson_dir = teacher.lesson_dir.clone();
    // урок не начат: показывать нечего и не над чем
    assert!(!teacher.run.show_solution(&teacher.editor, true));
    assert!(teacher.run.solution(&teacher.editor).is_none());
    teacher.start();
    // решение ещё не записано: и преподавателю показать нечего
    assert!(!teacher.run.show_solution(&teacher.editor, true));
    assert_eq!(
        teacher.run.flash(),
        Some("Решение преподавателя для этого урока ещё не записано")
    );
    teacher.trim(0.6);
    teacher.run.save_reference(&mut teacher.editor).unwrap();
    teacher.wait_export();
    // записано: преподаватель видит его на ленте, не делая ни одной проверки
    assert!(teacher.run.show_solution(&teacher.editor, true));
    assert_eq!(teacher.run.flash(), None);
    let shown = teacher.run.solution(&teacher.editor).expect("решение показано");
    assert_eq!(shown.tracks[0].items[0].offset, secs(0.6));

    let mut student = class_in(&teacher.dir, &lesson_dir, Regime::Learn, "Анна");
    student.start();
    student.wait_measures();
    // ученику решение открывается после двух неудачных проверок шага: до них ему отвечают словами
    assert!(student.run.solution(&student.editor).is_none());
    assert!(!student.run.show_solution(&student.editor, false));
    assert_eq!(
        student.run.flash(),
        Some("Решение откроется после 2 неудачных проверок шага, пока неудачных 0")
    );
    student.run.check(&mut student.editor);
    assert!(!student.run.show_solution(&student.editor, false));
    assert!(student.run.solution(&student.editor).is_none());
    student.run.check(&mut student.editor);
    assert!(student.run.show_solution(&student.editor, false));
    assert_eq!(student.run.flash(), None);
    let shown = student.run.solution(&student.editor).expect("решение показано");
    assert_eq!(shown.tracks[0].items[0].offset, secs(0.6));

    // открыт другой проект: решение рисуют только поверх проекта урока
    let own = student.editor.session().file().unwrap().to_path_buf();
    student.editor.new_project();
    student.tick();
    assert!(student.run.solution(&student.editor).is_none());
    assert!(student.editor.open_project(&own));
    student.tick();
    assert!(student.run.solution(&student.editor).is_some());

    // «Скрыть решение» убирает его с ленты, показать можно снова
    student.run.hide_solution();
    assert!(student.run.solution(&student.editor).is_none());
    assert!(student.run.show_solution(&student.editor, false));

    // шаг сделан, открыт следующий: решения на ленте нет, и неудачных проверок у шага ещё нет
    student.editor.set_cursor(secs(1.0));
    let marker = student.editor.add_marker().unwrap();
    student.editor.rename_marker(marker, "начало");
    student.tick();
    assert!(student.run.answer_step_quiz(&student.editor, &[Some(0)]));
    assert!(student.run.next(&mut student.editor, false));
    assert_eq!(student.step(), 1);
    assert!(student.run.solution(&student.editor).is_none());
    assert!(!student.run.show_solution(&student.editor, false));

    // в логе занятия оба показа, в сводке для MChat отметка
    student.run.finish(&mut student.editor, "урок закрыт");
    assert!(student.run.solution(&student.editor).is_none());
    let places = student.run.places().unwrap().clone();
    let log = std::fs::read_to_string(places.log()).unwrap();
    let shown: Vec<Value> = log
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|event| event["type"] == "solution")
        .collect();
    assert_eq!(shown.len(), 2, "{log}");
    assert_eq!(
        (shown[0]["step"].as_str(), shown[0]["forced"].as_bool()),
        (Some("mark"), Some(false))
    );
    let summary: Value = serde_json::from_str(&std::fs::read_to_string(places.summary()).unwrap()).unwrap();
    assert_eq!(summary["solutionShown"], true);
    let page = std::fs::read_to_string(student.run.report().unwrap()).unwrap();
    assert!(page.contains("смотрел решение преподавателя"), "{page}");
}

#[test]
fn after_the_lesson_the_solution_is_recorded_only_from_its_project() {
    let mut teacher = class("lesson-reference-after", Regime::Practice);
    let project = teacher.lesson_dir.join("reference.mixproj");
    teacher.start();
    teacher.trim(0.6);
    let own = teacher.editor.session().file().unwrap().to_path_buf();
    assert_eq!(teacher.editor.save(), Saved::Done);
    teacher.run.finish(&mut teacher.editor, "урок закрыт");
    assert_eq!(teacher.run.stage(), Stage::Finished);
    assert!(teacher.run.in_project(&teacher.editor));

    // урок кончился в своём проекте, но теперь открыт другой: решение из него не записывается
    teacher.editor.new_project();
    teacher.tick();
    assert!(!teacher.run.in_project(&teacher.editor));
    assert_eq!(
        teacher.run.save_reference(&mut teacher.editor).unwrap_err(),
        "Открыт не проект урока: решение записывается из него."
    );
    assert!(!project.exists());

    // проект урока открыт снова: решение записывается и после конца урока
    assert!(teacher.editor.open_project(&own));
    teacher.tick();
    assert!(teacher.run.in_project(&teacher.editor));
    teacher.run.save_reference(&mut teacher.editor).unwrap();
    // пока решение записывается, занятие не убрать: проект решения сохраняется вслед за готовым
    // файлом, и без занятия в папке урока остался бы готовый файл без проекта
    assert!(teacher.run.recording_reference());
    assert!(
        !teacher.run.again(),
        "занятие остаётся, пока решение записывается"
    );
    assert_eq!(teacher.run.stage(), Stage::Finished);
    teacher.wait_export();
    let saved = mixpilot_editor_core::file::load(&project).unwrap();
    assert_eq!(saved.tracks[0].items[0].offset, secs(0.6));
    assert!(teacher.lesson_dir.join("reference.wav").exists());
    assert!(teacher.run.has_reference());
    // решение записано: урок можно пройти ещё раз
    assert!(!teacher.run.recording_reference());
    assert!(teacher.run.again());
    assert_eq!(teacher.run.stage(), Stage::Ready);
    assert!(teacher.run.has_reference());
}

#[test]
fn a_broken_solution_is_told_and_does_not_stop_the_lesson() {
    let mut class = class("lesson-broken-reference", Regime::Practice);
    std::fs::write(class.lesson_dir.join("reference.mixproj"), "не проект").unwrap();
    std::fs::write(class.lesson_dir.join("reference.wav"), "не звук").unwrap();
    class.start();
    class.wait_measures();
    let problems = class.run.problems();
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(
        problems[0].starts_with("Решение преподавателя не читается. "),
        "{problems:?}"
    );
    assert!(
        problems[1].starts_with("Готовый файл преподавателя не измерен: "),
        "{problems:?}"
    );
    assert!(!class.run.has_reference());
    assert_eq!(class.run.stage(), Stage::Running);
}

const ACCOUNT: &str = r#"{ "v": 1, "active": "cm4x1a2b3c", "activeBy": "link", "profiles": [
  { "userId": "cm4x1a2b3c", "displayName": "Анна Петрова", "username": "anna",
    "linkedAt": "2026-11-20T10:00:00.000Z", "lastUsedAt": "2026-11-28T11:00:00.000Z",
    "deviceId": "d1", "folder": "Анна Петрова" } ] }"#;
const INSTALL: &str =
    r#"{ "v": 1, "id": "3f2a6c1e-8f0b-4d57-9a3e-0c1d2e3f4a5b", "createdAt": "2026-11-01T00:00:00.000Z" }"#;

/// Папка данных MixPilot, в которую вошла Анна.
fn data_folder(dir: &Path) -> PathBuf {
    let data = dir.join("data");
    std::fs::create_dir_all(data.join("account")).unwrap();
    std::fs::write(data.join("account").join("account.json"), ACCOUNT).unwrap();
    std::fs::write(data.join("install.json"), INSTALL).unwrap();
    std::fs::write(
        data.join("config.json"),
        r#"{ "teacherPin": "2580", "studentsDir": "ученики" }"#,
    )
    .unwrap();
    data
}

#[test]
fn the_result_is_queued_for_mchat_under_the_signed_in_student() {
    let dir = scratch("lesson-mchat");
    let lesson_dir = probe::write(&dir.join("lessons")).unwrap();
    let data = data_folder(&dir);
    let options = LessonOptions {
        lesson: lesson_dir.clone(),
        data: Some(data.clone()),
        ..Default::default()
    };
    let setup = prepare(&options, &no_env, None, "0.1.0-test").unwrap();
    assert_eq!(
        (setup.student.as_str(), setup.folder.as_str()),
        ("Анна Петрова", "Анна Петрова")
    );
    assert_eq!(setup.students_dir, data.join("ученики"));
    assert_eq!(setup.teacher_pin.as_deref(), Some("2580"));
    assert!(!setup.mock && setup.regime.is_none());
    let sender = setup.sender.clone().expect("итог есть кому отправить");
    assert_eq!(
        (sender.user_id.as_str(), sender.identity),
        ("cm4x1a2b3c", "fresh")
    );

    let mut class = with_setup(&dir, &lesson_dir, setup);
    // режим не назван при запуске: его выбирают на первом экране
    assert!(class.run.regime_open());
    assert_eq!(class.run.regime(), Regime::Learn);
    class.run.set_regime(Regime::Exam);
    // действия преподавателя закрыты PIN-ом
    assert!(!class.run.teacher_allowed());
    assert!(!class.run.unlock("0000"));
    assert!(class.run.unlock(" 2580 ") && class.run.teacher_allowed());

    class.start();
    assert!(!class.run.regime_open());
    class.run.set_regime(Regime::Learn);
    assert_eq!(class.run.session().unwrap().regime(), Regime::Exam);
    assert_eq!(
        class.work_dir(),
        data.join("ученики")
            .join("Анна Петрова")
            .join("probe-trim-01_2026-11-28T19-05")
    );
    assert_eq!(*class.run.queued(), Queued::NotYet);
    assert!(!data.join("outbox").exists());

    class.pass(90);
    class.run.finish(&mut class.editor, "урок закрыт");
    let Queued::Done(first) = class.run.queued().clone() else {
        panic!("итог не встал в очередь: {:?}", class.run.queued());
    };
    assert_eq!(first.parent(), Some(data.join("outbox").as_path()));
    let item: Value = serde_json::from_str(&std::fs::read_to_string(&first).unwrap()).unwrap();
    assert_eq!(item["userId"], "cm4x1a2b3c");
    assert_eq!(item["kind"], "result");
    let record = &item["body"];
    assert_eq!(record["schema"], "mixpilot.result");
    assert_eq!(record["seq"], 1);
    assert_eq!(record["installId"], "3f2a6c1e-8f0b-4d57-9a3e-0c1d2e3f4a5b");
    assert_eq!(record["app"]["version"], "0.1.0-test");
    assert_eq!(record["identity"], "fresh");
    assert_eq!(record["lesson"]["id"], "probe-trim-01");
    assert_eq!(record["regime"], "exam");
    assert_eq!(record["finished"], false);
    assert_eq!(record["finishedAt"], "2026-11-28T12:06:30.000Z");
    let text = item.to_string();
    assert!(!text.contains("Анна"), "имя ученика в итог не уходит: {text}");

    // тест после урока: в очередь встаёт следующая запись того же итога
    assert!(class.run.answer_quiz(&class.editor, &[Some(0)]));
    let Queued::Done(second) = class.run.queued().clone() else {
        panic!("вторая запись не встала в очередь: {:?}", class.run.queued());
    };
    assert_ne!(first, second);
    let again: Value = serde_json::from_str(&std::fs::read_to_string(&second).unwrap()).unwrap();
    assert_eq!(again["body"]["seq"], 2);
    assert_eq!(again["body"]["id"], record["id"]);
    assert_eq!(again["path"], item["path"]);
    assert_eq!(std::fs::read_dir(data.join("outbox")).unwrap().count(), 2);
}

#[test]
fn a_lesson_is_not_started_without_a_student() {
    let dir = scratch("lesson-prepare");
    let lesson_dir = probe::write(&dir.join("lessons")).unwrap();
    let options = |data: Option<PathBuf>| LessonOptions {
        lesson: lesson_dir.clone(),
        data,
        ..Default::default()
    };
    // папки данных нет
    let said = prepare(&options(None), &no_env, None, "0").unwrap_err();
    assert!(said.starts_with("Папка данных MixPilot не найдена."), "{said}");
    // в MixPilot никто не вошёл
    let data = dir.join("data");
    std::fs::create_dir_all(data.join("account")).unwrap();
    let said = prepare(&options(Some(data.clone())), &no_env, None, "0").unwrap_err();
    assert!(said.starts_with("В MixPilot никто не вошёл."), "{said}");
    // файл входа испорчен
    std::fs::write(data.join("account").join("account.json"), "{").unwrap();
    let said = prepare(&options(Some(data.clone())), &no_env, None, "0").unwrap_err();
    assert!(said.starts_with("Файл входа не читается: "), "{said}");
    // вошли, но номера установки нет
    std::fs::write(data.join("account").join("account.json"), ACCOUNT).unwrap();
    let said = prepare(&options(Some(data.clone())), &no_env, None, "0").unwrap_err();
    assert!(said.contains("install.json"), "{said}");
    std::fs::write(data.join("install.json"), INSTALL).unwrap();
    assert!(prepare(&options(Some(data.clone())), &no_env, None, "0").is_ok());
    // настройки испорчены: PIN преподавателя не должен молча пропасть
    std::fs::write(data.join("config.json"), "{ \"teacherPin\": ").unwrap();
    let said = prepare(&options(Some(data.clone())), &no_env, None, "0").unwrap_err();
    assert!(said.starts_with("Настройки MixPilot не читаются: "), "{said}");
    std::fs::remove_file(data.join("config.json")).unwrap();

    // имя ученика при запуске называют только в пробном режиме
    let named = LessonOptions {
        student: Some("Иван".into()),
        ..options(Some(data.clone()))
    };
    let said = prepare(&named, &no_env, None, "0").unwrap_err();
    assert!(
        said.starts_with("Ключ --student работает только в пробном режиме"),
        "{said}"
    );

    // пробный режим: вход не нужен, итог не уходит, папка учеников рядом с программой
    let program = dir.join("program");
    let setup = prepare(&options(None), &mock, Some(&program), "0").unwrap();
    assert_eq!(
        (setup.student.as_str(), setup.folder.as_str()),
        ("Пробный ученик", "Пробный ученик")
    );
    assert!(setup.mock && setup.sender.is_none() && setup.teacher_pin.is_none());
    assert_eq!(setup.students_dir, program.join("students"));
    let named = LessonOptions {
        student: Some(" Иван П. ".into()),
        students: Some(dir.join("куда сказали")),
        regime: Some(Regime::Practice),
        ..options(Some(data.clone()))
    };
    let setup = prepare(&named, &mock, Some(&program), "0").unwrap();
    assert_eq!(
        (setup.student.as_str(), setup.folder.as_str()),
        ("Иван П.", "Иван П")
    );
    assert_eq!(setup.students_dir, dir.join("куда сказали"));
    assert_eq!(setup.regime, Some(Regime::Practice));
    assert!(
        setup.sender.is_none(),
        "в пробном режиме итог не уходит и при папке данных"
    );

    // урока нет или редактор не может его провести
    let missing = LessonOptions {
        lesson: dir.join("нет такого"),
        ..Default::default()
    };
    let said = prepare(&missing, &mock, None, "0").unwrap_err();
    assert!(said.starts_with("Урок не открылся: "), "{said}");
    let yaml = lesson_dir.join("lesson.yaml");
    let text = std::fs::read_to_string(&yaml).unwrap();
    std::fs::write(&yaml, text.replace("bounds: project", "bounds: timesel")).unwrap();
    let said = prepare(&options(None), &mock, None, "0").unwrap_err();
    assert!(
        said.starts_with("Урок «Пробная обрезка» в Studio пока пройти нельзя:\n\n— готовый файл урока"),
        "{said}"
    );
}
