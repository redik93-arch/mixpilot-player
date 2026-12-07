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
    status_with, window, window_sized, Test,
};
use egui::{Color32, Pos2, Vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_student::link::Event;
use mixpilot_ui::theme;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Куда ложатся снимки.
fn shots() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("student")
        .join("render");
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

/// Снять окно в файл и проверить, что на снимке что-то нарисовано.
fn shoot(test: &mut Test, name: &str) {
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
    let text = share(theme::TEXT);
    assert!(
        most < 99.0 && text > 0.05,
        "{name}: окно нарисовано не так, как ожидалось: один цвет занимает {most:.1}% снимка, текст {text:.2}%"
    );
}

#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_way_to_a_lesson() {
    let mut test = window(None);
    shoot(&mut test, "01-связь.png");

    test.arrive(vec![Event::Link(true)]);
    test.state(
        json!({ "mode": null, "modes": ["stand", "home", "editor"], "homeSound": "native" }),
        Value::Null,
    );
    shoot(&mut test, "02-выбор-режима.png");

    let mut test = at_start(None);
    test.type_in("Аня");
    shoot(&mut test, "03-старт.png");

    let mut test = window(None);
    test.hello(
        status_with(json!({ "homeSound": "browser" })),
        Value::Null,
        Value::Null,
    );
    test.arrive(vec![lessons_event()]);
    shoot(&mut test, "04-старт-звук-в-браузере.png");

    let mut test = window(None);
    test.hello(
        status_with(json!({ "mode": "stand", "home": false, "homeSound": "browser" })),
        Value::Null,
        Value::Null,
    );
    shoot(&mut test, "05-стенд-пока-в-браузере.png");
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
