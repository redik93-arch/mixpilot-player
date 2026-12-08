//! Курс «Звукоредактор» в окне: стартовый экран курса, как у страницы ученика. В MixPilot Studio
//! «Начать урок» открывает урок в окне редактора, а здесь остаётся строка об открытом уроке; в
//! REAPER — огни REAPER и инспектора, эталон преподавателя с PIN и пробы стенда.

mod common;

use common::{courses_reply, signed_status, status_with, window, Test};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_student::link::{Call, EditorCall, Event, Request};
use mixpilot_student::model::Setting;
use serde_json::{json, Value};

/// Курс «Звукоредактор» в MixPilot Studio: программа редактора на месте, окна урока ещё не было.
fn studio() -> Value {
    status_with(json!({
        "mode": "editor", "home": false, "editor": true, "audio": null, "player": false, "mixer": false,
        "editorApp": "native",
        "editorExe": { "path": "C:\\MixPilot\\tools\\editor\\mixpilot-editor.exe", "found": true },
        "editorRun": null,
    }))
}

/// Курс «Звукоредактор» в REAPER: REAPER отвечает, инспектор пишет снимки.
fn reaper() -> Value {
    status_with(json!({
        "mode": "editor", "home": false, "editor": true, "audio": null, "player": true, "mixer": false,
        "editorApp": "reaper",
        "inspector": { "file": "C:\\REAPER\\MixPilot\\state.json", "ageSeconds": 1.6, "alive": true, "seq": 42,
                       "reaper": "7.27", "buildMs": 12, "error": null },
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

/// Уроки программы: урок звукооператора и уроки курса «Звукоредактор» с модулем, у одного эталон
/// REAPER, у другого решение для MixPilot Studio, один с ошибкой.
fn lessons_json() -> Value {
    json!([
        { "id": "probe-1", "title": "Пробный урок", "dir": "probe-1", "kind": "operator" },
        { "id": "edit-2", "title": "Громкость", "dir": "edit-2", "kind": "editor", "module": "1. Монтаж",
          "reference": false, "ownReference": true },
        { "id": "edit-1", "title": "Монтаж: склейка", "dir": "edit-1", "kind": "editor", "module": "1. Монтаж",
          "reference": true, "ownReference": false },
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
    assert!(test.shows("свой редактор на месте"));
    assert!(
        test.shows("свой редактор: в порядке"),
        "огонёк в строке состояния"
    );
    assert!(!test.shows("пульт: нет"), "пульта у курса нет");
    assert!(test.shows("MixPilot Studio"));
    assert!(test.shows("вернуть REAPER"));
    // урок по умолчанию — первый без ошибки; у него решение для своего редактора записано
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
    assert!(
        disabled(&test, "вернуть REAPER"),
        "редактор не меняют посреди урока"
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
    assert!(test.shows("редактор не запустился: файл не найден"));
    assert!(!disabled(&test, "Начать урок"), "можно попробовать снова");
}

#[test]
fn without_the_editor_program_the_course_waits() {
    let status = with(
        studio(),
        json!({ "editorExe": { "path": "C:\\MixPilot\\tools\\editor\\mixpilot-editor.exe", "found": false } }),
    );
    let mut test = at_course(status);
    assert!(test.shows("программы своего редактора нет"));
    assert!(test.shows("свой редактор (нет программы): нет"));
    assert!(
        test.shows_part("Программы MixPilot Studio нет: C:\\MixPilot\\tools\\editor\\mixpilot-editor.exe")
    );
    test.type_in("Аня");
    assert!(disabled(&test, "Начать урок"));
}

#[test]
fn the_course_switches_to_reaper_and_back() {
    let mut test = at_course(studio());
    test.click("вернуть REAPER");
    assert_eq!(
        test.requests(),
        [Request::Setting(Setting::EditorApp, "reaper".into())]
    );
    assert!(test.shows_part("переключаю…"));
    test.arrive(vec![Event::Saved(Ok(()))]);
    test.state(reaper(), Value::Null);
    // у уроков в REAPER свои названия: окно спрашивает их заново
    assert_eq!(test.requests(), [Request::Lessons]);
    test.arrive(vec![lessons()]);
    assert!(test.shows_part("Монтаж, запись и сведение в REAPER"));
    assert!(test.shows("REAPER по OSC отвечает"));
    assert!(test.shows("инспектор проекта работает · снимок № 42, 2 с назад, сборка 12 мс"));
    assert!(test.shows("REAPER 7.27"));
    assert!(test.shows("REAPER: в порядке") && test.shows("инспектор: в порядке"));
    assert!(test.shows("работать в MixPilot Studio"));
    // у выбранного урока эталона для REAPER нет
    assert!(test.shows_part("Эталон этого урока не записан"));
    assert!(test.shows_part("Приложение скопирует шаблон урока в твою папку"));

    // инспектор замолчал
    let silent = with(
        reaper(),
        json!({ "inspector": { "file": null, "ageSeconds": 31.2, "alive": false, "seq": 42 } }),
    );
    test.state(silent, Value::Null);
    assert!(test.shows("инспектор проекта молчит 31 с"));
    assert!(test.shows("инспектор (молчит 31 с): нет"));
    assert!(test.shows("Снимков проекта нет."));
    assert!(test.shows_part("Без инспектора галочки не обновятся"));

    test.click("работать в MixPilot Studio");
    assert_eq!(
        test.requests(),
        [Request::Setting(Setting::EditorApp, "native".into())]
    );
}

#[test]
fn the_teacher_records_a_reference_with_the_pin() {
    let mut test = at_course(with(reaper(), json!({ "teacherPin": true })));
    test.click("Преподаватель (PIN)");
    assert!(test.shows("PIN преподавателя"), "раздел закрыт PIN-кодом");
    test.type_in("1234");
    test.click("Ок");
    assert!(test.shows("Эталон урока"));
    // у выбранного урока эталона ещё нет
    test.click("Сохранить как эталон «Громкость»");
    assert!(test.shows("Записать проект, открытый сейчас в REAPER, как эталон урока «Громкость»?"));
    test.click("Записать эталон");
    let reference = EditorCall::Reference {
        lesson: "edit-2".into(),
        pin: "1234".into(),
    };
    assert_eq!(test.requests(), [Request::Editor(reference.clone())]);
    assert!(test.shows("Записываем эталон…"));
    test.arrive(vec![Event::Done(
        Request::Editor(reference.clone()),
        Ok(json!({ "ok": true, "notes": ["проект сохранён", "рендер измерен: −16,2 LUFS"], "ms": 2300 })),
    )]);
    assert!(test.shows("• рендер измерен: −16,2 LUFS"));
    assert_eq!(test.requests(), [Request::Lessons], "у урока теперь эталон");
    // эталон есть: кнопка его перезаписывает, и окно предупреждает об этом
    let mut recorded: Value = serde_json::to_value(lessons_json()).unwrap();
    recorded[1]["reference"] = json!(true);
    test.arrive(vec![Event::Lessons(
        Ok(serde_json::from_value(recorded).unwrap()),
    )]);
    test.click("Перезаписать эталон «Громкость»");
    assert!(test.shows_part("как эталон урока «Громкость»? Прежний эталон будет заменён."));

    // PIN сменили: программа его не приняла — окно забывает его и спросит снова
    test.click("Записать эталон");
    test.requests();
    test.arrive(vec![Event::Done(
        Request::Editor(reference),
        Err("неверный PIN преподавателя".into()),
    )]);
    assert!(test.shows("неверный PIN преподавателя"));
    test.click("Перезаписать эталон «Громкость»");
    assert!(test.shows("PIN преподавателя"), "PIN спрашивают заново");
    test.click("Отмена");
    assert!(!test.shows("PIN преподавателя"));
    assert_eq!(test.requests(), [], "без PIN ничего не ушло");
}

#[test]
fn the_render_probe_compares_reaper_and_mixpilot() {
    let mut test = at_course(reaper());
    test.click("Пробы стенда");
    test.click("Рендер-проба");
    assert_eq!(test.requests(), [Request::Editor(EditorCall::Render)]);
    assert!(test.shows("Рендерим и измеряем…"));
    let probe = json!({
        "reaper": { "ok": true, "path": "C:/students/_probe/render.wav", "exists": true, "ms": 812,
                    "action": 42230, "actionText": "Render project",
                    "measure": { "lufsI": -16.24, "truePeak": -1.13, "peak": -1.32, "duration": 30.5 } },
        "ours": { "lufsIntegrated": -16.31, "truePeakDb": -1.02, "samplePeakDb": -1.32, "clipRuns": 0,
                  "clippedSamples": 0, "leadingSilence": 0.2, "trailingSilence": 0.4, "noiseFloorDb": -70.4,
                  "loudnessRange": 5.5, "lufsShortTermMax": -12.3, "format": { "duration": 30.5 } },
        "totalMs": 1500,
    });
    test.arrive(vec![Event::Done(Request::Editor(EditorCall::Render), Ok(probe))]);
    assert!(test.shows("Громкость, LUFS-I"));
    assert!(
        test.shows("−16.2") && test.shows("−16.3"),
        "REAPER и MixPilot рядом"
    );
    assert!(test.shows("−1.1") && test.shows("−1.0"));
    assert!(test.shows_part("по анализатору MixPilot: 0 (0 отсч.) / 0.20 с и 0.40 с / −70.4 дБFS / 5.5 LU"));
    assert!(test.shows_part("рендер 812 мс, всего 1500 мс · действие 42230 «Render project»"));
    // снимок — короткая проба, ответ не показывается
    test.click("Снимок сейчас");
    assert_eq!(test.requests(), [Request::Editor(EditorCall::Snapshot)]);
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

/// Изменения состояния, которые делают из него курс «Звукоредактор» в MixPilot Studio.
fn studio_changes() -> Value {
    let studio = studio();
    json!({
        "mode": studio["mode"], "home": false, "editor": true, "audio": null, "player": false, "mixer": false,
        "editorApp": "native", "editorExe": studio["editorExe"], "editorRun": null,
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
