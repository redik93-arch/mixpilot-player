//! Пульт урока в окне: каналы, возвраты эффектов и мастер; фейдеры, MUTE и гейн шлют программе
//! команды, как страница ученика.

mod common;

use common::{in_lesson, mixer, session, status_with, Test};
use egui::Pos2;
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_student::link::Event;
use serde_json::{json, Value};

/// Урок идёт, программа прислала пульт. `faders` — программа принимает фейдеры в дБ.
fn with_mixer(faders: bool) -> Test {
    let mut test = in_lesson(1, 52.0);
    let status = status_with(json!({ "lesson": "probe-1", "session": "running", "mixerSetDb": faders }));
    test.message(json!({
        "type": "state", "status": status, "session": session("running", 1, 52.0), "mirror": mixer(),
    }));
    test
}

/// Что окно говорит экранному диктору о ручке: её значение словами.
fn value(test: &Test, label: &str) -> String {
    test.window
        .get_by_label(label)
        .accesskit_node()
        .value()
        .unwrap_or_default()
}

/// Кнопка нажата (MUTE включён).
fn selected(test: &Test, label: &str) -> bool {
    matches!(
        test.window.get_by_label(label).accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True)
    )
}

/// Середина ручки и её края по высоте и ширине.
fn rect_of(test: &Test, label: &str) -> egui::Rect {
    test.window.get_by_label(label).rect()
}

/// Команды пульта, которые ушли программе.
fn knobs(test: &Test, kind: &str) -> Vec<Value> {
    test.sent().into_iter().filter(|c| c["type"] == kind).collect()
}

#[test]
fn the_lesson_mixer_is_under_the_transport() {
    let test = with_mixer(true);
    assert_eq!(value(&test, "Голос: фейдер"), "−6.0 дБ");
    assert_eq!(value(&test, "Музыка: фейдер"), "−∞ дБ");
    assert_eq!(value(&test, "Бас: фейдер"), "0.0 дБ");
    assert_eq!(value(&test, "FX1 · Plate: фейдер"), "−∞ дБ");
    assert_eq!(value(&test, "Мастер: фейдер"), "−3.5 дБ");
    assert!(selected(&test, "Музыка: MUTE"), "музыка закрыта");
    assert!(!selected(&test, "Голос: MUTE"));
    assert!(selected(&test, "FX1 · Plate: MUTE"));
    // гейн дорожки дома подписан по шкале преампа пульта
    assert_eq!(value(&test, "Голос: гейн"), "+24.0 дБ");
    assert!(
        test.window.query_by_label("Бас: гейн").is_none(),
        "у баса гейна нет"
    );
    assert!(test.shows_part("EQ, компрессор и эффекты — на странице /mixer"));
    // пульт под транспортом
    let transport = rect_of(&test, "Закончить урок");
    assert!(rect_of(&test, "Голос: фейдер").top() > transport.bottom());
}

#[test]
fn a_fader_follows_the_mouse() {
    let mut test = with_mixer(true);
    let fader = rect_of(&test, "Голос: фейдер");
    let x = fader.center().x;
    // тянем ручку до самого верха: +10 дБ
    test.drag(
        Pos2::new(x, fader.bottom() - fader.height() * 54.0 / 70.0),
        Pos2::new(x, fader.top()),
    );
    let sent = knobs(&test, "mixer-set-db");
    assert!(!sent.is_empty());
    assert!(sent.iter().all(|c| c["key"] == "i.0.mix"));
    assert_eq!(
        sent.last().unwrap()["db"],
        json!(10.0),
        "последнее значение доходит всегда"
    );
    assert_eq!(
        value(&test, "Голос: фейдер"),
        "+10.0 дБ",
        "окно держит своё, пока программа не ответила"
    );
    // щелчок у самого низа — −∞, программе уходит −200
    test.press(Pos2::new(x, fader.bottom() - 0.5));
    assert_eq!(knobs(&test, "mixer-set-db").last().unwrap()["db"], json!(-200.0));
    // двойной щелчок — 0 дБ
    test.double_click(Pos2::new(x, fader.center().y));
    assert_eq!(knobs(&test, "mixer-set-db").last().unwrap()["db"], json!(0.0));
}

#[test]
fn mute_and_the_track_gain() {
    let mut test = with_mixer(true);
    test.click("Музыка: MUTE");
    assert_eq!(
        knobs(&test, "mixer-set"),
        [json!({ "type": "mixer-set", "key": "i.1.mute", "value": 0 })]
    );
    test.click("Мастер: MUTE");
    assert_eq!(
        knobs(&test, "mixer-set"),
        [json!({ "type": "mixer-set", "key": "m.mute", "value": 1 })]
    );
    // гейн голоса — до правого края: +24 дБ к дорожке, на шкале преампа +48
    let gain = rect_of(&test, "Голос: гейн");
    test.drag(gain.center(), Pos2::new(gain.right() + 20.0, gain.center().y));
    let sent = knobs(&test, "gain");
    assert_eq!(
        sent.last().unwrap(),
        &json!({ "type": "gain", "channel": 1, "db": 24.0 })
    );
    assert_eq!(value(&test, "Голос: гейн"), "+48.0 дБ");
}

#[test]
fn an_older_program_keeps_the_faders_still() {
    let mut test = with_mixer(false);
    assert!(test
        .window
        .get_by_label("Голос: фейдер")
        .accesskit_node()
        .is_disabled());
    let fader = rect_of(&test, "Голос: фейдер");
    test.drag(fader.center(), Pos2::new(fader.center().x, fader.top()));
    assert_eq!(knobs(&test, "mixer-set-db"), Vec::<Value>::new());
    assert_eq!(value(&test, "Голос: фейдер"), "−6.0 дБ");
    // MUTE и гейн старая программа понимает
    test.click("Голос: MUTE");
    assert_eq!(
        knobs(&test, "mixer-set"),
        [json!({ "type": "mixer-set", "key": "i.0.mute", "value": 1 })]
    );
}

#[test]
fn before_the_first_start_channels_open_right_here() {
    let mut test = with_mixer(true);
    let mut fresh = session("running", 0, 0.0);
    fresh["everPlayed"] = json!(false);
    let status = status_with(json!({ "lesson": "probe-1", "session": "running", "mixerSetDb": true }));
    test.message(json!({ "type": "state", "status": status, "session": fresh, "mirror": mixer() }));
    assert!(test.shows("Пульт в стартовом состоянии."));
    assert!(test.shows("Каналы закрыты: сними MUTE, подними фейдер и нажми ▶ или пробел."));
    // EQ и эффекты у этой программы — на странице /mixer: строка под пультом
    assert!(test.shows_part("EQ, компрессор и эффекты — на странице /mixer"));
    // старая программа: фейдеры в окне не двигаются, подсказка ведёт на планшет
    let status = status_with(json!({ "lesson": "probe-1", "session": "running" }));
    let mut fresh = session("running", 0, 0.0);
    fresh["everPlayed"] = json!(false);
    test.message(json!({ "type": "state", "status": status, "session": fresh, "mirror": mixer() }));
    assert!(test.shows_part("открой их на пульте — страница /mixer"));
    assert!(test.shows_part("Фейдеры, EQ и эффекты — на странице /mixer"));
}

#[test]
fn a_fader_held_long_sends_no_more_than_the_page() {
    let mut test = with_mixer(true);
    let fader = rect_of(&test, "Бас: фейдер");
    let x = fader.center().x;
    let start = Pos2::new(x, fader.center().y);
    test.window.event(egui::Event::PointerMoved(start));
    test.window.step();
    test.window.event(egui::Event::PointerButton {
        pos: start,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    test.window.step();
    // 20 кадров подряд ручка ползёт вверх: кадры в тесте идут быстрее 40 мс
    for k in 1..=20 {
        test.window
            .event(egui::Event::PointerMoved(Pos2::new(x, start.y - k as f32 * 2.0)));
        test.window.step();
    }
    let moving = knobs(&test, "mixer-set-db");
    assert!(
        !moving.is_empty() && moving.len() < 20,
        "ушло {} значений на 20 кадров",
        moving.len()
    );
    let end = Pos2::new(x, start.y - 40.0);
    test.window.event(egui::Event::PointerButton {
        pos: end,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    test.window.run_steps(3);
    let last = knobs(&test, "mixer-set-db");
    let expected = mixpilot_student::mirror::fader_db(f64::from((fader.bottom() - end.y) / fader.height()));
    let got = last.last().unwrap()["db"].as_f64().unwrap();
    assert!(
        (got - expected).abs() < 1e-6,
        "отпустили на {expected}, ушло {got}"
    );
}

#[test]
fn without_the_link_the_mixer_steps_aside() {
    let mut test = with_mixer(true);
    test.arrive(vec![Event::Link(false)]);
    assert!(
        test.window.query_by_label("Голос: фейдер").is_none(),
        "замершие метры не показываем"
    );
    assert!(test.shows("Пульт урока — на странице /mixer"));
    // связь вернулась — программа присылает пульт снова
    test.arrive(vec![Event::Link(true)]);
    let status = status_with(json!({ "lesson": "probe-1", "session": "running", "mixerSetDb": true }));
    test.message(json!({
        "type": "state", "status": status, "session": session("running", 1, 52.0), "mirror": mixer(),
    }));
    assert_eq!(value(&test, "Голос: фейдер"), "−6.0 дБ");
}
