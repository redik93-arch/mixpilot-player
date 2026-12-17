//! Ход занятия на выдуманном уроке: шаги, живые галочки, «Проверить», подсказки, тесты.

mod common;

use common::{
    changed, in_work_dir, lesson_with_a_return, measure, parse, secs, teacher_project, Class, Desk, START_MS,
    WORK_DIR,
};
use mixpilot_editor_core::{Action, Time};
use mixpilot_editor_lesson::checks::RenderOutcome;
use mixpilot_editor_lesson::lesson::Lesson;
use mixpilot_editor_lesson::session::{
    CheckStart, Hint, LessonSession, Phase, Regime, Setup, Status, StepStatus,
};
use serde_json::json;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Первый шаг позади: мини-тест отвечен, открыт шаг «Убери лишнее».
fn at_cut(regime: Regime) -> Class {
    let mut class = Class::new(regime);
    class.answer_step(&[Some(0)]).unwrap();
    class.next().unwrap();
    assert_eq!(class.run.step().id, "cut");
    class
}

/// Два шага позади, решение преподавателя есть: открыт шаг «Собери готовый файл».
fn at_export(regime: Regime) -> Class {
    let mut class = at_cut(regime);
    class.run.set_reference(Some(teacher_project()), Some(measure()));
    class.run.set_material_measure(Some(measure()));
    class.solve_cut();
    class.next().unwrap();
    assert_eq!(class.run.step().id, "export");
    class
}

#[test]
fn a_lesson_is_walked_from_the_first_step_to_the_end() {
    let mut class = Class::new(Regime::Learn);
    assert_eq!(class.run.phase(), Phase::Running);
    assert_eq!(class.run.started_ms(), START_MS);
    assert_eq!(
        (class.run.active(), class.run.step().title.as_str()),
        (0, "Послушай запись talk.wav")
    );
    assert_eq!(class.run.steps()[1].status, StepStatus::Pending);

    // на ленте один элемент: жёсткая проверка выполнена сразу; мягкая ждёт, пока запись не включат
    assert_eq!(class.statuses(0), "watching ok");
    assert!(class.run.can_advance());
    class.desk.session.note("play");
    assert!(class.look());
    assert_eq!(class.statuses(0), "ok ok");
    assert!(!class.look(), "мир не менялся: на экране обновлять нечего");

    // у шага есть мини-тест: без ответа дальше не пускают
    assert_eq!(
        class.next().unwrap_err(),
        "сначала мини-тест шага: ответь на вопросы, потом «Дальше»"
    );
    let quiz = class.answer_step(&[Some(0)]).unwrap();
    assert_eq!((quiz.correct, quiz.total(), quiz.answered), (1, 1, true));
    class.pass(95.4);
    class.next().unwrap();
    let listen = &class.run.steps()[0];
    assert_eq!(
        (listen.status, listen.passed, listen.forced),
        (StepStatus::Done, true, false)
    );
    assert_eq!((listen.attempts, listen.failures, listen.seconds), (0, 0, 95));

    // второй шаг: пока не сделан, дальше не пускают
    assert_eq!(
        (class.run.active(), class.run.step().status),
        (1, StepStatus::Active)
    );
    assert!(!class.run.can_advance());
    assert_eq!(
        class.next().unwrap_err(),
        "в режиме «Обучение» дальше можно, когда жёсткие проверки шага выполнены"
    );
    class.run.set_reference(Some(teacher_project()), Some(measure()));
    class.run.set_material_measure(Some(measure()));
    class.solve_cut();
    // живые проверки видят сделанное без кнопки
    assert!(class.run.can_advance());
    let report = class.check(None);
    assert!(report.ok);
    assert_eq!(
        report.message,
        "Шаг выполнен, есть замечания (2): можно идти дальше или поправить."
    );
    assert_eq!(class.run.last_message(), report.message);
    class.pass(240.0);
    class.next().unwrap();

    // третий шаг: проверки по готовому файлу ждут кнопки «Проверить»
    assert_eq!(class.statuses(2), "pending pending pending pending pending");
    assert!(!class.run.can_advance());
    assert_eq!(class.run.last_message(), "", "сообщение прошлого шага убрано");
    let report = class.check(Some(measure()));
    assert!(report.ok);
    assert_eq!(report.message, "Всё выполнено. Жми «Дальше».");
    assert_eq!(class.statuses(2), "ok ok ok ok ok");
    let result = class.run.result().expect("готовый файл шага");
    assert_eq!(
        result.file,
        Path::new(WORK_DIR).join("probe-cut-01_попытка-1.wav")
    );
    assert!(result.exists && !result.stale && result.error.is_none());
    assert_eq!(result.at_ms, class.desk.now_ms);
    class.pass(30.0);
    class.next().unwrap();

    // последний шаг пройден: урок окончен
    assert_eq!(class.run.phase(), Phase::Finished);
    assert_eq!(class.run.finished_ms(), class.desk.now_ms);
    assert!(!class.run.can_advance());
    assert_eq!(class.next().unwrap_err(), "урок не идёт");
    assert!(class
        .run
        .steps()
        .iter()
        .all(|step| step.passed && step.status == StepStatus::Done));
    assert_eq!(
        class.run.steps()[2].seconds,
        32,
        "две секунды собирался файл и тридцать ученик думал"
    );
    assert_eq!(class.run.last_result(), class.run.result());

    // проверки, которые редактор не считает, в счёт не идут, но названы
    assert_eq!(class.run.checks().len(), 26);
    let unchecked: Vec<(&str, &str)> = class
        .run
        .unchecked()
        .iter()
        .map(|check| (check.id.as_str(), check.why.as_str()))
        .collect();
    assert_eq!(
        unchecked,
        [
            ("export-6", "посылов в редакторе пока нет"),
            (
                "export-7",
                "в редакторе у дорожки есть только огибающая громкости (Volume)"
            ),
            ("export-8", "записи со входов в редакторе пока нет"),
        ]
    );

    // тест после урока
    let quiz = class.answer(&[Some(0), Some(1)]).unwrap();
    assert_eq!((quiz.correct, quiz.total()), (1, 2));
    assert_eq!(
        quiz.items[0].why,
        "LUFS показывает громкость так, как её слышит человек."
    );
    assert_eq!(
        (quiz.items[1].chosen, quiz.items[1].answer, quiz.items[1].correct),
        (Some(1), Some(0), Some(false))
    );
    assert_eq!(quiz.items[1].q, "Сколько бит в записи talk.wav?");
}

#[test]
fn unmet_checks_wait_for_the_first_press_and_then_count_as_errors() {
    let mut class = at_cut(Regime::Learn);
    // до кнопки невыполненное просто ждёт; без решения преподавателя сравнить не с чем
    assert_eq!(
        class.statuses(1),
        "pending watching ok ok watching watching ok watching ok ok ok ok watching ok watching watching pending ok ok"
    );
    let report = class.check(None);
    assert!(!report.ok);
    // первой названа жёсткая проверка, хотя мягкая стоит в уроке раньше
    assert_eq!(
        report.message,
        "Пока не всё: выполнено 10 из 19. Есть маркер «начало»: нет (и ещё 6)"
    );
    assert_eq!(
        class.statuses(1),
        "pending warn ok ok fail warn ok fail ok ok ok ok warn ok fail warn pending ok ok"
    );
    let step = class.run.step();
    assert_eq!((step.attempts, step.failures), (1, 1));
    assert!(class.run.result().is_none(), "шагу готовый файл не нужен");

    // после кнопки живые проверки показывают ошибку сразу и сами гаснут, когда дело сделано
    class.act(Action::AddMarker {
        pos: secs(1.4),
        name: "Начало".into(),
    });
    assert_eq!(class.status(1, 4), "ok");
    assert_eq!(class.status(1, 5), "ok");
    assert_eq!(class.status(1, 7), "fail");
    assert_eq!(
        (class.run.step().attempts, class.run.step().failures),
        (1, 1),
        "живые проверки попыток не тратят"
    );

    // проект был сохранён до правки: после неё проверка «сохранён» краснеет сама
    assert_eq!(class.status(1, 11), "fail");
    let saved = class.run.checks_of("cut").nth(11).unwrap();
    assert_eq!(
        (saved.value.as_str(), saved.severity.name()),
        ("есть несохранённые изменения", "hard")
    );

    // вторая кнопка: маркер есть и стоит где надо, зато проект не сохранён
    let report = class.check(None);
    assert_eq!(
        report.message,
        "Пока не всё: выполнено 11 из 19. Регион «вступление» не короче двух секунд: нет (и ещё 5)"
    );
    assert_eq!((class.run.step().attempts, class.run.step().failures), (2, 2));
}

#[test]
fn the_finished_file_goes_stale_when_the_project_changes() {
    let mut class = at_export(Regime::Learn);
    assert!(class.check(Some(measure())).ok);
    assert!(class.run.can_advance());
    let serial = class.desk.session.serial();

    // после готового файла проект поправили: файл уже не про него
    let track = class.desk.track(0);
    assert!(class
        .act(Action::SetTrackGain { track, gain_db: -3.0 })
        .items
        .is_empty());
    assert_ne!(class.desk.session.serial(), serial);
    let result = class.run.result().unwrap();
    assert!(result.stale);
    assert!(class.run.last_result().unwrap().stale);
    assert_eq!(class.statuses(2), "pending pending pending pending pending");
    let check = class.run.checks_of("export").next().unwrap();
    assert_eq!(
        check.detail,
        "после сборки готового файла проект менялся: нажми «Проверить» ещё раз"
    );
    assert_eq!(
        check.value, "probe-cut-01_попытка-1.wav",
        "что было в прошлый раз, видно"
    );
    assert!(!class.run.can_advance());
    assert_eq!(
        class.next().unwrap_err(),
        "в режиме «Обучение» дальше можно, когда жёсткие проверки шага выполнены"
    );

    // новая кнопка собирает новый файл
    assert!(class.check(Some(measure())).ok);
    let result = class.run.result().unwrap();
    assert_eq!(
        result.file,
        Path::new(WORK_DIR).join("probe-cut-01_попытка-2.wav")
    );
    assert!(!result.stale);
    assert_eq!(class.statuses(2), "ok ok ok ok ok");
    assert_eq!((class.run.step().attempts, class.run.step().failures), (2, 0));

    // правка во время сборки: файл собран из прежнего состояния и устарел сразу
    let world = class.desk.world();
    let CheckStart::Render(path) = class.run.begin_check(&world).unwrap() else {
        panic!("шагу нужен готовый файл");
    };
    assert_eq!(path, Path::new(WORK_DIR).join("probe-cut-01_попытка-3.wav"));
    assert!(class.run.checking());
    class.act(Action::SetTrackGain { track, gain_db: -6.0 });
    assert!(
        !class.run.result().unwrap().stale,
        "пока идёт сборка, прежний файл не трогаем"
    );
    let outcome = RenderOutcome {
        path,
        exists: true,
        measure: Some(measure()),
        bits: Some(24),
        error: None,
    };
    let world = class.desk.world();
    assert!(class.run.finish_check(&world, outcome, 1500).unwrap().ok);
    assert!(!class.run.checking());
    assert!(class.look());
    assert!(class.run.result().unwrap().stale);
    assert_eq!(class.statuses(2), "pending pending pending pending pending");
}

#[test]
fn a_failed_export_fails_the_step() {
    let mut class = at_export(Regime::Learn);
    let report = class.check(None);
    assert!(!report.ok);
    assert_eq!(
        report.message,
        "Пока не всё: выполнено 0 из 5. Готовый файл собран: файл не появился (и ещё 4)"
    );
    assert_eq!(class.statuses(2), "fail fail fail warn warn");
    let result = class.run.result().unwrap();
    assert_eq!(
        (result.exists, result.error.as_deref()),
        (false, Some("диск переполнен"))
    );
    assert!(result.measure.is_none());
    let exists = class.run.checks_of("export").next().unwrap();
    assert_eq!(
        exists.detail,
        format!(
            "готовый файл не получился: диск переполнен · ждали {}",
            in_work_dir("probe-cut-01_попытка-1.wav")
        )
    );
    assert_eq!((class.run.step().attempts, class.run.step().failures), (1, 1));
    assert!(!class.run.can_advance());
}

#[test]
fn a_cancelled_export_does_not_count() {
    let mut class = at_export(Regime::Learn);
    let world = class.desk.world();
    assert!(matches!(class.run.begin_check(&world), Ok(CheckStart::Render(_))));
    assert_eq!(class.run.begin_check(&world).unwrap_err(), "проверка уже идёт");
    assert_eq!(
        class.run.next(&world, false).unwrap_err(),
        "идёт проверка: дождись её конца"
    );
    class.run.cancel_check(&world);
    assert!(!class.run.checking());
    assert_eq!((class.run.step().attempts, class.run.step().failures), (0, 0));
    assert!(class.run.result().is_none());
    // следующая попытка снова первая
    let CheckStart::Render(path) = class.run.begin_check(&world).unwrap() else {
        panic!("шагу нужен готовый файл");
    };
    assert_eq!(path, Path::new(WORK_DIR).join("probe-cut-01_попытка-1.wav"));
    // готовый файл без «Проверить» никто не ждал
    class.run.cancel_check(&world);
    let outcome = RenderOutcome {
        path,
        exists: true,
        measure: Some(measure()),
        bits: Some(24),
        error: None,
    };
    assert_eq!(
        class.run.finish_check(&world, outcome, 10).unwrap_err(),
        "готовый файл никто не ждал: сначала «Проверить»"
    );
}

#[test]
fn hints_come_first_then_theory_then_nothing() {
    let mut class = Class::new(Regime::Learn);
    assert_eq!(class.run.step().hints_total, 2);
    assert_eq!(
        class.hint().unwrap(),
        Hint::Text("Пробел включает воспроизведение.".into())
    );
    assert_eq!(
        class.hint().unwrap(),
        Hint::Text("Щёлкни по линейке, чтобы переставить курсор.".into())
    );
    assert_eq!(class.run.step().hints_shown.len(), 2);
    // подсказки кончились: теория шага, сколько ни проси
    assert_eq!(class.hint().unwrap(), Hint::Theory("basics.md".into()));
    assert_eq!(class.hint().unwrap(), Hint::Theory("basics.md".into()));
    assert_eq!(class.run.step().hints_shown.len(), 2);

    // у второго шага нет ни подсказок, ни теории
    class.answer_step(&[None]).unwrap();
    class.next().unwrap();
    let Hint::Nothing(text) = class.hint().unwrap() else {
        panic!("подсказать нечего");
    };
    assert_eq!(
        text,
        "Подсказок больше нет. Нажми «Проверить»: невыполненные строки скажут, что именно не так."
    );

    // теория невыполненной проверки идёт раньше теории шага
    let lesson = parse(&changed(
        "        message: Есть маркер «начало»\n",
        "        message: Есть маркер «начало»\n        theory: markers.md\n",
    ))
    .unwrap();
    let lesson = parse_with_step_theory(lesson);
    let mut class = Class::with_lesson(lesson, Regime::Practice);
    let world = class.desk.world();
    class.run.next(&world, false).unwrap_err();
    class.answer_step(&[Some(0)]).unwrap();
    class.next().unwrap();
    assert_eq!(class.hint().unwrap(), Hint::Theory("markers.md".into()));
    class.act(Action::AddMarker {
        pos: Time::ZERO,
        name: "начало".into(),
    });
    assert_eq!(class.hint().unwrap(), Hint::Theory("cut.md".into()));

    // на экзамене подсказок нет
    let mut exam = Class::new(Regime::Exam);
    assert_eq!(
        exam.hint().unwrap_err(),
        "на экзамене подсказок нет: думай сам, разбор будет в отчёте"
    );
    assert!(exam.run.step().hints_shown.is_empty());
}

/// Тот же урок, но у шага «Убери лишнее» есть своя теория.
fn parse_with_step_theory(lesson: mixpilot_editor_lesson::Lesson) -> mixpilot_editor_lesson::Lesson {
    let mut lesson = lesson;
    lesson.steps[1].theory = Some("cut.md".into());
    lesson
}

#[test]
fn practice_and_exam_do_not_stop() {
    for regime in [Regime::Practice, Regime::Exam] {
        let mut class = at_cut(regime);
        // шаг не сделан, но дальше пускают
        assert!(class.run.can_advance());
        class.pass(10.0);
        class.next().unwrap();
        let cut = &class.run.steps()[1];
        assert_eq!(
            (cut.passed, cut.forced, cut.attempts, cut.seconds),
            (false, false, 0, 10)
        );
        // что не решено, стало ошибкой или замечанием
        assert_eq!(
            class.statuses(1),
            "fail warn ok ok fail warn ok fail ok ok ok ok warn ok fail warn fail ok ok"
        );
        // последний шаг закрыт кнопкой «Дальше» без «Проверить»: готового файла нет, проверки не выполнены
        class.next().unwrap();
        assert_eq!(class.run.phase(), Phase::Finished);
        assert_eq!(class.statuses(2), "fail fail fail warn warn");
        assert!(class.run.last_result().is_none());
        let export = &class.run.steps()[2];
        assert_eq!((export.passed, export.attempts), (false, 0));
        assert_eq!(class.run.regime(), regime);
    }
}

#[test]
fn the_teacher_can_skip_a_step() {
    let mut class = Class::new(Regime::Learn);
    // первый шаг выполнен, мини-тест не отвечен: преподавателю он не помеха
    class.skip();
    let listen = &class.run.steps()[0];
    assert_eq!(
        (listen.passed, listen.forced),
        (true, false),
        "шаг и так был выполнен"
    );
    assert!(!listen.quiz.as_ref().unwrap().answered);

    // второй шаг не сделан: пропуск помечен
    assert!(!class.run.can_advance());
    class.skip();
    let cut = &class.run.steps()[1];
    assert_eq!(
        (cut.passed, cut.forced, cut.status),
        (false, true, StepStatus::Done)
    );
    let marker = class.run.checks_of("cut").nth(4).unwrap();
    assert_eq!(marker.status, Status::Fail);
    assert_eq!(
        marker.detail,
        "нужен маркер «начало» · шаг пропущен преподавателем"
    );
    let soft = class.run.checks_of("cut").nth(5).unwrap();
    assert_eq!(
        (soft.status, soft.detail.as_str()),
        (Status::Warn, "нужен маркер «начало»")
    );
    assert_eq!(class.run.active(), 2);
}

#[test]
fn a_lesson_closed_early_leaves_the_rest_skipped() {
    // обучение: шаг не довели до «можно дальше» — он брошен
    let mut class = at_cut(Regime::Learn);
    class.check(None);
    class.pass(12.0);
    class.finish("урок закрыт");
    assert_eq!(class.run.phase(), Phase::Finished);
    assert_eq!(class.run.finished_ms(), START_MS + 12_000);
    assert_eq!(
        class.statuses(1),
        "skipped skipped ok ok skipped skipped ok skipped ok ok ok ok skipped ok skipped skipped skipped ok ok"
    );
    let cut = &class.run.steps()[1];
    assert_eq!(
        (cut.passed, cut.forced, cut.attempts, cut.seconds),
        (false, false, 1, 12)
    );
    // у брошенной проверки остаётся то, что про неё уже известно
    let marker = class.run.checks_of("cut").nth(4).unwrap();
    assert_eq!(marker.detail, "нужен маркер «начало»");
    // до третьего шага не дошли
    assert_eq!(class.statuses(2), "skipped skipped skipped skipped skipped");
    let export = class.run.checks_of("export").next().unwrap();
    assert_eq!(export.detail, "до шага не дошли");
    assert_eq!(class.run.steps()[2].status, StepStatus::Done);
    assert!(!class.run.steps()[2].passed);
    // второй раз закончить нельзя
    class.desk.now_ms += 5_000;
    class.finish("ещё раз");
    assert_eq!(class.run.finished_ms(), START_MS + 12_000);

    // обучение: шаг сделан, но «Дальше» не нажали — он зачтён
    let mut class = at_cut(Regime::Learn);
    class.run.set_reference(Some(teacher_project()), None);
    class.solve_cut();
    class.finish("урок закрыт");
    assert!(class.run.steps()[1].passed);
    assert_eq!(class.status(1, 0), "ok");
    assert_eq!(class.status(1, 1), "warn");

    // практика: шаг проверяли — он оценён; не проверяли — брошен
    let mut class = at_cut(Regime::Practice);
    class.check(None);
    class.finish("урок закрыт");
    assert_eq!(class.status(1, 4), "fail");
    assert!(!class.run.steps()[1].passed);
    let mut class = at_cut(Regime::Practice);
    class.finish("урок закрыт");
    assert_eq!(class.status(1, 4), "skipped");
    assert_eq!(
        class.run.checks_of("cut").nth(4).unwrap().detail,
        "нужен маркер «начало»"
    );

    // закрыли во время сборки готового файла: попытка не считается
    let mut class = at_export(Regime::Learn);
    let world = class.desk.world();
    assert!(matches!(class.run.begin_check(&world), Ok(CheckStart::Render(_))));
    class.finish("урок закрыт");
    assert!(!class.run.checking());
    assert_eq!(class.run.steps()[2].attempts, 0);
    assert_eq!(class.statuses(2), "skipped skipped skipped skipped skipped");
    assert_eq!(
        class.run.checks_of("export").next().unwrap().detail,
        "урок закончен раньше"
    );
}

#[test]
fn another_project_is_not_checked() {
    let mut class = at_cut(Regime::Learn);
    assert!(class.run.project_active());
    let before = class.statuses(1);

    // ученик открыл другой проект: у него свой журнал и свой счёт правок
    let mut other = Desk::new();
    other.now_ms = class.desk.now_ms + 1_000;
    other.epoch = 2;
    other.import("/music/song.wav", 30.0, None);
    other.session.mark_saved(PathBuf::from("/music/song.mixproj"));
    let item = other.items(0)[0];
    other.apply(Action::Split {
        items: vec![item],
        at: secs(5.0),
    });
    assert!(class.run.observe(&other.world()));
    assert!(!class.run.project_active());
    assert!(
        !class.run.observe(&other.world()),
        "пока проект чужой, смотреть не на что"
    );
    assert_eq!(class.statuses(1), before, "чужой проект проверки не трогает");
    assert_eq!(
        class.run.begin_check(&other.world()).unwrap_err(),
        "в редакторе открыт другой проект: открой проект урока и нажми «Проверить» ещё раз"
    );
    assert_eq!(class.run.step().attempts, 0);

    // вернулся: проект урока открыт заново, журнал у него новый
    class.desk.epoch = 3;
    class.desk.now_ms += 2_000;
    let reopened = class.desk.project().clone();
    class.desk.session = mixpilot_editor_core::Session::opened(reopened, Class::project_file());
    assert!(class.look());
    assert!(class.run.project_active());
    // разрез в чужом проекте за действие урока не сошёл
    let split = class.run.checks_of("cut").nth(12).unwrap();
    assert_eq!(
        (split.status, split.value.as_str()),
        (Status::Watching, "не замечено")
    );
    // а разрез в своём, первый в новом журнале, замечен
    let item = class.desk.items(0)[0];
    class.act(Action::Split {
        items: vec![item],
        at: secs(10.0),
    });
    assert_eq!(class.status(1, 12), "ok");

    let types = class.log_types();
    let switch = types
        .iter()
        .position(|kind| kind == "project_switch")
        .expect("уход записан");
    let back = types
        .iter()
        .position(|kind| kind == "project_back")
        .expect("возвращение записано");
    assert!(switch < back);
    assert_eq!(class.run.events()[switch]["file"], "/music/song.mixproj");
    assert_eq!(types.iter().filter(|kind| *kind == "action").count(), 1);
}

#[test]
fn the_export_of_another_project_is_not_taken() {
    let mut class = at_export(Regime::Learn);
    let world = class.desk.world();
    let CheckStart::Render(path) = class.run.begin_check(&world).unwrap() else {
        panic!("шагу нужен готовый файл");
    };
    // пока файл собирался, открыли другой проект
    let mut other = Desk::new();
    other.epoch = 2;
    other.session.mark_saved(PathBuf::from("/music/song.mixproj"));
    let outcome = RenderOutcome {
        path,
        exists: true,
        measure: Some(measure()),
        bits: Some(24),
        error: None,
    };
    assert_eq!(
        class.run.finish_check(&other.world(), outcome, 900).unwrap_err(),
        "в редакторе открыт другой проект: открой проект урока и нажми «Проверить» ещё раз"
    );
    assert!(!class.run.checking());
    assert_eq!(class.run.step().attempts, 0, "попытка не считается");
    assert!(class.run.result().is_none());
}

#[test]
fn the_journal_is_read_once() {
    let mut class = at_cut(Regime::Practice);
    let actions = |class: &Class| -> Vec<String> {
        class
            .run
            .events()
            .iter()
            .filter(|event| event["type"] == "action")
            .map(|event| {
                format!(
                    "{} {}",
                    event["code"].as_str().unwrap(),
                    event["action"].as_str().unwrap()
                )
            })
            .collect()
    };
    // то, что редактор сделал до начала урока (импорт, имя дорожки, сохранение), действием ученика не считается
    assert!(actions(&class).is_empty());

    let right = class
        .act(Action::Split {
            items: vec![class.talk],
            at: secs(10.0),
        })
        .items[0];
    // действие не выполнилось: в журнале оно есть, но ученику не засчитано
    let refused = class.desk.session.apply(Action::Split {
        items: vec![right],
        at: secs(500.0),
    });
    assert!(refused.is_err());
    class.look();
    assert!(class.desk.session.undo());
    class.look();
    assert!(class.desk.session.redo());
    class.look();
    class.look();
    assert_eq!(
        actions(&class),
        ["split Разрезать", "undo Отменить", "redo Вернуть"]
    );
    let event = class
        .run
        .events()
        .iter()
        .find(|event| event["type"] == "action")
        .unwrap();
    assert_eq!(event["step"], "cut");
    assert_eq!(event["serial"], class.desk.session.serial());

    // отмена и возврат тоже действия: урок может их спросить
    assert_eq!(class.status(1, 12), "ok");
    let step = &mut class;
    step.next().unwrap();
    // на новом шаге счёт действий начинается заново, а журнал не перечитывается
    assert_eq!(actions(&class).len(), 3);

    // «кнопка горела» запоминается, даже если её уже погасили
    let mut class = at_cut(Regime::Learn);
    let track = class.desk.track(0);
    class.act(Action::SetTrackMute { track, mute: true });
    assert_eq!(class.status(1, 14), "ok");
    assert_eq!(
        class.status(1, 9),
        "watching",
        "дорожка заглушена: проверка «не заглушена» ждёт"
    );
    class.act(Action::SetTrackMute { track, mute: false });
    assert_eq!((class.status(1, 14), class.status(1, 9)), ("ok", "ok"));
}

#[test]
fn playing_is_noticed_by_the_journal_and_by_the_transport() {
    // кнопка пуска оставляет заметку в журнале
    let mut class = Class::new(Regime::Learn);
    assert_eq!(class.status(0, 0), "watching");
    class.desk.session.note("stop");
    class.desk.session.note("cursor");
    class.look();
    assert_eq!(class.status(0, 0), "watching");
    class.desk.session.note("play");
    class.look();
    assert_eq!(class.status(0, 0), "ok");

    // звук уже шёл, когда урок начался: это тоже «включали»
    let mut class = Class::new(Regime::Learn);
    class.desk.playing = true;
    assert!(class.look());
    class.desk.playing = false;
    class.look();
    assert_eq!(class.status(0, 0), "ok");
}

#[test]
fn repeat_is_noticed_by_the_journal_and_by_the_transport() {
    let lesson = parse(&changed("what: playing", "what: repeat")).unwrap();
    // кнопка повтора оставляет заметку в журнале: её видно, даже если повтор сразу выключили
    let mut class = Class::with_lesson(lesson.clone(), Regime::Learn);
    assert_eq!(class.status(0, 0), "watching");
    class.desk.session.note("play");
    class.look();
    assert_eq!(class.status(0, 0), "watching");
    class.desk.session.note("repeat");
    class.look();
    assert_eq!(class.status(0, 0), "ok");

    // повтор уже был включён, когда урок начался: это тоже «включали»
    let mut class = Class::with_lesson(lesson, Regime::Learn);
    class.desk.repeat = true;
    assert!(class.look());
    class.desk.repeat = false;
    class.look();
    assert_eq!(class.status(0, 0), "ok");
}

#[test]
fn the_master_buttons_are_noticed_like_a_tracks() {
    // M мастера горела хотя бы раз за шаг: проверка помнит это и после того, как M погасили
    let lesson = parse(&changed("what: playing", "what: mute\n        track: master")).unwrap();
    let mut class = Class::with_lesson(lesson, Regime::Learn);
    let track = class.desk.track(0);
    class.act(Action::SetTrackMute { track, mute: true });
    assert_eq!(class.status(0, 0), "watching", "M дорожки — не M мастера");
    class.act(Action::SetMasterMute { mute: true });
    class.act(Action::SetMasterMute { mute: false });
    assert_eq!(class.status(0, 0), "ok");

    // громкость мастера сдвигали больше чем на полдецибела
    let lesson = parse(&changed("what: playing", "what: vol\n        track: master")).unwrap();
    let mut class = Class::with_lesson(lesson, Regime::Learn);
    class.act(Action::SetMasterGain { gain_db: -0.3 });
    assert_eq!(class.status(0, 0), "watching");
    class.act(Action::SetMasterGain { gain_db: -3.0 });
    class.act(Action::SetMasterGain { gain_db: 0.0 });
    assert_eq!(class.status(0, 0), "ok");
}

#[test]
fn a_time_selection_is_noticed_and_remembered_for_the_step() {
    let lesson = parse(&changed("what: playing", "what: timeSel")).unwrap();
    let mut class = Class::with_lesson(lesson, Regime::Learn);
    assert_eq!(class.status(0, 0), "watching");
    // выделение нулевой длины — ещё не выделение
    class.desk.time_sel = Some((2.0, 2.0));
    class.look();
    assert_eq!(class.status(0, 0), "watching");
    class.desk.time_sel = Some((1.0, 2.5));
    assert!(class.look(), "занятие заметило новое выделение");
    assert_eq!(class.status(0, 0), "ok");
    // выделение сняли: что оно было, занятие помнит до конца шага
    class.desk.time_sel = None;
    class.look();
    assert_eq!(class.status(0, 0), "ok");

    // длина выделения: проверка видит каждую её перемену, хотя проект тот же
    let lesson = parse(&changed(
        "type: seen\n        what: playing",
        "type: project\n        prop: timeSel\n        min: 1",
    ))
    .unwrap();
    let mut class = Class::with_lesson(lesson, Regime::Learn);
    class.desk.time_sel = Some((1.0, 1.5));
    class.look();
    assert_eq!(class.status(0, 0), "watching");
    class.desk.time_sel = Some((1.0, 3.0));
    assert!(class.look(), "занятие заметило, что выделение стало длиннее");
    assert_eq!(class.status(0, 0), "ok");
}

#[test]
fn quizzes_are_graded_once() {
    let mut class = Class::new(Regime::Learn);
    // тест после урока — только после последнего шага
    assert_eq!(
        class.answer(&[Some(0), Some(0)]).unwrap_err(),
        "тест идёт после последнего шага"
    );
    assert_eq!(class.answer_step(&[]).unwrap_err(), "ответов нужно 1, а пришло 0");
    // до ответа верный вариант и разбор закрыты
    let quiz = class.run.step().quiz.as_ref().unwrap();
    assert_eq!((quiz.items[0].answer, quiz.items[0].why.as_str()), (None, ""));
    assert_eq!(quiz.items[0].options, ["Пробелом", "Клавишей M"]);
    // варианта с таким номером нет: это «без ответа»
    let quiz = class.answer_step(&[Some(7)]).unwrap();
    assert_eq!(
        (quiz.correct, quiz.items[0].chosen, quiz.items[0].correct),
        (0, None, Some(false))
    );
    assert_eq!(quiz.items[0].answer, Some(0));
    assert_eq!(
        quiz.items[0].why,
        "Пробел включает и останавливает воспроизведение."
    );
    assert_eq!(
        class.answer_step(&[Some(0)]).unwrap_err(),
        "на мини-тест этого шага уже отвечали"
    );
    class.next().unwrap();
    assert_eq!(
        class.answer_step(&[Some(0)]).unwrap_err(),
        "у этого шага нет мини-теста"
    );
    class.skip();
    class.skip();
    assert_eq!(class.run.phase(), Phase::Finished);
    assert_eq!(class.answer_step(&[Some(0)]).unwrap_err(), "урок не идёт");
    assert_eq!(
        class.answer(&[Some(0)]).unwrap_err(),
        "ответов нужно 2, а пришло 1"
    );
    assert_eq!(class.answer(&[None, Some(0)]).unwrap().correct, 1);
    assert_eq!(
        class.answer(&[Some(0), Some(0)]).unwrap_err(),
        "на тест уже отвечали"
    );

    // урок без теста
    let lesson = parse(&changed(
        "quiz:\n  - q: Что показывает LUFS?",
        "notes:\n  - q: Что показывает LUFS?",
    ));
    assert!(
        lesson.is_err(),
        "лишнее поле в уроке — ошибка, а не тихий пропуск"
    );
    let mut lesson = common::lesson();
    lesson.quiz.clear();
    let mut class = Class::with_lesson(lesson, Regime::Practice);
    assert!(class.run.quiz().is_none());
    class.skip();
    class.skip();
    class.skip();
    assert_eq!(class.answer(&[]).unwrap_err(), "в этом уроке теста нет");
}

#[test]
fn the_log_tells_the_story() {
    let mut class = Class::new(Regime::Learn);
    class.desk.cursor = 2.25;
    class.hint().unwrap();
    class.answer_step(&[Some(1)]).unwrap();
    class.pass(60.0);
    class.next().unwrap();
    // всё, что было до сих пор, уходит в файл лога одним куском
    let first: Vec<String> = class
        .run
        .take_events()
        .iter()
        .map(|event| event["type"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        first,
        [
            "session_start",
            "step_start",
            "hint",
            "quiz",
            "step_end",
            "step_start"
        ]
    );
    assert!(class.run.take_events().is_empty());

    class.run.set_reference(Some(teacher_project()), Some(measure()));
    class.run.set_material_measure(Some(measure()));
    class.solve_cut();
    class.next().unwrap();
    class.check(Some(measure()));
    class.next().unwrap();
    class.answer(&[Some(0), Some(0)]).unwrap();

    let types = class.log_types();
    let tail: Vec<&str> = types.iter().rev().take(12).rev().map(String::as_str).collect();
    assert_eq!(
        tail,
        [
            "step_start",
            "render_start",
            "render_done",
            "check",
            "check",
            "check",
            "check",
            "check",
            "check_done",
            "step_end",
            "session_end",
            "quiz",
        ]
    );
    assert_eq!(class.run.take_events().len(), types.len() - 6);

    let events = class.run.events();
    let find = |kind: &str| events.iter().find(|event| event["type"] == kind).unwrap();
    let start = find("session_start");
    assert_eq!(start["t"], "2026-11-28T12:05:00.000Z");
    assert_eq!(start["student"], "Иван Петров");
    assert_eq!(start["lesson"], "probe-cut-01");
    assert_eq!(start["mode"], "editor");
    assert_eq!(start["regime"], "learn");
    assert_eq!(start["project"], in_work_dir("probe-cut-01.mixproj"));
    assert_eq!(start["reference"], false);
    assert_eq!(
        (start["pos"].as_f64(), start["attempt"].as_u64()),
        (Some(0.0), Some(1))
    );

    let hint = find("hint");
    assert_eq!(
        (
            hint["kind"].as_str(),
            hint["index"].as_u64(),
            hint["pos"].as_f64()
        ),
        (Some("hint"), Some(1), Some(2.25))
    );
    let quiz = find("quiz");
    assert_eq!(quiz["step"], "listen");
    assert_eq!(
        (quiz["correct"].as_u64(), quiz["total"].as_u64()),
        (Some(0), Some(1))
    );
    assert_eq!(quiz["answers"][0]["chosen"], 1);
    assert_eq!(quiz["answers"][0]["answer"], 0);
    assert_eq!(quiz["answers"][0]["correct"], false);

    let end = find("step_end");
    assert_eq!(end["t"], "2026-11-28T12:06:00.000Z");
    assert_eq!(
        (
            end["step"].as_str(),
            end["passed"].as_bool(),
            end["seconds"].as_u64()
        ),
        (Some("listen"), Some(true), Some(60))
    );
    assert_eq!(
        (
            end["hints"].as_u64(),
            end["failures"].as_u64(),
            end["abandoned"].as_bool()
        ),
        (Some(1), Some(0), Some(false))
    );

    let render = find("render_start");
    assert_eq!(render["name"], "probe-cut-01_попытка-1.wav");
    let done = find("render_done");
    assert_eq!(done["file"], in_work_dir("probe-cut-01_попытка-1.wav"));
    assert_eq!(
        (done["exists"].as_bool(), done["ms"].as_u64()),
        (Some(true), Some(2000))
    );
    assert_eq!(done["measure"]["lufs"], -16.2);
    assert!(done["error"].is_null());

    let check = find("check");
    assert_eq!(
        (check["step"].as_str(), check["check"].as_str()),
        (Some("export"), Some("export-1"))
    );
    assert_eq!(
        (
            check["status"].as_str(),
            check["severity"].as_str(),
            check["attempt"].as_u64()
        ),
        (Some("ok"), Some("hard"), Some(1))
    );
    let done = find("check_done");
    assert_eq!(
        (
            done["hardFail"].as_u64(),
            done["softFail"].as_u64(),
            done["unknown"].as_u64()
        ),
        (Some(0), Some(0), Some(0))
    );
    assert_eq!(
        (done["rendered"].as_bool(), done["failures"].as_u64()),
        (Some(true), Some(0))
    );
    assert_eq!(find("session_end")["reason"], "все шаги пройдены");
    let last = events.last().unwrap();
    assert_eq!(
        (
            last["type"].as_str(),
            last["correct"].as_u64(),
            last["step"].is_null()
        ),
        (Some("quiz"), Some(2), true)
    );
}

#[test]
fn a_lesson_without_its_own_project_runs_in_the_open_one() {
    let lesson = parse(&changed("template: template.rpp\n", "")).unwrap();
    assert!(!lesson.own_project);
    let (mut desk, _) = Desk::with_talk();
    let setup = Setup {
        student: "Иван Петров".into(),
        regime: Regime::Learn,
        work_dir: WORK_DIR.into(),
        project_file: None,
        shuffle: None,
    };
    let mut run = LessonSession::new(lesson, setup);
    assert_eq!(run.phase(), Phase::Ready);
    assert!(!run.observe(&desk.world()), "урок ещё не начат");
    assert_eq!(run.begin_check(&desk.world()).unwrap_err(), "урок не идёт");
    run.start(&desk.world());
    assert!(run.project_active());
    assert!(run.project_file().is_none());
    assert!(run.events()[0]["project"].is_null());
    // проект без имени, потом сохранён под любым именем: это всё равно проект урока
    desk.session.mark_saved(PathBuf::from("/home/ivan/мой.mixproj"));
    assert!(run.observe(&desk.world()));
    assert!(run.project_active());
    // второй раз начать нельзя: время начала прежнее
    desk.now_ms += 60_000;
    run.start(&desk.world());
    assert_eq!(run.started_ms(), START_MS);
}

#[test]
fn texts_get_the_student_and_the_folder() {
    let text = changed(
        "    text: Собери готовый файл и проверь громкость.\n",
        "    text: \"{student}, собери файл в папку {workDir}.\"\n",
    );
    let text = text.replacen(
        "- Пробел включает воспроизведение.",
        "- \"{student}, нажми пробел.\"",
        1,
    );
    let text = text.replacen(
        "message: Готовый файл собран",
        "message: Файл лежит в {workDir}",
        1,
    );
    let text = text.replacen(
        "text: А это подпись без картинки.",
        "text: Папка урока — {workDir}.",
        1,
    );
    let mut class = Class::with_lesson(parse(&text).unwrap(), Regime::Learn);
    assert_eq!(
        class.run.steps()[2].text,
        format!("Иван Петров, собери файл в папку {WORK_DIR}.")
    );
    assert_eq!(
        class.run.checks_of("export").next().unwrap().message,
        format!("Файл лежит в {WORK_DIR}")
    );
    assert_eq!(
        class.run.steps()[0].slides[1].text,
        format!("Папка урока — {WORK_DIR}.")
    );
    assert_eq!(
        class.hint().unwrap(),
        Hint::Text("Иван Петров, нажми пробел.".into())
    );
    assert_eq!(class.run.student(), "Иван Петров");
    assert_eq!(class.run.work_dir(), Path::new(WORK_DIR));
    assert_eq!(class.run.lesson().id, "probe-cut-01");
}

#[test]
fn what_was_done_on_a_step_stays_on_that_step() {
    // кнопку M нажимали на первом шаге: второму шагу, где её спрашивают, это не засчитано
    let mut class = Class::new(Regime::Learn);
    let track = class.desk.track(0);
    class.act(Action::SetTrackMute { track, mute: true });
    class.act(Action::SetTrackMute { track, mute: false });
    class.desk.session.note("play");
    class.look();
    class.answer_step(&[Some(0)]).unwrap();
    class.next().unwrap();
    let pressed = class.run.checks_of("cut").nth(14).unwrap();
    assert_eq!(pressed.message, "Кнопка M нажималась");
    assert_eq!(
        (pressed.status, pressed.value.as_str()),
        (Status::Watching, "пока нет")
    );
    // и действия первого шага второму не засчитаны: разрез был там, а спрашивают его здесь
    let mut class = Class::new(Regime::Practice);
    let right = class
        .act(Action::Split {
            items: vec![class.talk],
            at: secs(10.0),
        })
        .items[0];
    assert!(class.desk.session.undo());
    class.look();
    let _ = right;
    class.answer_step(&[Some(0)]).unwrap();
    class.next().unwrap();
    assert_eq!(class.status(1, 12), "watching");
}

#[test]
fn the_lesson_project_showing_up_first_is_not_a_return() {
    // урок начали, когда в редакторе ещё открыт другой проект
    let mut other = Desk::new();
    other.session.mark_saved(PathBuf::from("/music/song.mixproj"));
    let setup = Setup {
        student: "Иван Петров".into(),
        regime: Regime::Learn,
        work_dir: WORK_DIR.into(),
        project_file: Some(Class::project_file()),
        shuffle: None,
    };
    let mut run = LessonSession::new(common::lesson(), setup);
    run.start(&other.world());
    assert!(!run.project_active());
    assert!(!run.observe(&other.world()));
    assert!(!run.can_advance(), "по чужому проекту шаг не засчитан");

    // проект урока открыли из файла: это не «вернулся», он появился впервые
    let (built, _) = Desk::with_talk();
    let mut desk = Desk::new();
    desk.epoch = 2;
    desk.session = mixpilot_editor_core::Session::opened(built.project().clone(), Class::project_file());
    assert!(run.observe(&desk.world()));
    assert!(run.project_active());
    assert!(run.can_advance());
    let types: Vec<&str> = run
        .events()
        .iter()
        .map(|event| event["type"].as_str().unwrap())
        .collect();
    assert_eq!(types, ["session_start", "step_start"]);
    assert!(run.events()[0]["project"]
        .as_str()
        .unwrap()
        .ends_with("probe-cut-01.mixproj"));
}

#[test]
fn closing_the_lesson_looks_at_the_project_first() {
    // последнее действие сделано, а кадра после него не было: урок закрыли сразу
    let mut class = at_cut(Regime::Learn);
    class.run.set_reference(Some(teacher_project()), None);
    class.solve_cut();
    let track = class.desk.track(0);
    class.desk.apply(Action::SetTrackMute { track, mute: true });
    class.finish("урок закрыт");
    // дорожка заглушена: жёсткая проверка «не заглушена» не выполнена, шаг брошен
    assert!(!class.run.steps()[1].passed);
    assert_eq!(class.status(1, 9), "skipped");
    assert_eq!(class.run.checks_of("cut").nth(9).unwrap().value, "да");
}

/// Выдуманный урок, идущий подсказками: у второго шага тоже появилось объяснение.
fn tour_lesson() -> Lesson {
    let text = changed("module: Проба", "module: Проба\nview: tour").replacen(
        "    title: Убери лишнее\n",
        "    title: Убери лишнее\n    slides:\n      - text: Кнопка **M** глушит дорожку.\n",
        1,
    );
    parse(&text).unwrap()
}

#[test]
fn in_a_tour_what_was_tried_during_the_explanations_does_not_count() {
    let mut class = Class::with_lesson(tour_lesson(), Regime::Learn);
    // шаг начался с объяснений: задания на экране ещё нет
    assert!(!class.run.task_open());
    // ученик пробует, пока читает: включил звук и остановил
    class.desk.session.note("play");
    class.desk.playing = true;
    class.look();
    class.desk.session.note("stop");
    class.desk.playing = false;
    class.look();
    assert_eq!(
        class.status(0, 0),
        "watching",
        "звук включали за объяснениями: заданию это не засчитано"
    );
    assert_eq!(class.status(0, 1), "ok", "что есть в проекте, видно и до задания");

    // объяснения пролистаны, задание появилось: счёт начинается отсюда
    class.open_task();
    assert!(class.run.task_open());
    assert_eq!(class.status(0, 0), "watching");
    class.desk.session.note("play");
    class.look();
    assert_eq!(class.status(0, 0), "ok");

    // второй шаг: кнопку M нажали и отпустили, запись разрезали и вернули — всё за объяснением
    class.answer_step(&[Some(0)]).unwrap();
    class.next().unwrap();
    assert!(!class.run.task_open(), "у нового шага снова сначала объяснение");
    let track = class.desk.track(0);
    class.act(Action::SetTrackMute { track, mute: true });
    class.act(Action::SetTrackMute { track, mute: false });
    class.act(Action::Split {
        items: vec![class.talk],
        at: secs(10.0),
    });
    assert!(class.desk.session.undo());
    class.look();
    let pressed = class.run.checks_of("cut").nth(14).unwrap();
    assert_eq!(pressed.message, "Кнопка M нажималась");
    assert_eq!(
        (pressed.status, pressed.value.as_str()),
        (Status::Watching, "пока нет")
    );
    assert_eq!(class.status(1, 12), "watching", "разрез за объяснением не в счёт");
    assert_eq!(class.status(1, 9), "ok", "дорожка не заглушена: это видно всегда");

    class.open_task();
    assert_eq!(
        (class.status(1, 14), class.status(1, 12)),
        ("watching", "watching"),
        "задание появилось с пустым счётом"
    );
    // в логе пробы есть и стоят до появления задания: по нему видно, что ученик делал и когда
    let types = class.log_types();
    let from = types.iter().rposition(|kind| kind == "step_start").unwrap();
    assert_eq!(
        types[from..],
        ["step_start", "action", "action", "action", "action", "task_start"]
    );
    let opened = class.run.events().last().unwrap();
    assert_eq!(
        (&opened["type"], &opened["step"]),
        (&json!("task_start"), &json!("cut"))
    );

    // а теперь то же самое засчитано
    class.act(Action::SetTrackMute { track, mute: true });
    assert_eq!((class.status(1, 14), class.status(1, 9)), ("ok", "watching"));
    class.act(Action::SetTrackMute { track, mute: false });
    assert_eq!((class.status(1, 14), class.status(1, 9)), ("ok", "ok"));
    class.act(Action::Split {
        items: vec![class.talk],
        at: secs(10.0),
    });
    assert_eq!(class.status(1, 12), "ok");

    // «объяснение ещё раз» и снова задание: сделанное на шаге остаётся
    class.open_task();
    assert_eq!((class.status(1, 14), class.status(1, 12)), ("ok", "ok"));
    assert_eq!(
        class
            .log_types()
            .iter()
            .filter(|kind| *kind == "task_start")
            .count(),
        2,
        "по одной записи на шаг"
    );
}

#[test]
fn what_is_still_on_when_the_task_shows_up_counts() {
    // кнопку M зажгли за объяснением и оставили: при задании она горит, и «горела» выполнено
    let mut class = Class::with_lesson(tour_lesson(), Regime::Practice);
    class.next().unwrap_err();
    class.answer_step(&[Some(0)]).unwrap();
    class.next().unwrap();
    let track = class.desk.track(0);
    class.act(Action::SetTrackMute { track, mute: true });
    assert_eq!(class.status(1, 14), "watching");
    class.open_task();
    assert_eq!((class.status(1, 14), class.status(1, 9)), ("ok", "watching"));
}

#[test]
fn a_step_left_before_its_task_showed_up_has_nothing_counted() {
    // урок закрыли на объяснении шага: что нажимали за ним, в отчёт выполненным не попадает
    let mut class = Class::with_lesson(tour_lesson(), Regime::Learn);
    class.answer_step(&[Some(0)]).unwrap();
    class.next().unwrap();
    let track = class.desk.track(0);
    class.act(Action::SetTrackMute { track, mute: true });
    class.act(Action::SetTrackMute { track, mute: false });
    class.finish("урок закрыт");
    assert_eq!(class.status(1, 14), "skipped");
    // до начала и после конца урока появление задания ничего не значит
    class.open_task();
    assert_eq!(class.log_types().last().map(String::as_str), Some("session_end"));
}

#[test]
fn with_a_lesson_pane_the_task_is_there_from_the_start_of_the_step() {
    // в уроке с панелью задание стоит рядом с объяснением: счёт идёт с начала шага
    let mut class = Class::new(Regime::Learn);
    assert!(class.run.task_open());
    class.desk.session.note("play");
    class.look();
    assert_eq!(class.status(0, 0), "ok");
    class.open_task();
    assert!(!class.log_types().contains(&"task_start".to_string()));
    // в уроке подсказками у шага без объяснений — тоже
    let text = changed("module: Проба", "module: Проба\nview: tour").replacen(
        "    slides:\n      - image: img/wave.png\n        text: Так запись выглядит на ленте.\n      - text: А это подпись без картинки.\n",
        "",
        1,
    );
    let mut class = Class::with_lesson(parse(&text).unwrap(), Regime::Learn);
    assert!(class.run.task_open());
    class.desk.session.note("play");
    class.look();
    assert_eq!(class.status(0, 0), "ok");
}

/// Занятие по уроку с парой «нажми и верни как было»; открыт шаг «Убери лишнее».
fn at_cut_with_a_return(regime: Regime) -> Class {
    let mut class = Class::with_lesson(parse(&lesson_with_a_return()).unwrap(), regime);
    class.answer_step(&[Some(0)]).unwrap();
    class.next().unwrap();
    assert_eq!(class.run.step().id, "cut");
    class
}

/// Что с проверкой шага «Убери лишнее» по её имени: статус, что сейчас, что нужно.
fn named(class: &Class, id: &str) -> (Status, String, String) {
    let check = class
        .run
        .checks_of("cut")
        .find(|check| check.id == id)
        .unwrap_or_else(|| panic!("проверки {id} нет"));
    (check.status, check.value.clone(), check.detail.clone())
}

#[test]
fn a_check_waits_for_the_check_it_names() {
    let mut class = at_cut_with_a_return(Regime::Learn);
    // кнопку M ещё не трогали: дорожка звучит, и простая проверка «не заглушена» выполнена сразу,
    // а «выключена обратно» выполненной не стоит — возвращать пока нечего
    assert_eq!(class.status(1, 9), "ok");
    assert_eq!(named(&class, "pressed").0, Status::Watching);
    assert_eq!(
        named(&class, "released"),
        (
            Status::Watching,
            "пока нет".to_string(),
            "сначала — «Кнопка M нажималась»".to_string()
        )
    );
    assert!(!class.run.can_advance());

    // нажали: первая выполнена, вторая смотрит уже на саму кнопку — та горит
    let track = class.desk.track(0);
    class.act(Action::SetTrackMute { track, mute: true });
    assert_eq!(named(&class, "pressed").0, Status::Ok);
    let released = named(&class, "released");
    assert_eq!(released.0, Status::Watching);
    assert_ne!(released.2, "сначала — «Кнопка M нажималась»");

    // отпустили: выполнены обе
    class.act(Action::SetTrackMute { track, mute: false });
    assert_eq!(
        (named(&class, "pressed").0, named(&class, "released").0),
        (Status::Ok, Status::Ok)
    );
}

#[test]
fn a_waiting_check_is_an_error_after_the_button_and_says_what_comes_first() {
    let mut class = at_cut_with_a_return(Regime::Learn);
    class.run.set_reference(Some(teacher_project()), Some(measure()));
    class.solve_cut_without_the_button();
    // всё сделано, кроме кнопки M: «Проверить» называет и «нажималась», и «обратно»
    let report = class.check(None);
    assert!(!report.ok);
    assert_eq!(named(&class, "pressed").0, Status::Fail);
    assert_eq!(
        named(&class, "released"),
        (
            Status::Fail,
            "пока нет".to_string(),
            "сначала — «Кнопка M нажималась»".to_string()
        )
    );
    let track = class.desk.track(0);
    class.act(Action::SetTrackMute { track, mute: true });
    class.act(Action::SetTrackMute { track, mute: false });
    class.save();
    assert!(class.check(None).ok);
    assert!(class.run.can_advance());
}

/// Занятие по уроку с перемешанными вариантами ответа.
fn shuffled(lesson: &Lesson, seed: u64) -> LessonSession {
    let setup = Setup {
        student: "Иван Петров".into(),
        regime: Regime::Practice,
        work_dir: WORK_DIR.into(),
        project_file: Some(Class::project_file()),
        shuffle: Some(seed),
    };
    LessonSession::new(lesson.clone(), setup)
}

/// Как стоят на экране варианты мини-теста первого шага.
fn step_quiz_order(run: &LessonSession) -> &[usize] {
    &run.steps()[0].quiz.as_ref().unwrap().items[0].order
}

#[test]
fn answer_options_stand_in_their_own_order_in_every_run() {
    // без зерна варианты стоят как в уроке
    let class = Class::new(Regime::Learn);
    let quiz = class.run.quiz().unwrap();
    assert_eq!(quiz.items[0].order, [0, 1, 2]);
    assert_eq!(class.run.step().quiz.as_ref().unwrap().items[0].order, [0, 1]);

    // с зерном порядок свой, но это те же варианты, каждый по разу; сами варианты и их номера —
    // как в уроке
    let lesson = common::lesson();
    let mut first_place = [0usize; 3];
    let mut orders = BTreeSet::new();
    for seed in 0..600u64 {
        let run = shuffled(&lesson, seed);
        let quiz = run.quiz().unwrap();
        let item = &quiz.items[0];
        assert_eq!(item.options, ["Громкость на слух", "Пик сигнала", "Длину файла"]);
        let mut sorted = item.order.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, [0, 1, 2], "зерно {seed}: {:?}", item.order);
        first_place[item.order[0]] += 1;
        orders.insert(item.order.clone());
        // то же зерно — тот же порядок
        assert_eq!(shuffled(&lesson, seed).quiz().unwrap().items[0].order, item.order);
    }
    assert_eq!(orders.len(), 6, "встречаются все шесть порядков");
    // верный вариант (в уроке он первый) стоит первым примерно в трети занятий, а не всегда
    for (option, count) in first_place.into_iter().enumerate() {
        assert!(
            (150..=250).contains(&count),
            "вариант {option} первым {count} раз из 600"
        );
    }
    // соседние зёрна (занятия, начатые с разницей в миллисекунду) дают разные порядки
    let neighbours: BTreeSet<Vec<usize>> = (START_MS as u64..START_MS as u64 + 10)
        .map(|seed| shuffled(&lesson, seed).quiz().unwrap().items[0].order.clone())
        .collect();
    assert!(neighbours.len() >= 4, "{neighbours:?}");

    // вопросы одного занятия перемешаны каждый по-своему: двое вариантов — тоже
    let swapped = (0..40u64)
        .filter(|seed| step_quiz_order(&shuffled(&lesson, *seed)) == [1, 0])
        .count();
    assert!((10..=30).contains(&swapped), "{swapped} из 40");
}

#[test]
fn answers_are_graded_by_the_numbers_of_the_lesson_whatever_the_order() {
    // зерно, с которым верный вариант мини-теста стоит на экране вторым
    let lesson = common::lesson();
    let seed = (0..u64::MAX)
        .find(|seed| step_quiz_order(&shuffled(&lesson, *seed)) == [1, 0])
        .unwrap();
    let desk = Desk::with_talk().0;
    let mut run = shuffled(&lesson, seed);
    run.start(&desk.world());
    // ученик выбрал «Пробелом»: в уроке это вариант 0, где бы он ни стоял на экране
    let quiz = run.answer_step_quiz(&desk.world(), &[Some(0)]).unwrap();
    let item = &quiz.items[0];
    assert_eq!(item.order, [1, 0]);
    assert_eq!(
        (item.chosen, item.answer, item.correct),
        (Some(0), Some(0), Some(true))
    );
    assert_eq!(quiz.correct, 1);
    // в логе — номера вариантов урока
    let event = run.events().last().unwrap();
    assert_eq!(event["type"], "quiz");
    assert_eq!(
        event["answers"],
        json!([{ "chosen": 0, "answer": 0, "correct": true }])
    );
}
