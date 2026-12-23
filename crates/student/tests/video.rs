//! Видео урока в окне: идёт за часами плеера, как `<video>` на странице ученика. Видео в тестах
//! выдуманное ([`common::FakeVideo`]): три минуты, 25 кадров в секунду.

mod common;

use common::{in_lesson, lesson, mixer, scratch, session, status_with, window, window_sized, Test};
use egui::Vec2;
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_student::prefs::Prefs;
use serde_json::json;
use std::time::{Duration, Instant};

/// Что окно говорит экранному диктору о видео.
fn video(test: &Test) -> String {
    test.window
        .get_by_label("Видео урока")
        .accesskit_node()
        .value()
        .unwrap_or_default()
}

/// Рисовать кадр за кадром, пока видео не скажет `want` (кадры расшифровываются в своём потоке).
fn video_says(test: &mut Test, want: &str) {
    let until = Instant::now() + Duration::from_secs(3);
    loop {
        test.window.step();
        let got = video(test);
        if got == want {
            return;
        }
        assert!(Instant::now() < until, "видео: «{got}», ждали «{want}»");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Часы плеера стоят на `pos`.
fn clock(test: &mut Test, pos: f64) {
    test.message(json!({ "type": "pos", "pos": pos, "play": false }));
}

/// Урок, у которого видео начинается на `position` секунде песни.
fn lesson_with_video(test: &mut Test, position: f64, soffs: f64) {
    let mut changed = lesson();
    changed["video"] = json!({ "position": position, "soffs": soffs, "url": "/media/probe-1/video" });
    test.message(json!({ "type": "lesson", "lesson": changed }));
}

#[test]
fn the_picture_follows_the_clock() {
    let mut test = in_lesson(0, 2.0);
    video_says(&mut test, "кадр 2.00 с");
    clock(&mut test, 5.0);
    video_says(&mut test, "кадр 5.00 с");
    // назад, между кадрами: на экране последний, которому пора
    clock(&mut test, 4.5);
    video_says(&mut test, "кадр 4.48 с");
    let opened = test.wire.borrow().videos.lock().unwrap().opened.clone();
    assert_eq!(opened, ["/media/probe-1/video"], "видео открыто один раз");
}

#[test]
fn the_video_has_its_place_in_the_song() {
    let mut test = in_lesson(0, 3.0);
    // видео начинается на 10-й секунде песни, с полутора секунд файла
    lesson_with_video(&mut test, 10.0, 1.5);
    video_says(&mut test, "видео начнётся через 6 с");
    clock(&mut test, 12.0);
    video_says(&mut test, "кадр 3.48 с");
    clock(&mut test, 200.0);
    video_says(&mut test, "видео закончилось");
}

#[test]
fn brackets_move_the_video_against_the_sound_and_are_remembered() {
    let file = scratch("video-calibration").join("student.json");
    let mut test = window(Some(file.clone()));
    let status = status_with(json!({ "lesson": "probe-1", "session": "running" }));
    test.hello(status, lesson(), session("running", 0, 2.0));
    clock(&mut test, 2.0);
    video_says(&mut test, "кадр 2.00 с");
    for _ in 0..5 {
        test.key(egui::Modifiers::NONE, egui::Key::CloseBracket);
    }
    video_says(&mut test, "кадр 2.04 с · калибровка +50 мс");
    assert_eq!(Prefs::load(&file).calib_ms, 50);
    for _ in 0..8 {
        test.key(egui::Modifiers::NONE, egui::Key::OpenBracket);
    }
    video_says(&mut test, "кадр 1.96 с · калибровка -30 мс");
    assert_eq!(Prefs::load(&file).calib_ms, -30);
    // в следующий раз калибровка та же
    let mut again = window(Some(file));
    let status = status_with(json!({ "lesson": "probe-1", "session": "running" }));
    again.hello(status, lesson(), session("running", 0, 2.0));
    clock(&mut again, 2.0);
    video_says(&mut again, "кадр 1.96 с · калибровка -30 мс");
}

#[test]
fn a_video_that_does_not_open_says_why_and_leads_to_the_browser() {
    let mut test = window(None);
    test.wire.borrow().videos.lock().unwrap().broken =
        Some("нет декодера для этого видео (нужен H.264)".into());
    let status = status_with(json!({ "lesson": "probe-1", "session": "running" }));
    test.hello(status, lesson(), session("running", 0, 2.0));
    video_says(
        &mut test,
        "Видео не показывается: нет декодера для этого видео (нужен H.264)",
    );
    // шаг урока стоит рядом с видео и не закрывает, почему его нет
    let picture = test.window.get_by_label("Видео урока").rect();
    let step = test.window.get_by_label("Голос над музыкой").rect();
    assert!(picture.right() < step.left(), "{picture:?} {step:?}");
    test.click("открыть урок в браузере");
    assert_eq!(*test.opened.borrow(), ["http://127.0.0.1:3000/"]);
}

#[test]
fn the_video_stands_beside_the_step_and_the_mixer_takes_the_whole_width() {
    let mut test = in_lesson(1, 52.0);
    let status = status_with(json!({ "lesson": "probe-1", "session": "running", "mixerSetDb": true }));
    test.message(json!({
        "type": "state", "status": status, "session": session("running", 1, 52.0), "mirror": mixer(),
    }));
    let picture = test.window.get_by_label("Видео урока").rect();
    let step = test.window.get_by_label("Баланс").rect();
    let strip = test.window.get_by_label("Полоса урока").rect();
    assert!(picture.right() < step.left(), "видео слева от шага");
    assert!(picture.bottom() < strip.top(), "видео над полосой урока");
    assert!(
        picture.height() >= 300.0,
        "видео во всю высоту ряда: {}",
        picture.height()
    );
    // транспорт и полоса урока — одной строкой
    let play = test.window.get_by_label("Старт").rect();
    let finish = test.window.get_by_label("Закончить урок").rect();
    assert!((play.center().y - strip.center().y).abs() < 2.0);
    assert!((finish.center().y - strip.center().y).abs() < 2.0);
    // пульт во всю ширину под ними, целиком в окне
    let voice = test.window.get_by_label("Голос: фейдер").rect();
    assert!(voice.top() > strip.bottom());
    assert!(voice.left() < picture.right(), "пульт и под видео");
    let master = test.window.get_by_label("Мастер: MUTE").rect();
    assert!(
        master.bottom() <= 800.0,
        "пульт помещается в окно: {}",
        master.bottom()
    );
    // урок закончился — видео больше нет
    let mut done = session("finished", -1, 180.0);
    done["report"] = json!({ "passed": 3, "total": 4 });
    test.state(
        status_with(json!({ "lesson": "probe-1", "session": "finished" })),
        done,
    );
    assert!(test.window.query_by_label("Видео урока").is_none());
}

#[test]
fn in_a_low_window_the_video_folds_and_the_step_keeps_its_place() {
    // экран ноутбука 1280×800 с масштабом 150 %: окну остаётся 853×533 точки
    let (width, height) = (853.0, 533.0);
    let mut test = window_sized(None, Vec2::new(width, height), 1.5);
    let status = status_with(json!({ "lesson": "probe-1", "session": "running", "mixerSetDb": true }));
    test.hello(status.clone(), lesson(), session("running", 1, 52.0));
    test.message(json!({
        "type": "state", "status": status, "session": session("running", 1, 52.0), "mirror": mixer(),
    }));
    clock(&mut test, 52.0);
    assert!(
        test.window.query_by_label("Видео урока").is_none(),
        "видео свёрнуто в полоску"
    );
    let tab = test.window.get_by_label("Показать видео").rect();
    let step = test.window.get_by_label("Баланс").rect();
    let strip = test.window.get_by_label("Полоса урока").rect();
    assert!(tab.right() < step.left(), "полоска видео слева от шага");
    assert!(step.bottom() < strip.top(), "шаг над полосой урока");
    for label in ["Мастер: MUTE", "Закончить урок"] {
        let bottom = test.window.get_by_label(label).rect().bottom();
        assert!(bottom <= height, "«{label}» помещается в окно: {bottom}");
    }
    // развернули сами — видео рядом с шагом, пульт на месте
    test.click("Показать видео");
    video_says(&mut test, "кадр 52.00 с");
    let picture = test.window.get_by_label("Видео урока").rect();
    let step = test.window.get_by_label("Баланс").rect();
    assert!(picture.bottom() < strip.top() && picture.right() < step.left());
    let bottom = test.window.get_by_label("Мастер: MUTE").rect().bottom();
    assert!(bottom <= height, "пульт помещается в окно: {bottom}");
    // свернули — снова полоска, и выбор остаётся, даже когда окно растянули
    test.click("Свернуть видео");
    assert!(test.window.query_by_label("Видео урока").is_none());
    test.window.set_size(Vec2::new(1280.0, 900.0));
    test.window.run_steps(3);
    assert!(test.window.query_by_label("Видео урока").is_none());
    test.click("Показать видео");
    assert!(test.shows("Видео урока"));
    assert_eq!(
        test.wire.borrow().videos.lock().unwrap().opened.len(),
        1,
        "свёрнутое видео не закрывается и не открывается заново"
    );
}
