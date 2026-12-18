//! Урок курса «Звукоредактор» в REAPER в окне, как у страницы ученика: шаг с экскурсией и
//! заданием, проверки, кнопки «Проверить», «Подсказка», «Показать решение», «Дальше», мини-тест
//! шага, результат рядом с эталоном и прослушивание, раздел преподавателя, лента проекта; в конце
//! — тест, итог по шагам и отчёт. Урок здесь выдуманный: настоящие уроки в репозиторий не идут.

mod common;

use common::reaper_lesson::{lesson, project, quiz, reaper, session, step};
use common::{scratch, window, window_sized, Test};
use egui::Vec2;
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_student::link::{EditorCall, Event, Picture, Request};
use serde_json::{json, Value};
use std::path::PathBuf;

/// Окно с идущим уроком; что окно попросило сразу (картинки экскурсии), забыто.
fn in_lesson(status: Value, lesson: Value, session: Value) -> Test {
    let mut test = window(None);
    test.hello(status, lesson, session);
    test.requests();
    test
}

/// То же в окне своего размера и масштаба.
fn in_lesson_sized(status: Value, lesson: Value, session: Value, size: Vec2, scale: f32) -> Test {
    let mut test = window_sized(None, size, scale);
    test.hello(status, lesson, session);
    test.requests();
    test
}

/// Набрать PIN в окне «PIN преподавателя»: поле PIN — поле пароля.
fn type_pin(test: &mut Test, pin: &str) {
    let field = || egui::accesskit::Role::PasswordInput;
    test.window.get_by_role(field()).focus();
    test.window.run_steps(2);
    test.window.get_by_role(field()).type_text(pin);
    test.window.run_steps(3);
}

/// Сколько в окне надписей и кнопок с таким текстом.
fn count(test: &Test, label: &str) -> usize {
    test.window.get_all_by_label(label).count()
}

fn disabled(test: &Test, label: &str) -> bool {
    test.window.get_by_label(label).accesskit_node().is_disabled()
}

/// Щёлкнуть по первой (`last` — по последней) из одинаково подписанных кнопок: сначала
/// прокрутить к ней — результат под карточкой шага бывает ниже края прокрутки.
fn click_one(test: &mut Test, label: &str, last: bool) {
    let index = if last {
        test.window.get_all_by_label(label).count() - 1
    } else {
        0
    };
    test.window
        .get_all_by_label(label)
        .nth(index)
        .unwrap()
        .scroll_to_me();
    test.window.run_steps(2);
    test.window.get_all_by_label(label).nth(index).unwrap().hover();
    test.window.run_steps(2);
    test.window.get_all_by_label(label).nth(index).unwrap().click();
    test.window.run_steps(3);
}

/// Ответ программы на кнопку урока.
fn answer(call: EditorCall, result: Value) -> Event {
    Event::Done(
        Request::Editor(call),
        Ok(json!({ "ok": true, "result": result, "session": null })),
    )
}

/// Картинка 4×3 одного цвета.
fn picture() -> Picture {
    Picture {
        size: [4, 3],
        rgba: [90, 140, 200, 255].repeat(12),
    }
}

#[test]
fn a_reaper_lesson_runs_in_the_window() {
    let mut test = window(None);
    test.hello(
        reaper(json!({})),
        lesson(json!({})),
        session("learn", 0, json!({})),
    );
    assert_eq!(
        count(&test, "Края записи"),
        2,
        "шаг в строке шагов и заголовок шага"
    );
    assert!(test.shows("Шаг 1 из 3 · Обучение · 1. Монтаж"));
    assert!(
        test.shows_some("Аня") && test.shows_some("Монтаж: склейка"),
        "путь в верхней строке"
    );
    assert!(test.shows("обучение · шаг 1 из 3"));
    assert!(test.shows("Начало у маркера «начало»"));
    assert!(test.shows("Без тишины в конце · мягкая"));
    assert!(test.shows("Теория к шагу"));
    assert!(test.shows("Учимся резать речь."), "описание урока на первом шаге");
    assert!(test.shows_part("Найди начало речи."), "задание шага");
    assert!(!test.shows("Фейд на входе"), "проверки других шагов не видны");
    assert!(
        disabled(&test, "Дальше →"),
        "в «Обучении» дальше только после зелёных проверок"
    );
    assert!(
        disabled(&test, "Показать решение"),
        "решение — после неудачных проверок"
    );
    assert!(!test.shows(
        "Урок курса «Звукоредактор» в REAPER пока ведёт страница ученика в браузере: там всё как раньше."
    ));

    // экскурсия: окно попросило картинку, картинка пришла
    let requests = test.requests();
    assert!(
        requests.contains(&Request::Image("/api/theory/edit-1/img/edges.png".into())),
        "{requests:?}"
    );
    test.arrive(vec![Event::Image(
        "/api/theory/edit-1/img/edges.png".into(),
        Ok(picture()),
    )]);
    assert!(test.shows("картинка 1 из 2 · щелчок по картинке — крупно"));
    assert!(test.shows("Край элемента — окно в файл."));
    test.click("следующая →");
    assert!(test.shows("Второй слайд: правый край."));
    assert!(test.requests().is_empty(), "картинку второй раз не просят");

    // «Проверить»: программа снимает проект и выносит вердикты
    test.click("Проверить");
    assert_eq!(test.requests(), [Request::Editor(EditorCall::Check)]);
    assert!(test.shows("Проверяем…"));
    test.arrive(vec![answer(EditorCall::Check, Value::Null)]);
    test.state(
        reaper(json!({})),
        session(
            "learn",
            0,
            json!({ "lastMessage": "Пока не всё: начало далеко от маркера." }),
        ),
    );
    assert!(test.shows("Проверить"));
    assert!(test.shows("Пока не всё: начало далеко от маркера."));

    // подсказки: пока есть — в список, кончились — теория шага
    test.click("Подсказка (2)");
    assert_eq!(test.requests(), [Request::Editor(EditorCall::Hint)]);
    test.arrive(vec![answer(
        EditorCall::Hint,
        json!({ "text": "Наведи мышь на край.", "kind": "hint" }),
    )]);
    let mut shown = session("learn", 0, json!({}));
    shown["steps"][0]["hintsShown"] = json!(["Наведи мышь на край."]);
    test.state(reaper(json!({})), shown);
    assert!(test.shows("Подсказки"));
    assert!(test.shows("Наведи мышь на край."));
    assert!(test.shows("Подсказка (1)"));
    test.click("Подсказка (1)");
    test.requests();
    test.arrive(vec![answer(
        EditorCall::Hint,
        json!({ "text": "# Края\nЭлемент — окно в файл.", "kind": "theory", "theory": "edges.md" }),
    )]);
    assert!(
        test.shows("Элемент — окно в файл."),
        "теория открылась поверх урока"
    );
    test.click("Закрыть");
    test.arrive(vec![answer(
        EditorCall::Hint,
        json!({ "text": "Подсказок больше нет.", "kind": "none" }),
    )]);
    assert!(test.shows("Подсказок больше нет."));
    test.click("закрыть");
    assert!(!test.shows("Подсказок больше нет."));

    // теория к проверке
    test.click("Теория к шагу");
    assert_eq!(
        test.requests(),
        [Request::Theory {
            lesson: "edit-1".into(),
            file: "edges.md".into()
        }]
    );
}

#[test]
fn practice_asks_before_red_checks_and_the_step_quiz_comes_first() {
    let status = reaper(json!({}));
    let mut test = in_lesson(
        status.clone(),
        lesson(json!({})),
        session("practice", 0, json!({ "canAdvance": true })),
    );
    test.click("Дальше →");
    assert!(
        test.shows("Есть невыполненные проверки"),
        "окно спрашивает, идти ли"
    );
    assert!(test.requests().is_empty());
    test.click("Остаться");
    assert!(!test.shows("Есть невыполненные проверки"));
    test.click("Дальше →");
    test.click("Идти дальше");
    let next = EditorCall::Next {
        force: false,
        pin: None,
    };
    assert_eq!(test.requests(), [Request::Editor(next.clone())]);
    assert!(
        disabled(&test, "Дальше →"),
        "пока программа не ответила, второй раз не нажать"
    );
    test.arrive(vec![answer(next, Value::Null)]);

    // второй шаг: проверки зелёные, но сначала мини-тест
    test.state(
        status.clone(),
        session("practice", 1, json!({ "canAdvance": true })),
    );
    assert!(test.shows("Шаг 2 из 3 · Практика · 1. Монтаж"));
    test.click("Дальше →");
    assert!(test.requests().is_empty(), "дальше — после теста");
    assert!(test.shows("Мини-тест по шагу"));
    assert!(disabled(&test, "Ответить"), "на всё ещё не ответили");
    test.click("Чтобы не щёлкало");
    test.click("Ответить");
    let quiz_call = EditorCall::Quiz {
        step: Some("fade".into()),
        answers: vec![Some(0)],
    };
    assert_eq!(test.requests(), [Request::Editor(quiz_call.clone())]);
    test.arrive(vec![answer(quiz_call, Value::Null)]);
    let mut answered = session("practice", 1, json!({ "canAdvance": true }));
    answered["steps"][1]["quiz"] = quiz(true);
    test.state(status, answered);
    assert!(test.shows("Мини-тест: 1 из 1"));
    assert!(test.shows("ответ: Чтобы не щёлкало"));
    assert!(test.shows("Резкий край щёлкает."));
    // тест уже позади: «Дальше» одна — в закреплённой строке кнопок, окно не спрашивает
    let next = test.window.get_all_by_label("Дальше →").count();
    assert_eq!(next, 1, "только строка кнопок под шагом");
    test.click("Дальше →");
    test.window.run_steps(3);
    assert_eq!(
        test.requests(),
        [Request::Editor(EditorCall::Next {
            force: false,
            pin: None
        })]
    );
}

#[test]
fn the_project_ribbon_follows_reaper_and_seeks_it() {
    let mut test = in_lesson(
        reaper(json!({})),
        lesson(json!({})),
        session("learn", 0, json!({})),
    );
    assert!(test.shows("Снимка проекта ещё нет."));
    test.message(project());
    assert!(test.shows("Лента проекта — edit-1"));
    assert!(test.shows("edit-1 *"), "несохранённый проект со звёздочкой");
    assert!(test.shows("1 дорожка · 1 элемент · 0:12 · 48000 Гц"));
    assert!(test.shows("■ стоп 0:02,0"));
    assert!(test.shows("последнее действие: Подрезка края"));
    assert!(test.shows("1. Речь · FX: ReaEQ"));
    assert!(test.shows_part("Рендер: WAV · 48000 Гц · каналов 2 · весь проект"));
    assert!(test.shows_part("Пунктир — элементы эталона преподавателя"));
    test.click("▶ играть");
    assert_eq!(test.sent(), [json!({ "type": "transport", "action": "play" })]);
    // щелчок по ленте — перемотка REAPER: лента длиной в проект, 12 с, её середина — 6 с
    let canvas = test.window.get_by_label("Лента проекта").rect();
    test.press(canvas.center());
    let sent = test.sent();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(
        (&sent[0]["type"], &sent[0]["action"]),
        (&json!("transport"), &json!("seek"))
    );
    let pos = sent[0]["pos"].as_f64().unwrap();
    assert!((pos - 6.0).abs() < 0.1, "середина ленты длиной 12 с: {pos}");
    test.click("эталон");
    assert!(test.sent().is_empty(), "призрак эталона — только на экране");
    test.click("Лента проекта — edit-1");
    assert!(
        !test.shows("1 дорожка · 1 элемент · 0:12 · 48000 Гц"),
        "лента свёрнута"
    );
    assert_eq!(
        count(&test, "копировать"),
        2,
        "пути на месте: папка и запись урока"
    );
    test.click("Лента проекта — edit-1");
    assert!(test.shows("1 дорожка · 1 элемент · 0:12 · 48000 Гц"));
}

#[test]
fn reaper_silence_and_a_foreign_project_are_told_above_the_step() {
    let mut silent = session("learn", 0, json!({}));
    silent["project"]["alive"] = json!(false);
    let mut test = in_lesson(reaper(json!({})), lesson(json!({})), silent);
    assert!(test.shows("Инспектор проекта молчит."));
    assert!(disabled(&test, "Проверить"));
    assert!(test.shows("Лента проекта (снимков нет)"));

    let mut foreign = session("learn", 0, json!({}));
    foreign["project"]["active"] = json!(false);
    foreign["project"]["openName"] = json!("чужой");
    test.state(reaper(json!({})), foreign);
    assert!(test.shows("В REAPER открыт другой проект"));
    assert!(test.shows_part("(«чужой»)"));
    assert!(disabled(&test, "Проверить"));
    test.click("Мой проект");
    assert_eq!(test.requests(), [Request::Editor(EditorCall::Back)]);
}

#[test]
fn the_result_sits_next_to_the_reference_and_plays_in_the_window() {
    let measure = |lufs: f64, peak: f64, lead: f64| {
        json!({ "lufs": lufs, "truePeak": peak, "peak": peak - 0.3, "clips": 0, "clicks": 1, "leadingSilence": lead,
                "trailingSilence": 1.5 + lead, "duration": 12.0 + lead, "noiseFloor": -61.0 + lead, "lra": 4.2 + lead })
    };
    let changes = json!({
        "result": { "file": "C:\\Ученики\\Аня\\Аня-edit-1.wav", "name": "Аня-edit-1.wav", "measure": measure(-16.04, -1.2, 0.25),
                    "at": "2026-12-08T10:00:00.000Z", "stale": true },
        "reference": { "available": true, "wav": true, "measure": measure(-15.9, -1.0, 0.0) },
        "target": { "lufs": -16, "truePeak": -1 },
    });
    let mut test = in_lesson(reaper(json!({})), lesson(json!({})), session("learn", 2, changes));
    assert!(test.shows("Результат"));
    assert!(test.shows("Аня-edit-1.wav · проект менялся после рендера — нажми «Проверить» ещё раз"));
    assert_eq!(count(&test, "−16,0 LUFS"), 2, "у ученика и цель");
    assert!(test.shows("−15,9 LUFS") && test.shows("−1,2 dBTP"));
    assert_eq!(count(&test, "−1,0 dBTP"), 2, "эталон и цель");
    assert!(test.shows("250 мс") && test.shows("1,75 с") && test.shows("4,5 LU"));
    assert!(
        test.shows("0 мс") && test.shows("1,50 с") && test.shows("4,2 LU"),
        "у эталона"
    );
    assert!(test.shows("Громкость −16 LUFS · по результату"));
    assert!(test.shows("−16 ± 1 LUFS · после «Проверить»"));
    assert!(test.shows("Твой файл") && test.shows("Эталон преподавателя"));

    // послушать свой файл: окно скачивает его и играет
    click_one(&mut test, "▶ слушать", false);
    let requests = test.requests();
    let [Request::Clip { path, to }] = requests.as_slice() else {
        panic!("окно не попросило файл: {requests:?}");
    };
    assert_eq!(path, "/api/editor/result?v=2026-12-08T10%3A00%3A00.000Z");
    assert!(to.ends_with("result.wav"));
    assert!(test.shows("загружаю…"));
    let wav = silence(&scratch("listen"), 2.0);
    test.arrive(vec![Event::Clip(path.clone(), Ok(wav))]);
    assert!(test.shows("■ стоп"), "играет");
    assert!(test.shows("0:00 / 0:02"));
    test.click("■ стоп");
    assert_eq!(test.window.get_all_by_label("▶ слушать").count(), 2);

    // эталон по своему адресу
    click_one(&mut test, "▶ слушать", true);
    let requests = test.requests();
    assert!(
        matches!(requests.as_slice(), [Request::Clip { path, .. }] if path == "/media/edit-1/reference"),
        "{requests:?}"
    );
    // файла нет — так и сказано
    test.arrive(vec![Event::Clip(
        "/media/edit-1/reference".into(),
        Err("файла нет: его ещё не записали".into()),
    )]);
    assert!(test.shows("Не играет: файла нет: его ещё не записали"));
}

/// Тишина на `seconds` секунд: WAV 48 кГц, 16 бит, моно.
fn silence(dir: &std::path::Path, seconds: f64) -> PathBuf {
    let frames = (48_000.0 * seconds) as u32;
    let data = frames * 2;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&48_000u32.to_le_bytes());
    bytes.extend_from_slice(&96_000u32.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data.to_le_bytes());
    bytes.resize(bytes.len() + data as usize, 0);
    let file = dir.join("silence.wav");
    std::fs::write(&file, bytes).unwrap();
    file
}

#[test]
fn the_teacher_skips_a_step_and_records_the_reference() {
    let status = reaper(json!({ "teacherPin": true }));
    let mut test = in_lesson(status, lesson(json!({})), session("exam", 0, json!({})));
    assert!(!test.shows("Подсказка (2)"), "на экзамене подсказок нет");
    assert!(!test.shows("Показать решение"));
    assert!(!test.shows("Теория к шагу"));
    test.click("Преподаватель (PIN)");
    assert!(test.shows("PIN преподавателя"));
    type_pin(&mut test, "4321");
    test.click("Ок");
    assert!(test.shows("Пропустить шаг"));
    assert!(test.shows("экзамен: у ученика нет подсказок, теории и решения"));
    assert!(test.shows_part("Эталон: записан, с рендером."));
    test.click("Пропустить шаг");
    assert_eq!(
        test.requests(),
        [Request::Editor(EditorCall::Next {
            force: true,
            pin: Some("4321".into())
        })]
    );
    test.arrive(vec![answer(
        EditorCall::Next {
            force: true,
            pin: Some("4321".into()),
        },
        Value::Null,
    )]);
    test.click("Показать решение сейчас");
    assert_eq!(
        test.requests(),
        [Request::Editor(EditorCall::Solution {
            force: true,
            pin: Some("4321".into())
        })]
    );
    test.arrive(vec![answer(
        EditorCall::Solution {
            force: true,
            pin: Some("4321".into()),
        },
        json!("Эталон открыт во вкладке «reference» рядом."),
    )]);
    assert!(test.shows("Эталон открыт во вкладке «reference» рядом."));
    test.click("Перезаписать эталон");
    assert!(test.shows("Записать эталон"), "окно спрашивает, записать ли");
    test.click("Записать эталон");
    assert_eq!(
        test.requests(),
        [Request::Editor(EditorCall::Reference {
            lesson: "edit-1".into(),
            pin: "4321".into()
        })]
    );
    assert!(test.shows("Записываем эталон…"));
    test.arrive(vec![Event::Done(
        Request::Editor(EditorCall::Reference {
            lesson: "edit-1".into(),
            pin: "4321".into(),
        }),
        Ok(json!({ "ok": true, "notes": ["проект сохранён", "рендер измерен"], "ms": 900 })),
    )]);
    assert!(test.shows("• рендер измерен"));
    test.click("Закончить урок");
    test.click("Закончить");
    assert_eq!(test.sent(), [json!({ "type": "finish" })]);
}

#[test]
fn the_screencast_opens_in_the_browser_and_paths_can_be_copied() {
    let mut info = lesson(json!({ "screencast": "/media/edit-1/screencast" }));
    info["steps"][0]["screencast"] = json!({ "from": 12, "to": 30 });
    let mut test = in_lesson(reaper(json!({})), info, session("learn", 0, json!({})));
    test.click("▶ фрагмент шага 0:12–0:30");
    assert_eq!(
        *test.opened.borrow(),
        ["http://127.0.0.1:3000/media/edit-1/screencast#t=12,30"]
    );
    assert!(test.shows("C:\\Ученики\\Аня"), "папка урока");
    assert!(test.shows("edit-1.rpp"));
    assert!(test.shows("C:\\Уроки\\edit-1\\speech.wav"), "запись урока");
    test.window.get_all_by_label("копировать").next().unwrap().click();
    test.window.run_steps(3);
    assert!(test.shows("скопировано"));
}

#[test]
fn the_finished_lesson_asks_the_quiz_before_the_report() {
    let mut steps = vec![
        step("edges", "Края записи", "done"),
        step("fade", "Фейды", "done"),
        step("render", "Готовый файл", "done"),
    ];
    steps[0]["passed"] = json!(true);
    steps[0]["attempts"] = json!(3);
    steps[0]["hintsShown"] = json!(["Наведи мышь на край."]);
    steps[0]["seconds"] = json!(400);
    steps[1]["forced"] = json!(true);
    steps[2]["seconds"] = json!(325);
    let finished = |answered: bool| {
        session(
            "practice",
            2,
            json!({ "status": "finished", "steps": steps.clone(), "quiz": quiz(answered),
                    "reportFile": "C:\\Ученики\\Аня\\отчёт.html" }),
        )
    };
    let status = reaper(json!({ "session": "finished" }));
    let mut test = in_lesson(status.clone(), lesson(json!({})), finished(false));
    assert!(test.shows("Урок закончен"));
    assert!(test.shows("шагов зачтено 1 из 3"));
    assert!(test.shows("Аня · Практика · 1. Монтаж"));
    assert!(test.shows("из 4 проверок · 12 мин 5 с"));
    assert!(test.shows("Края записи · проверок 3 · подсказок 1"));
    assert!(test.shows("Фейды · пропущен преподавателем"));
    assert!(test.shows("Готовый файл · не зачтён"));
    assert!(test.shows("Небольшой тест по уроку"));
    assert!(test.shows("1 вопрос · по одному верному ответу · разбор после ответа"));
    assert!(test.shows("Сначала тест — потом отчёт."));
    assert!(disabled(&test, "Открыть отчёт"));
    test.click("Чтобы не щёлкало");
    test.click("Ответить");
    assert_eq!(
        test.requests(),
        [Request::Editor(EditorCall::Quiz {
            step: None,
            answers: vec![Some(0)]
        })]
    );
    test.state(status, finished(true));
    assert!(test.shows("Тест: 1 из 1"));
    test.click("Открыть отчёт");
    assert_eq!(*test.opened.borrow(), ["http://127.0.0.1:3000/api/report/latest"]);
    assert!(test.shows("Отчёт и лог сохранены: C:\\Ученики\\Аня\\отчёт.html"));
    test.click("Новый урок");
    assert_eq!(test.sent(), [json!({ "type": "reset" })]);
}

#[test]
fn the_lesson_finishes_early_after_asking() {
    let mut test = in_lesson(
        reaper(json!({})),
        lesson(json!({})),
        session("learn", 1, json!({})),
    );
    assert!(
        !test.shows("закончить урок"),
        "в строке состояния кнопки больше нет"
    );
    // «Закончить урок» — в строке кнопок под шагом, рядом с «Дальше»: окно переспрашивает
    test.click("Закончить урок");
    assert!(test.shows("Закончить урок сейчас?"));
    assert!(test.shows_part("Сейчас шаг 2 из 3"));
    test.click("Продолжить урок");
    assert!(!test.shows("Закончить урок сейчас?"));
    assert!(test.sent().is_empty());
    test.click("Закончить урок");
    test.click("Закончить");
    assert_eq!(test.sent(), [json!({ "type": "finish" })]);
}

#[test]
fn the_step_buttons_stay_in_view_under_a_long_step() {
    // длинный шаг: карточка с проверками прокручивается, а кнопки шага всегда внизу на виду
    let mut long = session("learn", 0, json!({}));
    long["steps"][0]["text"] = json!("Длинное задание. ".repeat(400));
    for size in [Vec2::new(1280.0, 800.0), Vec2::new(853.0, 533.0)] {
        let scale = if size.x < 1000.0 { 1.5 } else { 1.0 };
        let test = in_lesson_sized(reaper(json!({})), lesson(json!({})), long.clone(), size, scale);
        // прямоугольники у теста — в точках экрана, с масштабом
        for label in ["Проверить", "Подсказка (2)", "Дальше →", "Закончить урок"]
        {
            let rect = test.window.get_by_label(label).rect();
            assert!(
                rect.bottom() <= size.y && rect.top() > size.y - 140.0 * scale,
                "{label} внизу окна {size:?}: {rect:?}"
            );
        }
        assert_eq!(test.window.get_all_by_label("Закончить урок").count(), 1);
    }
}

#[test]
fn long_step_names_and_paths_stay_inside_the_window() {
    // живая проверка 0.15.0: плашки шагов с длинными именами сжимались до «4 …», «5 …», а колонка
    // с лентой проекта и путями уезжала за правый край окна
    let titles = [
        "Найди, где начинается и кончается речь",
        "Обрежь начало",
        "Обрежь конец",
        "Смягчи края фейдами",
        "Отрендери и проверь",
    ];
    let steps: Vec<Value> = titles
        .iter()
        .enumerate()
        .map(|(k, t)| step(&format!("s{k}"), t, if k == 0 { "active" } else { "pending" }))
        .collect();
    let dir = "C:\\Ученики\\Анна-Мария Константинопольская\\edit-trim-01_2026-12-08T10-50-33\\проект урока";
    let mut test = in_lesson(
        reaper(json!({})),
        lesson(
            json!({ "materialPath": "D:\\Материалы курса «Звукоредактор»\\Проповеди\\2026\\воскресная-проповедь-сырая.wav" }),
        ),
        session(
            "learn",
            0,
            json!({ "steps": steps, "checks": [],
                    "project": { "file": format!("{dir}\\edit-trim-01.rpp"), "dir": dir, "active": true,
                                 "openName": "edit-trim-01", "alive": true } }),
        ),
    );
    test.message(project());
    let right = 1280.0;
    for title in &titles[1..] {
        let pill = test.window.get_by_label(title).rect();
        assert!(pill.max.x <= right, "{title}: {pill:?}");
        assert!(
            pill.width() > 60.0,
            "{title}: имя шага целиком, а не «…»: {pill:?}"
        );
    }
    let ribbon = test.window.get_by_label("Лента проекта").rect();
    assert!(ribbon.max.x <= right, "лента проекта в окне: {ribbon:?}");
    for link in test.window.get_all_by_label("копировать") {
        let rect = link.rect();
        assert!(rect.max.x <= right, "«копировать» в окне: {rect:?}");
    }
    let path = test.window.get_by_label(dir).rect();
    assert!(path.max.x <= right, "длинный путь переносится: {path:?}");
}
