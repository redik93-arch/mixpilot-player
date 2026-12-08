//! Окно, которое MixPilot открывает вместо страницы в браузере: курс «Звукоредактор» окно отдаёт
//! странице ученика и уступает ей место, стенд ведёт само (а страницу открывает, только если ученик
//! попросил), второй запуск MixPilot показывает уже открытое окно, а окно, запущенное само по
//! себе, запускает MixPilot.

mod common;

use common::{status_with, window, window_with};
use egui::{ViewportCommand, ViewportId};
use mixpilot_student::link::{Call, Event, Request};
use serde_json::{json, Value};
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Состояние программы в курсе «Звукоредактор»; `windows` — сколько окон ученика она видит.
fn editor(windows: u32) -> Value {
    status_with(json!({ "mode": "editor", "home": false, "editor": true, "audio": null, "windows": windows }))
}

/// Состояние программы на стенде: записи играет свой плеер.
fn stand(windows: u32) -> Value {
    status_with(json!({
        "mode": "stand", "home": false, "standPlayer": "native", "mixerHost": "192.168.0.101",
        "windows": windows,
    }))
}

#[test]
fn the_editor_course_opens_on_the_page_and_the_window_steps_aside() {
    let mut test = window(None);
    test.hello(editor(1), Value::Null, Value::Null);
    assert_eq!(
        test.requests(),
        [Request::Call(Call::OpenPage)],
        "окно попросило программу открыть страницу ученика"
    );
    assert!(test.shows("Открываю страницу ученика в браузере…"));
    assert!(test.shows("Это окно закроется само, когда страница откроется."));
    assert!(test.shows_part("Курс «Звукоредактор» — на странице ученика в браузере"));
    assert!(
        !test.shows("Открыть страницу в браузере"),
        "пока страница открывается, кнопки нет"
    );
    test.arrive(vec![Event::Done(Request::Call(Call::OpenPage), Ok(Value::Null))]);
    test.state(editor(1), Value::Null);
    assert!(
        !test.window.state().quitting(),
        "страница ещё не подключилась — окно ждёт"
    );
    assert_eq!(test.requests(), [], "просьба одна");
    // страница подключилась к программе: окон ученика два — это окно больше не нужно
    test.state(editor(2), Value::Null);
    assert!(test.window.state().quitting());
}

#[test]
fn a_page_that_does_not_open_leaves_the_button() {
    let mut test = window(None);
    test.hello(editor(1), Value::Null, Value::Null);
    test.requests();
    test.arrive(vec![Event::Done(
        Request::Call(Call::OpenPage),
        Err("нет tools\\launch.mjs".into()),
    )]);
    assert!(test.shows("Страница сама не открылась: нет tools\\launch.mjs"));
    test.click("Открыть страницу в браузере");
    assert_eq!(*test.opened.borrow(), ["http://127.0.0.1:3000/"]);
    // страницу открыли кнопкой: окно на месте, его закрывают как обычно
    test.state(editor(2), Value::Null);
    assert!(!test.window.state().quitting());
}

#[test]
fn choosing_the_editor_course_again_opens_the_page_again() {
    let mut test = window(None);
    test.hello(editor(1), Value::Null, Value::Null);
    assert_eq!(test.requests(), [Request::Call(Call::OpenPage)]);
    test.arrive(vec![Event::Done(
        Request::Call(Call::OpenPage),
        Err("не вышло".into()),
    )]);
    test.click("Сменить режим");
    assert_eq!(test.requests(), [Request::Mode(None)]);
    test.arrive(vec![Event::Saved(Ok(()))]);
    test.state(status_with(json!({ "mode": null, "windows": 1 })), Value::Null);
    assert!(test.shows("Как занимаемся сегодня?"));
    test.state(editor(1), Value::Null);
    assert_eq!(
        test.requests(),
        [Request::Call(Call::OpenPage)],
        "«Звукоредактор» выбрали снова"
    );
}

#[test]
fn the_stand_stays_in_the_window() {
    let mut test = window(None);
    test.hello(stand(1), Value::Null, Value::Null);
    assert_eq!(
        test.requests(),
        [Request::Lessons],
        "окно на стартовом экране стенда, страница не нужна"
    );
    assert!(test.shows("со стендом Ui24R"));
    test.state(stand(2), Value::Null);
    assert!(
        !test.window.state().quitting(),
        "вторая страница на стенде окно не закрывает"
    );
}

#[test]
fn the_stand_goes_to_the_page_only_when_asked_and_comes_back_next_time() {
    let mut test = window(None);
    test.hello(stand(1), Value::Null, Value::Null);
    test.requests();
    test.click("открой урок на странице в браузере");
    assert_eq!(
        test.requests(),
        [Request::Call(Call::OpenPage)],
        "ученик попросил страницу: окно просит программу открыть её"
    );
    assert!(test.shows_part("Стенд на этот раз ведёт страница ученика в браузере"));
    test.arrive(vec![Event::Done(Request::Call(Call::OpenPage), Ok(Value::Null))]);
    test.state(stand(1), Value::Null);
    assert!(!test.window.state().quitting(), "страница ещё не подключилась");
    test.state(stand(2), Value::Null);
    assert!(
        test.window.state().quitting(),
        "страница подключилась — окно уступает ей стенд"
    );
}

#[test]
fn after_changing_the_mode_the_stand_is_in_the_window_again() {
    let mut test = window(None);
    test.hello(stand(1), Value::Null, Value::Null);
    test.requests();
    test.click("открой урок на странице в браузере");
    test.arrive(vec![Event::Done(
        Request::Call(Call::OpenPage),
        Err("не вышло".into()),
    )]);
    test.click("Сменить режим");
    test.arrive(vec![Event::Saved(Ok(()))]);
    test.state(status_with(json!({ "mode": null, "windows": 1 })), Value::Null);
    test.requests();
    test.state(stand(1), Value::Null);
    assert!(test.shows("со стендом Ui24R"), "стенд снова в окне");
    assert!(
        !test.requests().contains(&Request::Call(Call::OpenPage)),
        "страницу больше не просят"
    );
}

#[test]
fn home_lessons_stay_in_the_window() {
    let mut test = window(None);
    test.hello(status_with(json!({ "windows": 1 })), Value::Null, Value::Null);
    assert_eq!(
        test.requests(),
        [Request::Lessons],
        "окно на стартовом экране, страница не нужна"
    );
    test.state(status_with(json!({ "windows": 2 })), Value::Null);
    assert!(
        !test.window.state().quitting(),
        "вторая страница дома окно не закрывает"
    );
}

/// Команды окну Windows за последний кадр.
fn commands(test: &common::Test) -> Vec<ViewportCommand> {
    test.window.output().viewport_output[&ViewportId::ROOT]
        .commands
        .clone()
}

#[test]
fn a_second_start_brings_the_open_window_forward() {
    let mut test = window(None);
    test.hello(status_with(json!({ "windows": 1 })), Value::Null, Value::Null);
    let front = mixpilot_student::model::ServerMessage::parse(r#"{"type":"front"}"#).unwrap();
    test.wire.borrow_mut().inbox.push(Event::Message(front));
    test.window.step();
    let first = commands(&test);
    assert!(first.contains(&ViewportCommand::Minimized(false)), "{first:?}");
    assert!(first.contains(&ViewportCommand::Focus), "{first:?}");
    // свёрнутое окно разворачивается не сразу — поверх остальных его просят ещё раз
    test.window.step();
    assert!(commands(&test).contains(&ViewportCommand::Focus));
    test.window.step();
    assert!(
        !commands(&test).contains(&ViewportCommand::Focus),
        "только два раза"
    );
}

/// Крутить кадры, пока не выйдет время или не случится `done`.
fn wait_until(test: &mut common::Test, limit: Duration, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() && start.elapsed() < limit {
        test.window.step();
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_window_started_alone_starts_mixpilot_once() {
    let started = Rc::new(Cell::new(0));
    let count = started.clone();
    let mut test = window_with(move |app| {
        app.set_starter(
            Duration::from_millis(300),
            Box::new(move || {
                count.set(count.get() + 1);
                true
            }),
        )
    });
    assert!(test.shows("Связываемся с программой MixPilot…"));
    let seen = started.clone();
    wait_until(&mut test, Duration::from_secs(5), move || seen.get() > 0);
    assert_eq!(started.get(), 1);
    test.window.run_steps(2);
    assert!(test.shows("Запускаю программу MixPilot…"));
    assert!(test.shows("Обычно это несколько секунд: окно подключится само."));
    std::thread::sleep(Duration::from_millis(400));
    test.window.run_steps(3);
    assert_eq!(started.get(), 1, "запускает один раз");
    test.hello(status_with(json!({ "windows": 1 })), Value::Null, Value::Null);
    assert!(test.shows("Начать урок"));
}

#[test]
fn a_window_that_finds_mixpilot_starts_nothing() {
    let started = Rc::new(Cell::new(0));
    let count = started.clone();
    let mut test = window_with(move |app| {
        app.set_starter(
            Duration::from_millis(300),
            Box::new(move || {
                count.set(count.get() + 1);
                true
            }),
        )
    });
    test.hello(status_with(json!({ "windows": 1 })), Value::Null, Value::Null);
    // программа потом остановилась: окно не поднимает её назад
    test.arrive(vec![Event::Link(false)]);
    std::thread::sleep(Duration::from_millis(500));
    test.window.run_steps(4);
    assert_eq!(started.get(), 0);
}
