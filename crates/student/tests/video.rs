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
    test.click("открыть урок в браузере");
    assert_eq!(*test.opened.borrow(), ["http://127.0.0.1:3000/"]);
}

#[test]
fn the_video_stands_above_the_lesson_strip_and_leaves_room_for_the_mixer() {
    let mut test = in_lesson(1, 52.0);
    let status = status_with(json!({ "lesson": "probe-1", "session": "running", "mixerSetDb": true }));
    test.message(json!({
        "type": "state", "status": status, "session": session("running", 1, 52.0), "mirror": mixer(),
    }));
    let picture = test.window.get_by_label("Видео урока").rect();
    let strip = test.window.get_by_label("Полоса урока").rect();
    assert!(picture.bottom() < strip.top(), "видео над полосой урока");
    assert!(
        picture.height() >= 140.0,
        "видео не меньше 140 точек: {}",
        picture.height()
    );
    let master = test.window.get_by_label("Мастер: MUTE").rect();
    assert!(
        master.bottom() <= 800.0,
        "пульт помещается в окно: {}",
        master.bottom()
    );
    let hint = test.window.get_by_label("открыть пульт в браузере").rect();
    assert!(
        hint.bottom() <= 800.0,
        "подсказка под пультом помещается в окно: {}",
        hint.bottom()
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
fn in_a_low_window_the_video_stands_over_the_step() {
    // экран ноутбука 1280×800 с масштабом 150 %: окну остаётся 853×533 точки
    let (width, height) = (853.0, 533.0);
    let mut test = window_sized(None, Vec2::new(width, height), 1.5);
    let status = status_with(json!({ "lesson": "probe-1", "session": "running", "mixerSetDb": true }));
    test.hello(status.clone(), lesson(), session("running", 1, 52.0));
    test.message(json!({
        "type": "state", "status": status, "session": session("running", 1, 52.0), "mirror": mixer(),
    }));
    clock(&mut test, 52.0);
    video_says(&mut test, "кадр 52.00 с");
    let picture = test.window.get_by_label("Видео урока").rect();
    let strip = test.window.get_by_label("Полоса урока").rect();
    let step = test.window.get_by_label("Баланс").rect();
    assert!(picture.left() > strip.right(), "видео справа от полосы урока");
    assert!(picture.bottom() < step.top(), "видео над шагом");
    assert!(picture.height() >= 140.0, "видео: {}", picture.height());
    for label in ["Мастер: MUTE", "открыть пульт в браузере"] {
        let bottom = test.window.get_by_label(label).rect().bottom();
        assert!(bottom <= height, "«{label}» помещается в окно: {bottom}");
    }
    // окно растянули — видео возвращается под полосу урока
    test.window.set_size(Vec2::new(1280.0, 900.0));
    test.window.run_steps(3);
    let picture = test.window.get_by_label("Видео урока").rect();
    let strip = test.window.get_by_label("Полоса урока").rect();
    assert!(picture.bottom() < strip.top(), "видео над полосой урока");
}
