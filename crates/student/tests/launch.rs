//! Окно, которое MixPilot открывает вместо страницы в браузере: стенд окно ведёт само (а страницу
//! открывает, только если ученик попросил, и уступает ей место), второй запуск MixPilot показывает
//! уже открытое окно, а окно, запущенное само по себе, запускает MixPilot.

mod common;

use common::{status_with, window, window_with};
use egui::{ViewportCommand, ViewportId};
use mixpilot_student::app::StudentApp;
use mixpilot_student::link::{Call, Event, Request};
use serde_json::{json, Value};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

/// Состояние программы на стенде; `windows` — сколько окон ученика она видит.
fn stand(windows: u32) -> Value {
    status_with(json!({
        "mode": "stand", "home": false, "mixerHost": "192.168.0.101",
        "windows": windows,
    }))
}

#[test]
fn a_page_that_does_not_open_leaves_the_button() {
    let mut test = window(None);
    test.hello(stand(1), Value::Null, Value::Null);
    test.requests();
    test.click("открой урок на странице в браузере");
    assert_eq!(test.requests(), [Request::Call(Call::OpenPage)]);
    assert!(test.shows("Открываю страницу ученика в браузере…"));
    assert!(test.shows("Это окно закроется само, когда страница откроется."));
    assert!(
        !test.shows("Открыть страницу в браузере"),
        "пока страница открывается, кнопки нет"
    );
    test.arrive(vec![Event::Done(
        Request::Call(Call::OpenPage),
        Err("нет tools\\launch.mjs".into()),
    )]);
    assert!(test.shows("Страница сама не открылась: нет tools\\launch.mjs"));
    test.click("Открыть страницу в браузере");
    assert_eq!(*test.opened.borrow(), ["http://127.0.0.1:3000/"]);
    // страницу открыли кнопкой: окно на месте, его закрывают как обычно
    test.state(stand(2), Value::Null);
    assert!(!test.window.state().quitting());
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
    assert_eq!(test.mode(), "Со стендом");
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
    assert!(test.shows_part("стенд на этот раз ведёт страница ученика в браузере"));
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
    assert_eq!(test.mode(), "Со стендом", "стенд снова в окне");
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

/// Дать окну запускать MixPilot через `after` после открытия; `started` — сколько раз оно это сделало.
/// Сроки в тестах — «час» и «сразу»: на медленной машине короткий срок вышел бы раньше первой проверки.
fn starter(started: &Rc<Cell<u32>>, after: Duration) -> impl FnOnce(&mut StudentApp) + 'static {
    let count = started.clone();
    move |app| {
        app.set_starter(
            after,
            Box::new(move || {
                count.set(count.get() + 1);
                true
            }),
        )
    }
}
const HOUR: Duration = Duration::from_secs(3600);

#[test]
fn a_window_started_alone_starts_mixpilot_once() {
    let started = Rc::new(Cell::new(0));
    let mut test = window_with(starter(&started, HOUR));
    assert!(test.shows("Связываемся с программой MixPilot…"));
    assert_eq!(started.get(), 0, "срок ещё не вышел");
    starter(&started, Duration::ZERO)(test.window.state_mut());
    test.window.run_steps(2);
    assert_eq!(started.get(), 1);
    assert!(test.shows("Запускаю программу MixPilot…"));
    assert!(test.shows("Обычно это несколько секунд: окно подключится само."));
    test.window.run_steps(3);
    assert_eq!(started.get(), 1, "запускает один раз");
    test.hello(status_with(json!({ "windows": 1 })), Value::Null, Value::Null);
    assert!(test.shows("Начать урок"));
}

/// На Mac остальное запускает само окно: сразу, не ожидая, найдётся ли программа.
#[test]
fn a_mac_window_starts_mixpilot_itself() {
    let started = Rc::new(Cell::new(0));
    let count = started.clone();
    let mut test = window_with(move |app| {
        app.start_now(|| {
            count.set(count.get() + 1);
            true
        })
    });
    assert_eq!(started.get(), 1);
    assert!(test.shows("Запускаю программу MixPilot…"));
    test.hello(status_with(json!({ "windows": 1 })), Value::Null, Value::Null);
    assert!(test.shows("Начать урок"));
    assert_eq!(started.get(), 1);
}

#[test]
fn a_window_that_finds_mixpilot_starts_nothing() {
    let started = Rc::new(Cell::new(0));
    let mut test = window_with(starter(&started, HOUR));
    test.hello(status_with(json!({ "windows": 1 })), Value::Null, Value::Null);
    // срок выходит, когда программа уже нашлась
    starter(&started, Duration::ZERO)(test.window.state_mut());
    test.window.run_steps(2);
    assert_eq!(started.get(), 0);
    // программа потом остановилась: окно не поднимает её назад
    test.arrive(vec![Event::Link(false)]);
    test.window.run_steps(4);
    assert_eq!(started.get(), 0);
}
