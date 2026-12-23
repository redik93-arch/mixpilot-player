//! Снимки окна ученика.
//!
//! Этим тестам нужна видеокарта или программная отрисовка (в Linux это lavapipe из пакета
//! `mesa-vulkan-drivers`), поэтому они отключены в обычном прогоне и запускаются отдельно:
//!
//! ```text
//! cargo test -p mixpilot-student --test render -- --ignored
//! ```
//!
//! Снимки ложатся в `target/tmp/student/render/`: на них смотрят глазами. Сам тест проверяет
//! только то, что можно проверить без глаз: окно не пустое, на нём есть текст.

mod common;

use common::{
    at_start, courses_reply, home_status, in_lesson, lesson, lessons_event, mixer, session, signed_status,
    status_with, thirteen_channels, window, window_sized, window_with, Test,
};
use egui::{Color32, Key, Modifiers, Pos2, Vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_student::link::{Call, Event, Request, StandCall};
use mixpilot_ui::theme;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Куда ложатся снимки.
fn shots() -> PathBuf {
    // снимки светлой темы — в своей папке: `MIXPILOT_THEME=light`
    let folder = match std::env::var("MIXPILOT_THEME").as_deref() {
        Ok("light") => "render-light",
        _ => "render",
    };
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("student")
        .join(folder);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Видео урока расшифровывается в своём потоке: рисовать дальше, пока на нём не будет кадра
/// (или объяснения, почему его нет).
fn video_settles(test: &mut Test) {
    let until = Instant::now() + Duration::from_secs(3);
    while let Some(node) = test.window.query_by_label("Видео урока") {
        let value = node.accesskit_node().value().unwrap_or_default();
        if !value.starts_with("Видео открывается") && !value.starts_with("кадра ещё нет")
        {
            break;
        }
        assert!(Instant::now() < until, "видео так и не показало кадр: «{value}»");
        test.window.step();
        std::thread::sleep(Duration::from_millis(2));
    }
    test.window.run_steps(2);
}

/// Снять окно в файл и проверить, что на снимке что-то нарисовано. Возвращает снимок.
fn shoot(test: &mut Test, name: &str) -> image::RgbaImage {
    video_settles(test);
    let image = test.window.render().expect("окно нарисовалось");
    image.save(shots().join(name)).unwrap();
    let pixels: Vec<Color32> = image
        .pixels()
        .map(|p| Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3]))
        .collect();
    let near = |a: Color32, b: Color32| {
        a.r().abs_diff(b.r()) <= 4 && a.g().abs_diff(b.g()) <= 4 && a.b().abs_diff(b.b()) <= 4
    };
    let share = |color: Color32| {
        pixels.iter().filter(|p| near(**p, color)).count() as f64 * 100.0 / pixels.len() as f64
    };
    // окно с теорией притеняет всё, что под ним, поэтому фон бывает любым: проверяем, что снимок
    // не одного цвета и на нём есть текст
    let mut counts = std::collections::HashMap::new();
    for pixel in &pixels {
        *counts.entry(*pixel).or_insert(0usize) += 1;
    }
    let most = counts.values().max().copied().unwrap_or(0) as f64 * 100.0 / pixels.len() as f64;
    let text = share(theme::text());
    assert!(
        most < 99.0 && text > 0.05,
        "{name}: окно нарисовано не так, как ожидалось: один цвет занимает {most:.1}% снимка, текст {text:.2}%"
    );
    image
}

#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_way_to_a_lesson() {
    let mut test = window(None);
    shoot(&mut test, "01-связь.png");

    test.arrive(vec![Event::Link(true)]);
    let first_screen = json!({
        "mode": null, "modes": ["stand", "home", "editor"],
        "homeSound": "native", "standPlayer": "reaper", "editorApp": "native"
    });
    test.state(first_screen.clone(), Value::Null);
    shoot(&mut test, "02-выбор-режима.png");
    // первый экран целиком: карточки и все три выбора, как на странице ученика
    let mut whole = window_sized(None, Vec2::new(1280.0, 1240.0), 1.0);
    whole.hello(first_screen, Value::Null, Value::Null);
    shoot(&mut whole, "02b-выбор-режима-целиком.png");

    let mut test = at_start(None);
    test.type_in("Аня");
    shoot(&mut test, "03-старт.png");
    test.click("Оформление");
    shoot(&mut test, "03b-оформление.png");

    let mut test = window(None);
    test.hello(
        status_with(json!({ "homeSound": "browser" })),
        Value::Null,
        Value::Null,
    );
    test.arrive(vec![lessons_event()]);
    shoot(&mut test, "04-старт-звук-в-браузере.png");

    let mut test = window(None);
    test.hello(stand_status(json!({})), Value::Null, Value::Null);
    test.arrive(vec![lessons_event()]);
    test.type_in("Аня");
    shoot(&mut test, "05-стенд-старт.png");
}

/// «Звукоредактор» окно отдаёт странице в браузере, а окно без программы запускает её.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_window_hands_over_and_starts_mixpilot() {
    // ученик попросил вести курс на странице в браузере
    let mut test = window(None);
    test.hello(editor_status(json!({ "windows": 1 })), Value::Null, Value::Null);
    test.arrive(vec![editor_lessons()]);
    test.click("открой его на странице в браузере");
    shoot(&mut test, "26-страница-по-просьбе.png");
    test.arrive(vec![Event::Done(
        Request::Call(Call::OpenPage),
        Err("нет tools\\launch.mjs".into()),
    )]);
    shoot(&mut test, "27-страница-не-открылась.png");

    // окно открыли само по себе, программа не ответила: окно запускает её
    let mut test = window_with(|app| app.set_starter(Duration::ZERO, Box::new(|| true)));
    test.window.run_steps(3);
    assert!(test.shows("Запускаю программу MixPilot…"));
    shoot(&mut test, "28-запускаю-mixpilot.png");
}

/// Курс «Звукоредактор» в MixPilot Studio; `changes` — что иначе.
fn editor_status(changes: Value) -> Value {
    let mut status = status_with(json!({
        "mode": "editor", "home": false, "editor": true, "audio": null, "player": false, "mixer": false,
        "editorApp": "native",
        "editorExe": { "path": "C:\\MixPilot\\tools\\editor\\mixpilot-editor.exe", "found": true },
        "editorRun": null,
    }));
    for (key, value) in changes.as_object().unwrap() {
        status[key] = value.clone();
    }
    status
}

/// Уроки курса «Звукоредактор» с модулями.
fn editor_lessons() -> Event {
    Event::Lessons(Ok(serde_json::from_value(json!([
        { "id": "probe-1", "title": "Пробный урок: громкость и баланс", "dir": "probe-1", "kind": "operator" },
        { "id": "intro-1", "title": "Окно MixPilot Studio: что где", "dir": "intro-1", "kind": "editor",
          "module": "0. Знакомство с MixPilot Studio", "reference": false, "ownReference": false },
        { "id": "edit-1", "title": "Монтаж", "dir": "edit-1", "kind": "editor", "module": "1. Монтаж",
          "reference": true, "ownReference": true },
    ]))
    .unwrap()))
}

/// Курс «Звукоредактор» в окне: стартовый экран в MixPilot Studio, открытый урок, REAPER с
/// разделом преподавателя и пробой стенда.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_editor_course_in_the_window() {
    let mut test = window(None);
    let mut signed = signed_status(Some(("u-1", "Аня Смирнова")));
    for (key, value) in editor_status(json!({})).as_object().unwrap() {
        if key != "account" && key != "journal" && key != "outbox" && key != "version" {
            signed[key] = value.clone();
        }
    }
    test.hello(signed.clone(), Value::Null, Value::Null);
    test.arrive(vec![editor_lessons(), courses_reply()]);
    shoot(&mut test, "34-звукоредактор-старт.png");

    signed["editorRun"] = json!({ "lessonId": "edit-1", "title": "Монтаж", "student": "Аня Смирнова",
        "regime": "learn", "pid": 77, "startedAt": 1_765_181_100_000.0_f64, "exitedAt": null, "exitCode": null,
        "error": null });
    test.state(signed, Value::Null);
    shoot(&mut test, "35-звукоредактор-урок-открыт.png");

    let mut test = window(None);
    let reaper = editor_status(json!({
        "editorApp": "reaper", "player": true, "editorExe": null,
        "inspector": { "file": "C:\\REAPER\\MixPilot\\state.json", "ageSeconds": 1.6, "alive": true,
                       "seq": 42, "reaper": "7.27", "buildMs": 12, "error": null },
    }));
    test.hello(reaper, Value::Null, Value::Null);
    test.arrive(vec![editor_lessons()]);
    test.type_in("Аня");
    test.click("Преподаватель");
    test.click("Пробы стенда");
    test.click("Рендер-проба");
    let probe = json!({
        "reaper": { "ok": true, "path": "C:/MixPilot/students/_probe/render-2026-12-08.wav", "exists": true,
                    "ms": 812, "action": 42230, "actionText": "Render project",
                    "measure": { "lufsI": -16.24, "truePeak": -1.13, "peak": -1.32, "lufsSmax": -12.2,
                                 "duration": 30.5 } },
        "ours": { "lufsIntegrated": -16.31, "truePeakDb": -1.02, "samplePeakDb": -1.32, "clipRuns": 0,
                  "clippedSamples": 0, "leadingSilence": 0.2, "trailingSilence": 0.4, "noiseFloorDb": -70.4,
                  "loudnessRange": 5.5, "lufsShortTermMax": -12.3, "format": { "duration": 30.5 } },
        "totalMs": 1500,
    });
    test.arrive(vec![Event::Done(
        Request::Editor(mixpilot_student::link::EditorCall::Render),
        Ok(probe),
    )]);
    shoot(&mut test, "36-звукоредактор-reaper-преподаватель.png");
}

/// Картинка экскурсии для снимка: тёмное окно с дорожкой и элементом, как снимок экрана REAPER.
fn slide_picture() -> mixpilot_student::link::Picture {
    let (w, h) = (640usize, 260usize);
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let lane = (70..150).contains(&y);
            let item = lane && (160..520).contains(&x);
            let edge = item && (160..166).contains(&x);
            let color: [u8; 3] = if edge {
                [240, 200, 80]
            } else if item {
                [59, 111, 179]
            } else if lane {
                [38, 42, 48]
            } else {
                [28, 30, 34]
            };
            rgba.extend_from_slice(&[color[0], color[1], color[2], 255]);
        }
    }
    mixpilot_student::link::Picture { size: [w, h], rgba }
}

/// Урок курса «Звукоредактор» в REAPER: шаг с экскурсией, подсказкой и лентой проекта; результат
/// рядом с эталоном; узкое окно с мини-тестом шага; конец урока.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_reaper_lesson_in_the_window() {
    use common::reaper_lesson::{lesson, project, quiz, reaper, session, step};
    let picture = |test: &mut Test| {
        test.arrive(vec![Event::Image(
            "/api/theory/edit-1/img/edges.png".into(),
            Ok(slide_picture()),
        )]);
    };

    let mut test = window(None);
    let mut first = session(
        "learn",
        0,
        json!({ "lastMessage": "Пока не всё: начало элемента далеко от маркера «начало»." }),
    );
    first["steps"][0]["hintsShown"] = json!(["Наведи мышь на левый край элемента: курсор станет скобкой."]);
    first["steps"][0]["attempts"] = json!(2);
    first["steps"][0]["failures"] = json!(2);
    first["checks"][0]["status"] = json!("fail");
    first["checks"][0]["value"] = json!("1,00 с");
    first["checks"][0]["detail"] = json!("маркер на 4,00 с");
    test.hello(reaper(json!({})), lesson(json!({})), first);
    test.message(project());
    picture(&mut test);
    shoot(&mut test, "37-звукоредактор-урок-reaper.png");

    let measure = |lufs: f64, peak: f64, lead: f64| {
        json!({ "lufs": lufs, "truePeak": peak, "peak": peak - 0.3, "clips": 0, "clicks": 0, "leadingSilence": lead,
                "trailingSilence": 0.6, "duration": 31.2, "noiseFloor": -62.5, "lra": 5.1 })
    };
    let mut done = vec![
        step("edges", "Края записи", "done"),
        step("fade", "Фейды", "done"),
        step("render", "Готовый файл", "active"),
    ];
    done[0]["passed"] = json!(true);
    done[1]["passed"] = json!(true);
    let result = json!({
        "steps": done, "canAdvance": true, "lastMessage": "Шаг выполнен: громкость в цели.",
        "result": { "file": "C:\\Ученики\\Аня\\Аня-edit-1.wav", "name": "Аня-edit-1.wav",
                    "measure": measure(-16.2, -1.4, 0.18), "at": "2026-12-08T10:00:00.000Z", "stale": false },
        "reference": { "available": true, "wav": true, "measure": measure(-16.0, -1.1, 0.2) },
        "target": { "lufs": -16, "truePeak": -1 },
    });
    let mut checked = session("practice", 2, result);
    checked["checks"][3]["status"] = json!("ok");
    checked["checks"][3]["value"] = json!("−16,2 LUFS");
    let mut test = window_sized(None, Vec2::new(1280.0, 1000.0), 1.0);
    test.hello(reaper(json!({})), lesson(json!({})), checked);
    test.message(project());
    shoot(&mut test, "38-звукоредактор-результат.png");

    let mut test = window_sized(None, Vec2::new(900.0, 900.0), 1.0);
    let mut second = session("practice", 1, json!({ "canAdvance": true }));
    second["steps"][0]["status"] = json!("done");
    second["steps"][0]["passed"] = json!(true);
    test.hello(reaper(json!({})), lesson(json!({})), second);
    test.message(project());
    test.click("Дальше →");
    test.click("Чтобы не щёлкало");
    shoot(&mut test, "39-звукоредактор-узкое-окно-тест.png");

    let mut steps = vec![
        step("edges", "Края записи", "done"),
        step("fade", "Фейды", "done"),
        step("render", "Готовый файл", "done"),
    ];
    steps[0]["passed"] = json!(true);
    steps[0]["attempts"] = json!(3);
    steps[0]["seconds"] = json!(400);
    steps[1]["forced"] = json!(true);
    steps[2]["passed"] = json!(true);
    steps[2]["seconds"] = json!(325);
    let finished = session(
        "practice",
        2,
        json!({ "status": "finished", "steps": steps, "quiz": quiz(true),
                "result": { "file": "C:\\Ученики\\Аня\\Аня-edit-1.wav", "name": "Аня-edit-1.wav",
                            "measure": measure(-16.2, -1.4, 0.18), "at": "2026-12-08T10:00:00.000Z", "stale": false },
                "reference": { "available": true, "wav": true, "measure": measure(-16.0, -1.1, 0.2) },
                "target": { "lufs": -16, "truePeak": -1 },
                "reportFile": "C:\\MixPilot\\students\\Аня\\edit-1-отчёт.html" }),
    );
    let mut test = window_sized(None, Vec2::new(1280.0, 1000.0), 1.0);
    test.hello(
        reaper(json!({ "session": "finished" })),
        lesson(json!({})),
        finished,
    );
    shoot(&mut test, "40-звукоредактор-конец-урока.png");
}

/// Состояние программы на стенде: пульт на связи, записи играет свой плеер; `changes` — что
/// иначе.
fn stand_status(changes: Value) -> Value {
    let mut status = status_with(json!({
        "mode": "stand", "home": false, "standPlayer": "native", "mixerHost": "192.168.0.101",
        "audio": { "ready": true, "device": "Soundcraft USB Audio ASIO", "version": "0.1.0-beta.4", "problem": null },
    }));
    for (key, value) in changes.as_object().unwrap() {
        status[key] = value.clone();
    }
    status
}

/// Стенд в окне: стартовый экран, адрес пульта, REAPER вместо своего плеера, урок, где пульт
/// урока показывает Ui24R, и тревога, когда пульт перестал получать звук по USB.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_stand_in_the_window() {
    let mut test = window(None);
    test.hello(stand_status(json!({})), Value::Null, Value::Null);
    test.arrive(vec![lessons_event()]);
    test.click("изменить адрес");
    test.key(Modifiers::COMMAND, Key::A);
    test.key(Modifiers::NONE, Key::Backspace);
    test.window.event(egui::Event::Text("192.168.0.".into()));
    test.window.run_steps(3);
    test.click("Сохранить");
    test.arrive(vec![Event::Done(
        Request::Stand(StandCall::MixerHost("192.168.0.".into())),
        Err("«192.168.0.» не похоже на адрес пульта: нужен IP вида 192.168.1.10".into()),
    )]);
    shoot(&mut test, "29-стенд-адрес-пульта.png");

    let mut test = window(None);
    let reaper = json!({ "standPlayer": "reaper", "audio": null, "player": false, "mixer": false });
    test.hello(stand_status(reaper), Value::Null, Value::Null);
    test.arrive(vec![lessons_event()]);
    test.click("играть своим плеером, без REAPER");
    test.arrive(vec![Event::Done(
        Request::Stand(StandCall::Player("native".into())),
        Ok(json!({ "reaperOpen": true })),
    )]);
    test.state(
        stand_status(json!({ "player": false, "mixer": false })),
        Value::Null,
    );
    shoot(&mut test, "30-стенд-reaper-открыт.png");

    let mut test = window(None);
    let running = json!({ "lesson": "probe-1", "session": "running" });
    let mut fresh = session("running", 0, 0.0);
    fresh["everPlayed"] = json!(false);
    for check in fresh["checks"].as_array_mut().unwrap() {
        check["status"] = json!("pending");
    }
    test.hello(stand_status(running.clone()), lesson(), fresh.clone());
    test.message(json!({ "type": "state", "status": stand_status(running.clone()), "session": fresh, "mirror": mixer() }));
    shoot(&mut test, "31-стенд-урок-перед-стартом.png");

    let mut test = window(None);
    let mid = session("running", 1, 52.0);
    test.hello(stand_status(running.clone()), lesson(), mid.clone());
    test.message(json!({ "type": "state", "status": stand_status(running.clone()), "session": mid.clone(), "mirror": mixer() }));
    test.message(json!({ "type": "pos", "pos": 52.0, "play": false }));
    shoot(&mut test, "32-стенд-урок.png");

    let mut alarm = running;
    alarm["usbSilent"] = json!({ "since": 1765181100000.0_f64, "channels": 3, "pos": 52 });
    alarm["playing"] = json!(true);
    test.message(
        json!({ "type": "state", "status": stand_status(alarm), "session": mid, "mirror": mixer() }),
    );
    shoot(&mut test, "33-стенд-тревога-usb.png");
}

/// Программа прислала пульт урока и принимает фейдеры в дБ.
fn with_mixer(test: &mut Test, session: Value) {
    let status = status_with(json!({ "lesson": "probe-1", "session": "running", "mixerSetDb": true }));
    test.message(json!({ "type": "state", "status": status, "session": session, "mirror": mixer() }));
}

#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn a_lesson_from_start_to_end() {
    let mut test = window(None);
    let mut fresh = session("running", 0, 0.0);
    fresh["everPlayed"] = json!(false);
    for check in fresh["checks"].as_array_mut().unwrap() {
        check["status"] = json!("pending");
    }
    fresh["steps"][1]["attempt"] = json!(1);
    test.hello(
        status_with(json!({ "lesson": "probe-1", "session": "running" })),
        lesson(),
        fresh.clone(),
    );
    with_mixer(&mut test, fresh);
    shoot(&mut test, "06-урок-перед-стартом.png");

    let mut test = in_lesson(1, 52.0);
    with_mixer(&mut test, session("running", 1, 52.0));
    // мышь над полосой урока: видно, куда попадёт щелчок
    let bar = test.window.get_by_label("Полоса урока").rect();
    test.window.event(egui::Event::PointerMoved(Pos2::new(
        bar.min.x + bar.width() * 0.75,
        bar.center().y,
    )));
    test.window.run_steps(3);
    shoot(&mut test, "07-урок-шаг-2.png");

    test.click("Теория");
    test.arrive(vec![Event::Theory(Ok(
        "# Как свести баланс\n\nГолос **впереди**, музыка за ним.\n\n- Сначала голос\n- Потом музыка".into(),
    ))]);
    shoot(&mut test, "08-теория.png");

    let mut test = in_lesson(-1, 95.0);
    shoot(&mut test, "09-между-шагами.png");

    let mut done = session("finished", -1, 180.0);
    done["checks"][3]["status"] = json!("warn");
    done["checks"][4]["status"] = json!("skipped");
    test.state(
        status_with(json!({ "lesson": "probe-1", "session": "finished" })),
        done,
    );
    shoot(&mut test, "10-урок-закончен.png");
}

#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn a_laptop_with_large_text() {
    // экран 1280×800 с масштабом 150 %: окну остаётся 853×533 точки
    let mut test = window_sized(None, Vec2::new(853.0, 533.0), 1.5);
    let status = status_with(json!({ "lesson": "probe-1", "session": "running" }));
    test.hello(status, lesson(), session("running", 1, 52.0));
    with_mixer(&mut test, session("running", 1, 52.0));
    test.message(json!({ "type": "pos", "pos": 52.0, "play": true }));
    shoot(&mut test, "11-ноутбук-150-процентов.png");

    let mut test = window_sized(None, Vec2::new(853.0, 533.0), 1.5);
    test.hello(home_status(), Value::Null, Value::Null);
    test.arrive(vec![lessons_event()]);
    shoot(&mut test, "12-ноутбук-старт.png");
}

#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn a_video_that_does_not_open() {
    let mut test = window(None);
    test.wire.borrow().videos.lock().unwrap().broken =
        Some("нет декодера для этого видео (нужен H.264)".into());
    let status = status_with(json!({ "lesson": "probe-1", "session": "running" }));
    test.hello(status, lesson(), session("running", 1, 52.0));
    with_mixer(&mut test, session("running", 1, 52.0));
    shoot(&mut test, "13-видео-не-открылось.png");
}

#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn signing_in_through_mchat() {
    let mut test = window(None);
    test.hello(signed_status(None), Value::Null, Value::Null);
    shoot(&mut test, "14-вход-через-mchat.png");

    let mut status = signed_status(None);
    status["account"]["profiles"] = json!([]);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as f64;
    status["account"]["link"] = json!({
        "phase": "waiting", "code": "4821-0937", "url": "https://mchat-ai.com/link?c=48210937",
        "manualUrl": "https://mchat-ai.com/link", "expiresAt": now + 540_000.0, "note": null,
    });
    let mut test = window(None);
    test.hello(status, Value::Null, Value::Null);
    shoot(&mut test, "15-код-для-телефона.png");

    let mut test = window(None);
    test.hello(
        signed_status(Some(("u-1", "Аня Смирнова"))),
        Value::Null,
        Value::Null,
    );
    test.arrive(vec![lessons_event(), courses_reply()]);
    shoot(&mut test, "16-старт-ученик-вошёл.png");

    let mut done = session("finished", -1, 180.0);
    done["checks"][3]["status"] = json!("warn");
    let mut status = signed_status(Some(("u-1", "Аня Смирнова")));
    status["session"] = json!("finished");
    status["result"] = json!({ "state": "sent", "error": null, "needsSignIn": false,
                               "credited": { "lessons": 1, "courses": 0 } });
    test.state(status, done);
    shoot(&mut test, "17-итог-ушёл-в-mchat.png");
}

/// Программа с обновлением, записями уроков по сети, адресами для планшета и точкой доступа.
fn tools_status(hotspot: Value) -> Value {
    status_with(json!({
        "version": "0.10.2",
        "hosts": ["192.168.1.20", "10.0.0.5"],
        "ui24": { "port": 3001, "ready": true, "clients": 1 },
        "update": {
            "enabled": true, "current": "0.10.2", "latest": "0.11.0", "available": true,
            "notes": "• Дома урок идёт в окне MixPilot, а не в браузере.\n• В диспетчере задач — «MixPilot».\n• Крестик окна закрывает программу.",
            "page": "https://mchat-ai.com/downloads/mixpilot/", "size": 89_128_960, "phase": "idle",
            "progress": 0, "error": null,
        },
        "media": {
            "enabled": true,
            "missing": [
                { "group": "Песня 1/Мультитреки", "bytes": 1_073_741_824_u64 },
                { "group": "Урок 2/Материалы", "bytes": 536_870_912_u64 },
            ],
            "missingFiles": 14, "missingBytes": 1_610_612_736_u64, "phase": "idle",
            "doneBytes": 0, "needBytes": 0, "current": null, "error": null, "speed": null, "retry": null,
        },
        "hotspot": hotspot,
    }))
}

fn hotspot_state(phase: &str, changes: Value) -> Value {
    let mut hotspot = json!({
        "supported": true, "phase": phase, "wanted": phase != "off", "owned": true,
        "ssid": "MixPilot-7F2A", "passphrase": "mixpilot42",
        "wifiQr": "WIFI:T:WPA;S:MixPilot-7F2A;P:mixpilot42;;", "host": "192.168.137.1",
        "clients": 1, "internet": false, "problem": null, "error": null, "detail": null, "loopback": false,
        "firewall": "ok", "preparing": false, "prepared": null, "dhcp": "ok", "dhcpWhy": null, "vpn": [],
        "blockers": [], "orphan": false, "linkLocal": false,
    });
    for (key, value) in changes.as_object().unwrap() {
        hotspot[key] = value.clone();
    }
    hotspot
}

#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_tools_at_home() {
    use mixpilot_student::link::CheckEvent;
    use mixpilot_student::model::{CheckItem, CheckResult, IssueDraft, IssueFile};

    let mut test = window(None);
    test.hello(
        tools_status(hotspot_state("off", json!({}))),
        Value::Null,
        Value::Null,
    );
    test.arrive(vec![lessons_event()]);
    shoot(&mut test, "18-новая-версия.png");
    test.click("Позже");
    shoot(&mut test, "19-записи-уроков.png");
    test.click("Позже");
    test.state(tools_status(hotspot_state("on", json!({}))), Value::Null);
    test.window.get_by_label("Проверить компьютер").scroll_to_me();
    test.window.run_steps(3);
    shoot(&mut test, "20-старт-пульт-на-планшете.png");

    test.click("Прямое подключение включено · 1 устройство");
    shoot(&mut test, "21-прямое-подключение.png");
    let broken = hotspot_state(
        "on",
        json!({ "clients": 0, "orphan": true, "dhcp": "broken", "vpn": ["WireGuard"],
                "blockers": ["Kaspersky"] }),
    );
    test.state(tools_status(broken), Value::Null);
    shoot(&mut test, "22-прямое-подключение-без-адресов.png");
    test.click("Готово");

    test.click("Проверить компьютер");
    let line =
        |id: &str, group: &str, title: &str, status: &str, detail: &str, advice: Option<&str>| CheckItem {
            id: id.into(),
            group: group.into(),
            title: title.into(),
            status: status.into(),
            detail: detail.into(),
            advice: advice.map(str::to_string),
        };
    let items = vec![
        line(
            "mixer",
            "Пульт",
            "Пульт",
            "ok",
            "виртуальный пульт: 24 канала, эффекты на месте",
            None,
        ),
        line(
            "player",
            "Плеер",
            "Своя программа звука",
            "ok",
            "mixpilot-player 0.1.0-beta.4 · отвечает за 3 мс",
            None,
        ),
        line(
            "device",
            "Звук",
            "Устройство вывода",
            "warn",
            "Динамики (Realtek) · громкость Windows 12 %",
            Some("Подними громкость в Windows: на 12 % записи почти не слышно"),
        ),
        line(
            "lessons",
            "Уроки",
            "Уроки",
            "ok",
            "3 урока звукооператора, 1 урок с ошибкой",
            None,
        ),
        line(
            "media",
            "Уроки",
            "Записи уроков",
            "fail",
            "нет 14 файлов (1,5 ГБ)",
            Some("Нажми «Скачать записи уроков» вверху справа"),
        ),
        line(
            "ui24",
            "Приложение",
            "Интерфейс Ui24R для планшета",
            "ok",
            "порт 3001, открыт на 1 планшете",
            None,
        ),
    ];
    test.arrive(vec![Event::Check(CheckEvent::Done(CheckResult {
        at: "2026-12-07T10:00:00Z".into(),
        ms: 6400.0,
        items,
    }))]);
    test.arrive(vec![Event::Latency(Some(3.4))]);
    for _ in 0..200 {
        if test.window.query_all_by_label_contains("160×90").next().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
        test.window.run_steps(1);
    }
    shoot(&mut test, "23-проверка-стенда.png");

    test.click("Сообщить о проблеме с итогом проверки");
    let asked = test.requests();
    assert!(
        asked.contains(&Request::IssueDraft { selfcheck: true }),
        "{asked:?}"
    );
    let file = |key: &str, name: &str, bytes: f64| IssueFile {
        key: key.into(),
        name: name.into(),
        bytes,
    };
    test.arrive(vec![Event::IssueDraft(Ok(IssueDraft {
        files: vec![
            file("journal", "journal.jsonl", 23_552.0),
            file("log", "2026-12-07.log", 1_363_149.0),
            file("selfcheck", "selfcheck.json", 2_048.0),
        ],
        enabled: true,
    }))]);
    test.window.run_steps(2);
    test.window
        .get_by_label("Отправить")
        .type_text("После обновления видео урока не показывается, звук идёт.");
    test.window.run_steps(3);
    shoot(&mut test, "24-сообщить-о-проблеме.png");
    test.click("Отправить");
    test.arrive(vec![Event::Done(
        Request::SendIssue(Default::default()),
        Ok(json!({
            "id": "i-1",
            "state": { "state": "queued", "number": null, "filesSent": 0, "filesTotal": 3, "skipped": [] },
            "outbox": { "enabled": true, "pending": 1, "waiting": 0, "error": "нет связи с MChat" },
        })),
    )]);
    shoot(&mut test, "25-обращение-в-очереди.png");
}

/// Тренажёр «Радиосистемы» в окне: открыть со стартового экрана, площадки от программы.
fn radio_trainer(size: Vec2) -> Test {
    let mut test = window_sized(None, size, 1.0);
    test.hello(home_status(), Value::Null, Value::Null);
    test.requests();
    test.arrive(vec![lessons_event()]);
    test.click("Радиосистемы — тренажёр радиомикрофонов");
    assert_eq!(test.requests(), [Request::RfPack]);
    test.arrive(vec![Event::RfPack(Ok(mixpilot_rf::pack::example()))]);
    test
}

/// Модель и карта приёма считаются по часам: дать им досчитать.
fn rf_settles(test: &mut Test) {
    for _ in 0..8 {
        std::thread::sleep(Duration::from_millis(60));
        test.window.step();
    }
    test.window.run_steps(2);
}

#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_radio_trainer() {
    let mut test = radio_trainer(Vec2::new(1700.0, 1000.0));
    rf_settles(&mut test);
    shoot(&mut test, "41-радиосистемы-широкое.png");
    // всё сразу: высокое окно
    let mut whole = radio_trainer(Vec2::new(1700.0, 1500.0));
    whole.click("Понятно");
    rf_settles(&mut whole);
    shoot(&mut whole, "42-радиосистемы-целиком.png");

    let mut test = radio_trainer(Vec2::new(1280.0, 800.0));
    test.click("Понятно");
    rf_settles(&mut test);
    shoot(&mut test, "43-радиосистемы-ноутбук.png");
    // меню базы и Sync
    test.click("База 1: SET");
    test.click("База 1: ▶");
    test.click("База 1: SET");
    for _ in 0..3 {
        test.click("База 1: ▶");
    }
    shoot(&mut test, "44-радиосистемы-меню-базы.png");
    test.click("База 1: SET");
    shoot(&mut test, "45-радиосистемы-sync.png");

    let mut narrow = radio_trainer(Vec2::new(900.0, 1500.0));
    rf_settles(&mut narrow);
    shoot(&mut narrow, "46-радиосистемы-узкое.png");

    // готовый комплект, выбрана антенна A, карта приёма досчитана
    let mut test = radio_trainer(Vec2::new(1700.0, 1500.0));
    test.click("Понятно");
    test.click("Готовый комплект");
    test.click("Да, начать");
    let plan = test.window.get_by_label("План зала").rect();
    let k = plan.width() / 17.4;
    test.press(Pos2::new(plan.left() + 3.7 * k, plan.top() + 7.2 * k));
    std::thread::sleep(Duration::from_millis(300));
    rf_settles(&mut test);
    std::thread::sleep(Duration::from_millis(1500));
    rf_settles(&mut test);
    shoot(&mut test, "47-радиосистемы-готовый-комплект-антенна.png");

    // старая программа: площадок нет
    let mut test = window_sized(None, Vec2::new(1280.0, 800.0), 1.0);
    test.hello(home_status(), Value::Null, Value::Null);
    test.arrive(vec![lessons_event()]);
    test.click("Радиосистемы — тренажёр радиомикрофонов");
    test.arrive(vec![Event::RfPack(Err("ответ 404".into()))]);
    shoot(&mut test, "48-радиосистемы-не-открылся.png");
}

/// Урок дома, программа умеет панель канала; у голоса включены EQ и компрессор, он сжимает.
fn channel_panel(size: Vec2, scale: f32) -> Test {
    let mut test = window_sized(None, size, scale);
    let status = status_with(
        json!({ "lesson": "probe-1", "session": "running", "mixerSetDb": true, "mixerDetail": true }),
    );
    test.hello(status.clone(), lesson(), session("running", 1, 52.0));
    let mut mirror = mixer();
    mirror["channels"][0]["eq"] = json!(true);
    mirror["channels"][0]["comp"] = json!(true);
    mirror["channels"][0]["gr"] = json!(0.2);
    mirror["channels"][2]["gate"] = json!(true);
    test.message(json!({ "type": "state", "status": status, "session": session("running", 1, 52.0), "mirror": mirror }));
    test.click("Голос: панель канала");
    test.message(common::channel_detail(1));
    test
}

#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_channel_panel() {
    let mut test = channel_panel(Vec2::new(1280.0, 800.0), 1.0);
    shoot(&mut test, "49-панель-канала-ноутбук.png");
    test.click("Посылы");
    shoot(&mut test, "50-панель-канала-посылы.png");
    test.click("Компрессор");
    shoot(&mut test, "50б-панель-канала-компрессор.png");
    test.click("Гейт");
    shoot(&mut test, "50в-панель-канала-гейт.png");

    let mut test = channel_panel(Vec2::new(1700.0, 1000.0), 1.0);
    shoot(&mut test, "51-панель-канала-широкое.png");

    // экран 1280×800 с масштабом 150 %
    let mut test = channel_panel(Vec2::new(853.0, 533.0), 1.5);
    shoot(&mut test, "52-панель-канала-150-процентов.png");

    // экран 1920×1080, канал настроен: под кривой ручки всех четырёх полос
    let mut test = tuned_panel(Vec2::new(1920.0, 1080.0));
    shoot(&mut test, "52б-панель-канала-1920-eq.png");
    test.click("Гейт");
    shoot(&mut test, "52в-панель-канала-1920-гейт.png");
    test.click("Компрессор");
    shoot(&mut test, "52г-панель-канала-1920-компрессор.png");
    test.click("Посылы");
    shoot(&mut test, "52д-панель-канала-1920-посылы.png");
    // EQ выключен: полосы погасли, а HPF режет, как на Ui24R
    let mut detail = tuned_channel();
    detail["raw"]["i.0.eq.bypass"] = json!(1.0);
    detail["units"]["eq"]["on"] = json!(false);
    test.message(detail);
    test.click("EQ");
    shoot(&mut test, "52и-панель-канала-1920-eq-выключен.png");

    // узкое окно: график, под ним ручки в два ряда
    let mut test = tuned_panel(Vec2::new(900.0, 800.0));
    test.click("EQ");
    shoot(&mut test, "52е-панель-канала-узкое-eq.png");
    test.click("Компрессор");
    shoot(&mut test, "52ж-панель-канала-узкое-компрессор.png");
    test.click("Посылы");
    shoot(&mut test, "52з-панель-канала-узкое-посылы.png");
    test.click("EQ");
}

/// Вкладка «Де-эссер»: `units` — что в нём стоит, `cut` — на сколько он сейчас убавляет, дБ.
fn deesser_tab(size: Vec2, scale: f32, units: &Value, cut: f64) -> Test {
    let mut test = window_sized(None, size, scale);
    let status = status_with(
        json!({ "lesson": "probe-1", "session": "running", "mixerSetDb": true, "mixerDetail": true }),
    );
    test.hello(status.clone(), lesson(), session("running", 1, 52.0));
    let mut mirror = mixer();
    for key in ["eq", "comp", "gate", "deesser"] {
        mirror["channels"][0][key] = json!(true);
    }
    mirror["channels"][0]["deesserGr"] = json!(cut / 20.0);
    test.message(json!({ "type": "state", "status": status, "session": session("running", 1, 52.0), "mirror": mirror }));
    test.click("Голос: панель канала");
    let mut detail = tuned_channel();
    detail["units"]["deesser"] = units.clone();
    detail["raw"]["i.0.deesser.freq"] = json!(0.6);
    detail["raw"]["i.0.deesser.threshold"] = json!(0.5);
    detail["raw"]["i.0.deesser.ratio"] = json!(units["ratio"].as_f64().map_or(0.0, |ratio| 1.0 / ratio));
    test.message(detail);
    test.click("Де-эссер");
    test.window.run_steps(4);
    test
}

#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_deesser() {
    let units = json!({
        "on": true, "hz": 7000, "threshold": -30, "ratio": 2.5, "q": 0.2, "range": [2500, 14_000],
        "reset": [0.7, 0.4, 0.25],
    });
    let mut test = deesser_tab(Vec2::new(1280.0, 800.0), 1.0, &units, 4.5);
    shoot(&mut test, "55-де-эссер-ноутбук.png");
    // указатель над ручкой: её числа и что с ней делать
    let handle = test.window.get_by_label("Де-эссер на графике").rect().center();
    test.window.hover_at(handle);
    test.window.run_steps(4);
    shoot(&mut test, "55б-де-эссер-ручка.png");
    let mut test = deesser_tab(Vec2::new(1280.0, 720.0), 1.0, &units, 0.0);
    shoot(&mut test, "55в-де-эссер-молчит.png");
    let mut hard = units.clone();
    hard["ratio"] = Value::Null;
    let mut test = deesser_tab(Vec2::new(1920.0, 1080.0), 1.0, &hard, 11.0);
    shoot(&mut test, "55г-де-эссер-1920.png");
    let mut off = units.clone();
    off["on"] = json!(false);
    let mut test = deesser_tab(Vec2::new(1280.0, 800.0), 1.0, &off, 0.0);
    shoot(&mut test, "55д-де-эссер-выключен.png");
    // узкое окно: пять вкладок в ряд, ручки под экраном
    let mut test = deesser_tab(Vec2::new(900.0, 800.0), 1.0, &units, 4.5);
    shoot(&mut test, "55е-де-эссер-узкое.png");
    let mut test = deesser_tab(Vec2::new(900.0, 1100.0), 1.0, &units, 4.5);
    shoot(&mut test, "55ж-де-эссер-узкое-высокое.png");
    // ноутбук 1920×1080 при 150 %: ручки под экраном мельче, шаг урока на виду
    let mut test = deesser_tab(Vec2::new(1280.0, 649.0), 1.5, &units, 4.5);
    shoot(&mut test, "55и-де-эссер-ноутбук-150-процентов.png");
    // экран 1280×800 с масштабом 150 %: экран, метр и ручки — в один ряд
    let mut test = deesser_tab(Vec2::new(853.0, 533.0), 1.5, &units, 4.5);
    shoot(&mut test, "55з-де-эссер-150-процентов.png");
}

/// Панель канала, который уже настроили.
fn tuned_panel(size: Vec2) -> Test {
    let mut test = window_sized(None, size, 1.0);
    let status = status_with(
        json!({ "lesson": "probe-1", "session": "running", "mixerSetDb": true, "mixerDetail": true }),
    );
    test.hello(status.clone(), lesson(), session("running", 1, 52.0));
    let mut mirror = mixer();
    mirror["channels"][0]["eq"] = json!(true);
    mirror["channels"][0]["comp"] = json!(true);
    mirror["channels"][0]["gate"] = json!(true);
    mirror["channels"][0]["gr"] = json!(0.3);
    mirror["channels"][0]["pre"] = json!(-11);
    mirror["fx"][0]["fader"] = json!(-6);
    mirror["fx"][0]["mute"] = json!(false);
    mirror["fx"][0]["meter"] = json!(-24);
    test.message(json!({ "type": "state", "status": status, "session": session("running", 1, 52.0), "mirror": mirror }));
    test.click("Голос: панель канала");
    test.message(tuned_channel());
    test
}

/// Канал, который уже настроили: полосы EQ подняты и убраны, гейт включён, компрессор сжимает,
/// посыл на реверберацию открыт. Числа — как их считает программа.
fn tuned_channel() -> Value {
    let mut detail = common::channel_detail(1);
    let raw = [
        ("eq.hpf.freq", 0.229),
        ("eq.hpf.slope", 1.0),
        ("eq.b1.freq", 0.329),
        ("eq.b1.gain", 0.4),
        ("eq.b1.q", 0.55),
        ("eq.b2.freq", 0.43),
        ("eq.b2.gain", 0.4125),
        ("eq.b2.q", 0.6),
        ("eq.b3.freq", 0.727),
        ("eq.b3.gain", 0.6),
        ("eq.b3.q", 0.5),
        ("eq.b4.freq", 0.887),
        ("eq.b4.gain", 0.575),
        ("eq.b4.q", 0.4),
        ("gate.bypass", 0.0),
        ("gate.enabled", 1.0),
        ("dyn.softknee", 1.0),
        ("fx.0.value", 0.6),
        ("pan", 0.4),
    ];
    for (key, value) in raw {
        detail["raw"][format!("i.0.{key}")] = json!(value);
    }
    detail["units"]["eq"] = json!({
        "on": true, "hpf": 100, "hpfSlope": 24, "lpf": 0, "lpfSlope": 12, "bands": [
            { "hz": 200, "db": -4, "q": 1.15 }, { "hz": 407, "db": -3.5, "q": 1.53 },
            { "hz": 3250, "db": 4, "q": 0.87 }, { "hz": 10000, "db": 3, "q": 0.49 } ],
    });
    detail["units"]["gate"] =
        json!({ "on": true, "threshold": -46, "depth": -24, "attack": 2.6, "hold": 120, "release": 300 });
    detail["units"]["comp"] = json!({
        "on": true, "threshold": -20, "ratio": 3, "attack": 12, "release": 150, "out": 3, "soft": true,
    });
    detail["units"]["sends"] = json!([{ "fx": 1, "name": "Plate", "db": -12.5, "on": true, "post": true }]);
    detail["units"]["pan"] = json!(-20);
    detail
}

#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_lesson_report() {
    let mut test = window_sized(None, Vec2::new(1280.0, 800.0), 1.0);
    let status = status_with(json!({ "lesson": "probe-1", "session": "running" }));
    test.hello(status, lesson(), session("running", 1, 52.0));
    let mut done = session("finished", -1, 180.0);
    done["checks"][0]["decidedAt"] = json!(20.0);
    done["checks"][1]["decidedAt"] = json!(30.0);
    done["checks"][2]["decidedAt"] = json!(60.0);
    done["checks"][3]["status"] = json!("warn");
    done["checks"][3]["decidedAt"] = json!(45.0);
    done["checks"][4]["status"] = json!("skipped");
    test.state(
        status_with(json!({ "lesson": "probe-1", "session": "finished" })),
        done.clone(),
    );
    let summary = serde_json::from_value(common::report_summary()).unwrap();
    test.arrive(vec![Event::Summary(Ok(summary))]);
    shoot(&mut test, "53-отчёт-урока.png");
    test.click("Уровни по метрам");
    shoot(&mut test, "54-отчёт-уровни.png");
    test.click("Пульт в конце урока");
    shoot(&mut test, "54б-отчёт-пульт.png");
    // 1280×800 при 150 %: итоги над отчётом, одной прокруткой
    let mut test = window_sized(None, Vec2::new(853.0, 533.0), 1.5);
    let status = status_with(json!({ "lesson": "probe-1", "session": "running" }));
    test.hello(status, lesson(), session("running", 1, 52.0));
    test.state(
        status_with(json!({ "lesson": "probe-1", "session": "finished" })),
        done,
    );
    let summary = serde_json::from_value(common::report_summary()).unwrap();
    test.arrive(vec![Event::Summary(Ok(summary))]);
    shoot(&mut test, "54в-отчёт-150-процентов.png");
}

/// Отчёт урока на сцене: у настоящих уроков пояснение к проверке длинное — перечень каналов, что
/// не в норме сейчас и что к концу шага. Короткое пояснение стоит справа от проверки, длинное —
/// под ней, во всю ширину строки.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_report_of_a_stage_lesson() {
    for (name, size, scale) in [
        // окно на весь экран 1920×1080: без заголовка окна и панели задач Windows
        ("54г-отчёт-сцена-1920x1080.png", Vec2::new(1920.0, 1009.0), 1.0),
        ("54д-отчёт-сцена-1280x800.png", Vec2::new(1280.0, 800.0), 1.0),
        ("54е-отчёт-сцена-1280x720.png", Vec2::new(1280.0, 720.0), 1.0),
        // 1280×800 при 150 %: итоги над отчётом, одной прокруткой
        ("54ж-отчёт-сцена-853x533-150.png", Vec2::new(853.0, 533.0), 1.5),
    ] {
        let mut test = common::stage_finished(size, scale);
        let summary = serde_json::from_value(common::report_summary()).unwrap();
        test.arrive(vec![Event::Summary(Ok(summary))]);
        let image = shoot(&mut test, name);
        if size.x >= 1000.0 {
            // плитка отчёта не уходит за край окна: у правого края — «земля», а не плитка
            let at = image.get_pixel(image.width() - 4, image.height() / 2);
            let ground = theme::window();
            let near = |a: u8, b: u8| a.abs_diff(b) <= 4;
            assert!(
                near(at[0], ground.r()) && near(at[1], ground.g()) && near(at[2], ground.b()),
                "{name}: у правого края окна {at:?}, а «земля» — {ground:?}"
            );
        }
    }
    // узкое окно, прокрученное к отчёту
    let mut test = common::stage_finished(Vec2::new(853.0, 533.0), 1.5);
    test.window.get_by_label("Тишина между частями").scroll_to_me();
    test.window.run_steps(3);
    shoot(&mut test, "54з-отчёт-сцена-853x533-150-проверки.png");
}

/// Урок на 13 каналах размером `size` при масштабе `scale`: идёт второй шаг.
fn on_thirteen_channels(size: Vec2, scale: f32) -> Test {
    let mut test = window_sized(None, size, scale);
    let status = status_with(
        json!({ "lesson": "probe-1", "session": "running", "mixerSetDb": true, "mixerDetail": true }),
    );
    test.hello(status.clone(), lesson(), session("running", 1, 52.0));
    test.message(json!({
        "type": "state", "status": status, "session": session("running", 1, 52.0), "mirror": thirteen_channels(),
    }));
    test.message(json!({ "type": "pos", "pos": 52.0, "play": true }));
    test
}

#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn a_lesson_on_thirteen_channels() {
    let mut test = on_thirteen_channels(Vec2::new(1280.0, 800.0), 1.0);
    shoot(&mut test, "55-урок-13-каналов-1280x800.png");
    test.click("Вокал 2: панель канала");
    test.message(common::channel_detail(7));
    shoot(&mut test, "56-урок-13-каналов-панель-EQ.png");

    // ноутбук 1920×1080 при 150 %
    let mut test = on_thirteen_channels(Vec2::new(1280.0, 720.0), 1.5);
    shoot(&mut test, "57-урок-13-каналов-1280x720.png");
    test.click("Вокал 2: панель канала");
    test.message(common::channel_detail(7));
    test.click("Компрессор");
    shoot(&mut test, "58-урок-13-каналов-1280x720-компрессор.png");

    // ноутбук 1280×800 при 150 %: видео свёрнуто, шаг и пульт на местах
    let mut test = on_thirteen_channels(Vec2::new(853.0, 533.0), 1.5);
    shoot(&mut test, "59-урок-13-каналов-853x533.png");
    test.click("Показать видео");
    shoot(&mut test, "60-урок-13-каналов-853x533-видео.png");
}

/// Экран входа: строки учеников и вход по коду — крупные кнопки. Один ученик в списке (дома так
/// чаще всего), строка и кнопка под мышью, никого в списке, программа просит код, маленький экран.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_sign_in_buttons() {
    let mut status = signed_status(None);
    status["account"]["profiles"] = json!([
        { "userId": "u-1", "displayName": "Аня Смирнова", "username": "anya", "linked": true,
          "lastUsedAt": "2026-12-05T10:00:00Z" },
    ]);
    let mut test = window(None);
    test.hello(status.clone(), Value::Null, Value::Null);
    shoot(&mut test, "14а-вход-один-ученик.png");
    test.window.get_by_label("Это я: Аня Смирнова").hover();
    test.window.run_steps(3);
    shoot(&mut test, "14б-вход-ученик-под-мышью.png");
    test.window
        .get_by_label("Меня нет в списке — войти через MChat")
        .hover();
    test.window.run_steps(3);
    shoot(&mut test, "14в-вход-по-коду-под-мышью.png");

    // никого в списке: вход по коду — главная кнопка экрана
    status["account"]["profiles"] = json!([]);
    let mut test = window(None);
    test.hello(status, Value::Null, Value::Null);
    shoot(&mut test, "14г-вход-никого-в-списке.png");
    // пока программа просит код у MChat, вместо значка крутится колёсико
    test.click("Войти через MChat");
    shoot(&mut test, "14д-вход-прошу-код.png");

    // ноутбук 1280×800 при 150 %
    let mut test = window_sized(None, Vec2::new(853.0, 533.0), 1.5);
    test.hello(signed_status(None), Value::Null, Value::Null);
    shoot(&mut test, "14е-вход-853x533.png");
}

/// Урок дома, программа умеет панели мастера и эффектов; на мастере EQ и компрессор, он сжимает.
fn master_fx_lesson(size: Vec2, scale: f32) -> Test {
    let mut test = window_sized(None, size, scale);
    let status = status_with(json!({
        "lesson": "probe-1", "session": "running", "mixerSetDb": true, "mixerDetail": true,
        "mixerFx": true, "mixerMaster": true,
    }));
    test.hello(status.clone(), lesson(), session("running", 1, 52.0));
    let mut mirror = mixer();
    mirror["master"]["eq"] = json!(true);
    mirror["master"]["comp"] = json!(true);
    mirror["master"]["gr"] = json!(0.15);
    mirror["master"]["pre"] = json!(-8);
    mirror["fx"][0]["mute"] = json!(false);
    mirror["fx"][0]["fader"] = json!(-6);
    mirror["fx"][0]["meter"] = json!(-26);
    test.message(json!({ "type": "state", "status": status, "session": session("running", 1, 52.0), "mirror": mirror }));
    test
}

/// Мастер, который уже настроили: низ срезан, «улыбка» полосами, компрессор мягко сжимает. Числа —
/// как их считает программа.
fn tuned_master(linked: bool) -> Value {
    let mut detail = common::master_detail(linked);
    let curve = [
        (5, 3.0),
        (6, 2.0),
        (8, 1.0),
        (12, -2.5),
        (13, -2.0),
        (21, -1.5),
        (26, 2.0),
        (28, 3.5),
        (29, 2.5),
    ];
    for side in 0..2 {
        let s = ["l", "r"][side];
        for (k, db) in curve {
            let db = if side == 1 && !linked { db / 2.0 } else { db };
            detail["units"]["eq"]["sides"][side]["bands"][k]["db"] = json!(db);
            detail["raw"][format!("m.eq.peak.{s}.{k}")] = json!((db + 15.0) / 30.0);
        }
        detail["units"]["eq"]["sides"][side]["hpf"] = json!(30);
        detail["units"]["eq"]["sides"][side]["bands"][17]["db"] = json!(0);
        detail["raw"][format!("m.eq.peak.{s}.17")] = json!(0.5);
    }
    detail["units"]["comp"]["sides"][0] = json!({ "on": true, "threshold": -10, "ratio": 2.5, "attack": 25,
        "release": 180, "out": 1.5, "soft": false });
    detail
}

/// Панели мастера и эффектов: EQ на 31 полосу и компрессор мастера, стороны врозь, реверберация,
/// дилей с темпом, список пресетов; ноутбук, большой экран, 150 %, узкое окно.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_master_and_effect_panels() {
    let mut test = master_fx_lesson(Vec2::new(1280.0, 800.0), 1.0);
    test.click("Мастер: панель мастера");
    test.message(tuned_master(true));
    shoot(&mut test, "61-панель-мастера-eq.png");
    test.window.get_by_label("EQ мастера: 8 кГц").hover();
    test.window.run_steps(3);
    shoot(&mut test, "61а-панель-мастера-полоса-под-мышью.png");
    test.click("Компрессор");
    shoot(&mut test, "61б-панель-мастера-компрессор.png");
    // EQ мастера выключен: полосы погасли, HPF режет
    let mut detail = tuned_master(true);
    detail["raw"]["m.eq.bypass"] = json!(1.0);
    detail["units"]["eq"]["on"] = json!(false);
    test.message(detail);
    test.click("EQ");
    shoot(&mut test, "61г-панель-мастера-eq-выключен.png");

    let mut test = master_fx_lesson(Vec2::new(1280.0, 800.0), 1.0);
    test.click("Мастер: панель мастера");
    test.message(tuned_master(false));
    test.click("R");
    shoot(&mut test, "61в-панель-мастера-стороны-врозь.png");

    let mut test = master_fx_lesson(Vec2::new(1280.0, 800.0), 1.0);
    test.click("FX1 · Plate: панель эффекта");
    test.message(common::fx_detail(1, false));
    shoot(&mut test, "62-панель-эффекта-реверб.png");
    test.click("FX1: пресет");
    shoot(&mut test, "62а-панель-эффекта-пресеты.png");
    test.window.key_press(Key::Escape);
    test.message(common::fx_detail(1, true));
    shoot(&mut test, "62б-панель-эффекта-дилей.png");
    test.message(common::chorus_detail(1));
    shoot(&mut test, "62в-панель-эффекта-хорус.png");

    // большой экран
    let mut test = master_fx_lesson(Vec2::new(1920.0, 1080.0), 1.0);
    test.click("Мастер: панель мастера");
    test.message(tuned_master(true));
    shoot(&mut test, "63-панель-мастера-1920.png");
    test.click("Компрессор");
    shoot(&mut test, "63а-панель-мастера-1920-компрессор.png");
    test.click("FX1 · Plate: панель эффекта");
    test.message(common::fx_detail(1, false));
    shoot(&mut test, "63б-панель-эффекта-1920.png");

    // экран 1280×800 с масштабом 150 %
    let mut test = master_fx_lesson(Vec2::new(853.0, 533.0), 1.5);
    test.click("Мастер: панель мастера");
    test.message(tuned_master(true));
    shoot(&mut test, "64-панель-мастера-853x533.png");
    test.click("FX1 · Plate: панель эффекта");
    test.message(common::fx_detail(1, true));
    shoot(&mut test, "64а-панель-эффекта-853x533.png");

    // узкое окно: экран эффекта, под ним ручки
    let mut test = master_fx_lesson(Vec2::new(900.0, 800.0), 1.0);
    test.click("Мастер: панель мастера");
    test.message(tuned_master(false));
    shoot(&mut test, "65-панель-мастера-узкое.png");
    test.click("FX1 · Plate: панель эффекта");
    test.message(common::fx_detail(1, false));
    shoot(&mut test, "65а-панель-эффекта-узкое.png");
}

/// Все страницы панели на ноутбуке 1920×1080 при 150 %: видео открыто, пульт на 13 каналов с кнопкой
/// «Интерфейс Ui24R» — шапка панели плотная, прокрутки нет.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_panel_on_a_laptop() {
    let (mut test, _pages) = common::window_with_pages(Vec2::new(1280.0, 649.0), 1.5);
    let mut status = common::ui24_status("stage-1", 0);
    for key in [
        "mixerSetDb",
        "mixerDetail",
        "mixerDeesser",
        "mixerFx",
        "mixerMaster",
    ] {
        status[key] = json!(true);
    }
    let session = common::stage_running(0, 47.0);
    test.hello(status.clone(), common::stage_lesson(), session.clone());
    let mut mirror = thirteen_channels();
    mirror["channels"][6]["deesser"] = json!(true);
    mirror["channels"][6]["deesserGr"] = json!(0.25);
    test.message(json!({ "type": "state", "status": status, "session": session, "mirror": mirror }));
    test.click("Вокал 2: панель канала");
    let effects = [(1, "Plate"), (2, "Large Hall"), (4, "")];
    test.message(common::with_sends(common::channel_detail(7), &effects));
    for (letter, tab) in ["EQ", "Гейт", "Компрессор", "Де-эссер", "Посылы"]
        .iter()
        .enumerate()
    {
        test.click(tab);
        shoot(
            &mut test,
            &format!("75-{}-панель-на-ноутбуке-{tab}.png", letter + 1),
        );
    }
    let effects = [(1, "Plate"), (2, "Large Hall"), (3, "Ping Pong Delay"), (4, "")];
    test.message(common::with_sends(common::channel_detail(7), &effects));
    shoot(&mut test, "75-6-панель-на-ноутбуке-четыре-посыла.png");
    test.click("Мастер: панель мастера");
    test.message(tuned_master(false));
    for (letter, tab) in ["EQ", "Компрессор"].iter().enumerate() {
        test.click(tab);
        shoot(
            &mut test,
            &format!("76-{}-мастер-на-ноутбуке-{tab}.png", letter + 1),
        );
    }
    test.click("FX1 · Plate: панель эффекта");
    for (letter, name, detail) in [
        (1, "реверб", common::fx_detail(1, false)),
        (2, "дилей", common::fx_detail(1, true)),
        (3, "хорус", common::chorus_detail(1)),
    ] {
        test.message(detail);
        shoot(&mut test, &format!("77-{letter}-эффект-на-ноутбуке-{name}.png"));
    }
}

/// Интерфейс Ui24R на экране урока: кнопка в углу пульта урока, сама страница (её место на снимке —
/// ровный тёмный фон) и полоса с шагом, проверками, всей песней и «К видео» под ней.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_full_mixer_in_a_lesson() {
    // окно на весь экран 1920×1080 при 100 %, 125 % и 150 %, ноутбук 1280×800 при 150 %
    let screens = [
        ("1920x1000", Vec2::new(1920.0, 1000.0), 1.0),
        ("1536x800", Vec2::new(1536.0, 800.0), 1.25),
        ("1280x667", Vec2::new(1280.0, 667.0), 1.5),
        ("853x533", Vec2::new(853.0, 533.0), 1.5),
    ];
    for (name, size, scale) in screens {
        let (mut test, pages) = common::window_with_pages(size, scale);
        let status = common::ui24_status("stage-1", 0);
        let session = common::stage_running(0, 47.0);
        test.hello(status.clone(), common::stage_lesson(), session.clone());
        test.message(json!({
            "type": "state", "status": status, "session": session, "mirror": thirteen_channels(),
        }));
        test.message(json!({ "type": "pos", "pos": 47.0, "play": true }));
        shoot(&mut test, &format!("70-урок-с-кнопкой-пульта-{name}.png"));

        test.click("Интерфейс Ui24R");
        shoot(&mut test, &format!("71-пульт-открывается-{name}.png"));
        pages
            .borrow_mut()
            .inbox
            .push(mixpilot_webview::Event::Message("ready".into()));
        test.window.run_steps(3);
        shoot(&mut test, &format!("72-полный-пульт-{name}.png"));

        let more = if test.shows("подробнее") {
            "подробнее"
        } else {
            "короче"
        };
        test.click(more);
        shoot(&mut test, &format!("73-полный-пульт-{more}-{name}.png"));

        pages.borrow_mut().inbox.push(mixpilot_webview::Event::Failed(
            mixpilot_webview::Failure::NoRuntime,
        ));
        test.window.run_steps(3);
        shoot(&mut test, &format!("74-нет-WebView2-{name}.png"));
    }
}
