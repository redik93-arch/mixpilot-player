//! Курс «Звукоредактор» в окне: стартовый экран курса, как у страницы ученика. «Начать урок»
//! открывает урок в окне MixPilot Studio, а здесь остаётся строка об открытом уроке.

mod common;

use common::{courses_reply, signed_status, status_with, window, Test};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_student::link::{Call, Event, Request};
use serde_json::{json, Value};

/// Курс «Звукоредактор»: программа MixPilot Studio на месте, окна урока ещё не было.
fn studio() -> Value {
    status_with(json!({
        "mode": "editor", "home": false, "editor": true, "audio": null, "player": false, "mixer": false,
        "editorExe": { "path": "C:\\MixPilot\\tools\\editor\\mixpilot-editor.exe", "found": true },
        "editorRun": null,
    }))
}

/// То же состояние с изменениями.
fn with(mut status: Value, changes: Value) -> Value {
    for (key, value) in changes.as_object().unwrap() {
        status[key] = value.clone();
    }
    status
}

/// Окно MixPilot Studio с уроком: открыто (`exited` — `None`) или закрыто.
fn run(exited: Option<f64>) -> Value {
    json!({ "lessonId": "edit-1", "title": "Монтаж: склейка", "student": "Аня", "regime": "exam", "pid": 77,
            "startedAt": 1_765_000_000_000.0_f64, "exitedAt": exited, "exitCode": exited.map(|_| 0),
            "error": null })
}

/// Уроки программы: урок звукооператора и уроки курса «Звукоредактор» с модулем, у одного решение
/// преподавателя записано, у другого нет, один с ошибкой.
fn lessons_json() -> Value {
    json!([
        { "id": "probe-1", "title": "Пробный урок", "dir": "probe-1", "kind": "operator" },
        { "id": "edit-2", "title": "Громкость", "dir": "edit-2", "kind": "editor", "module": "1. Монтаж",
          "ownReference": true },
        { "id": "edit-1", "title": "Монтаж: склейка", "dir": "edit-1", "kind": "editor", "module": "1. Монтаж",
          "ownReference": false },
        { "id": "edit-bad", "title": "Урок с ошибкой", "dir": "edit-bad", "kind": "editor",
          "error": "шаг 1: нет проверок" },
    ])
}

fn lessons() -> Event {
    Event::Lessons(Ok(serde_json::from_value(lessons_json()).unwrap()))
}

/// Окно на стартовом экране курса, уроки получены.
fn at_course(status: Value) -> Test {
    let mut test = window(None);
    test.hello(status, Value::Null, Value::Null);
    assert_eq!(test.requests(), [Request::Lessons], "окно спросило уроки");
    test.arrive(vec![lessons()]);
    test
}

fn disabled(test: &Test, label: &str) -> bool {
    test.window.get_by_label(label).accesskit_node().is_disabled()
}

#[test]
fn a_lesson_opens_in_mixpilot_studio() {
    let mut test = at_course(studio());
    assert!(test.shows("MixPilot · Звукоредактор"));
    assert!(test.shows_part("Монтаж, запись и сведение в MixPilot Studio"));
    assert!(test.shows("MixPilot Studio на месте"));
    assert!(
        test.shows("MixPilot Studio: в порядке"),
        "огонёк в строке состояния"
    );
    assert!(!test.shows("пульт: нет"), "пульта у курса нет");
    // урок по умолчанию — первый без ошибки; решение преподавателя у него записано
    assert_eq!(test.window.state().form().editor_lesson, "edit-2");
    assert!(test.shows_part("Решение преподавателя записано"));
    assert!(test.shows("Обучение") && test.shows("Практика") && test.shows("Экзамен"));
    test.click("Экзамен");
    test.type_in("Аня");
    test.click("Начать урок");
    let sent = test.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["type"], "start");
    assert_eq!(sent[0]["lessonId"], "edit-2");
    assert_eq!(sent[0]["regime"], "exam");
    assert_eq!(sent[0]["student"], "Аня");
    assert!(sent[0].get("startState").is_none(), "пульта у курса нет");
    assert!(test.shows("Открываем MixPilot Studio…"));

    // программа открыла окно MixPilot Studio с уроком
    test.state(with(studio(), json!({ "editorRun": run(None) })), Value::Null);
    assert!(!test.shows("Открываем MixPilot Studio…"));
    assert!(test.shows_part("открыт урок «Монтаж: склейка» · Аня · с "));
    assert!(test.shows_part("MixPilot Studio уже открыт с уроком «Монтаж: склейка»"));
    assert!(
        disabled(&test, "Начать урок"),
        "второй урок, пока открыт первый, не начать"
    );

    // окно урока закрыли: можно начинать новый
    test.state(
        with(studio(), json!({ "editorRun": run(Some(1_765_000_600_000.0)) })),
        Value::Null,
    );
    assert!(test.shows_part("окно урока «Монтаж: склейка» (Аня) закрыто в "));
    assert!(!disabled(&test, "Начать урок"));
}

#[test]
fn the_window_remembers_the_regime() {
    let prefs = common::scratch("editor-regime").join("student.json");
    {
        let mut test = window(Some(prefs.clone()));
        test.hello(studio(), Value::Null, Value::Null);
        test.arrive(vec![lessons()]);
        test.click("Практика");
        test.type_in("Аня");
        test.click("Начать урок");
        assert_eq!(test.sent()[0]["regime"], "practice");
    }
    let mut test = window(Some(prefs));
    test.hello(studio(), Value::Null, Value::Null);
    test.arrive(vec![lessons()]);
    assert_eq!(test.window.state().form().regime.word(), "practice");
}

#[test]
fn an_editor_that_did_not_start_says_why() {
    let mut test = at_course(studio());
    test.type_in("Аня");
    test.click("Начать урок");
    test.sent();
    let failed = json!({ "lessonId": "edit-2", "title": "Громкость", "student": "Аня", "regime": "learn",
                         "pid": null, "startedAt": 1_765_000_000_000.0_f64, "exitedAt": null, "exitCode": null,
                         "error": "файл не найден" });
    test.state(with(studio(), json!({ "editorRun": failed })), Value::Null);
    assert!(test.shows("MixPilot Studio не запустился: файл не найден"));
    assert!(!disabled(&test, "Начать урок"), "можно попробовать снова");
}

#[test]
fn without_the_editor_program_the_course_waits() {
    let status = with(
        studio(),
        json!({ "editorExe": { "path": "C:\\MixPilot\\tools\\editor\\mixpilot-editor.exe", "found": false } }),
    );
    let mut test = at_course(status);
    assert!(test.shows("программы MixPilot Studio нет"));
    assert!(test.shows("MixPilot Studio (нет программы): нет"));
    assert!(
        test.shows_part("Программы MixPilot Studio нет: C:\\MixPilot\\tools\\editor\\mixpilot-editor.exe")
    );
    test.type_in("Аня");
    assert!(disabled(&test, "Начать урок"));
}

#[test]
fn the_teacher_reads_how_to_record_a_solution() {
    let mut test = at_course(studio());
    // раздел свёрнут, пока его не открыли; как записать решение, рассказано в нём
    assert!(!test.shows_part("Решение записывают в самом MixPilot Studio"));
    test.click("Преподаватель");
    assert!(test.shows("Решение преподавателя"));
    assert!(test.shows_part("«Урок» → «Преподавателю: записать решение…»"));
    assert!(!test.shows_part("Studio спросит PIN преподавателя"));
    test.state(with(studio(), json!({ "teacherPin": true })), Value::Null);
    assert!(test.shows_part("Studio спросит PIN преподавателя"));
    assert_eq!(test.requests(), [], "программу раздел ни о чём не просит");
    test.click("Преподаватель");
    assert!(!test.shows_part("Решение записывают в самом MixPilot Studio"));
    // у другого урока решения нет: экран говорит, чем это грозит ученику
    test.window.get_by_role(egui::accesskit::Role::ComboBox).click();
    test.window.run_steps(3);
    test.click("1. Монтаж · Монтаж: склейка");
    assert_eq!(test.window.state().form().editor_lesson, "edit-1");
    assert!(test.shows_part("Решения преподавателя нет: проверки «как у преподавателя» не посчитаются"));
}

#[test]
fn course_tasks_pick_an_editor_lesson() {
    let mut test = window(None);
    let status = with(signed_status(Some(("u-1", "Аня Смирнова"))), studio_changes());
    test.hello(status, Value::Null, Value::Null);
    let asked = test.requests();
    assert!(asked.contains(&Request::Courses), "{asked:?}");
    test.arrive(vec![lessons(), courses_reply()]);
    assert!(test.shows("Задания из курсов MChat"));
    assert_eq!(test.window.state().form().editor_lesson, "edit-2");
    test.click("Выбрать: Монтаж: склейка");
    assert_eq!(test.window.state().form().editor_lesson, "edit-1");
    assert!(test.shows("выбран ниже"));
    // сданный урок звукооператора остаётся в списке заданий курса
    assert!(test.shows("сдано 5 декабря"));
    // ученик — тот, кто вошёл: «Начать урок» без имени с экрана
    test.click("Начать урок");
    let sent = test.sent();
    assert_eq!(sent[0]["lessonId"], "edit-1");
    assert_eq!(sent[0]["student"], "Аня Смирнова");
}

/// Изменения состояния, которые делают из него курс «Звукоредактор».
fn studio_changes() -> Value {
    let studio = studio();
    json!({
        "mode": studio["mode"], "home": false, "editor": true, "audio": null, "player": false, "mixer": false,
        "editorExe": studio["editorExe"], "editorRun": null,
    })
}

#[test]
fn the_course_goes_to_the_page_when_asked() {
    let mut test = at_course(with(studio(), json!({ "windows": 1 })));
    test.click("открой его на странице в браузере");
    assert_eq!(test.requests(), [Request::Call(Call::OpenPage)]);
    assert!(test.shows_part("По твоей просьбе курс «Звукоредактор» на этот раз ведёт страница ученика"));
    test.arrive(vec![Event::Done(Request::Call(Call::OpenPage), Ok(Value::Null))]);
    test.state(with(studio(), json!({ "windows": 2 })), Value::Null);
    assert!(
        test.window.state().quitting(),
        "страница подключилась — окно уступает ей курс"
    );
}
