//! MixPilot Studio в окне MixPilot: карточка первого экрана, строка на стартовом и кнопка у заданий
//! курса «Звукоредактор». Это отдельная программа: окно просит программу MixPilot открыть её, а если
//! её на компьютере нет, ведёт на страницу загрузки.

mod common;

use common::{
    at_start, courses_reply, lessons_event, signed_status, status_with, studio, window, Test, STUDIO_PAGE,
};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_student::link::{Call, Event, Request};
use serde_json::{json, Value};

const CARD: &str = "Звукоредактор: MixPilot Studio";

/// Первый экран: режим не выбран; `studio` — что программа говорит о MixPilot Studio.
fn first_screen(studio: Value) -> Test {
    let mut test = window(None);
    test.hello(
        status_with(json!({ "mode": null, "studio": studio })),
        Value::Null,
        Value::Null,
    );
    test
}

/// Просьба открыть MixPilot Studio: на уроке или просто так.
fn open(lesson: Option<&str>) -> Request {
    Request::Call(Call::OpenStudio(lesson.map(str::to_string)))
}

fn disabled(test: &Test, label: &str) -> bool {
    test.window.get_by_label(label).accesskit_node().is_disabled()
}

#[test]
fn the_card_opens_the_program() {
    let mut test = first_screen(studio(true));
    assert!(test.shows("Монтаж, запись и сведение: уроки и свои проекты. Отдельная программа."));
    assert!(test.shows("Открыть →"));
    test.click(CARD);
    assert_eq!(test.requests(), [open(None)]);
    assert!(test.opened.borrow().is_empty(), "страница загрузки не нужна");
    // пока Studio открывается, второй щелчок ничего не делает
    assert!(test.shows("Открываем… →"));
    assert!(disabled(&test, CARD));
    test.click(CARD);
    assert_eq!(test.requests(), Vec::<Request>::new());
    test.arrive(vec![Event::Done(open(None), Ok(Value::Null))]);
    assert!(test.shows("Открыть →"));
    assert!(!disabled(&test, CARD));
    // режим не выбран: MixPilot остаётся на первом экране
    assert!(test.shows("Как занимаемся сегодня?"));
}

#[test]
fn without_the_program_the_card_leads_to_the_download_page() {
    let mut test = first_screen(studio(false));
    assert!(test.shows("Скачать →"));
    test.click(CARD);
    assert_eq!(*test.opened.borrow(), [STUDIO_PAGE]);
    assert_eq!(test.requests(), Vec::<Request>::new());
    // Studio поставили, пока окно открыто: программа сказала об этом, и карточка её открывает
    test.state(
        status_with(json!({ "mode": null, "studio": studio(true) })),
        Value::Null,
    );
    test.click(CARD);
    assert_eq!(test.requests(), [open(None)]);
}

#[test]
fn a_program_that_did_not_open_says_why() {
    let mut test = first_screen(studio(true));
    test.click(CARD);
    test.requests();
    let why = "MixPilot Studio не открылась: файл не найден";
    test.arrive(vec![Event::Done(open(None), Err(why.into()))]);
    assert!(test.shows(why));
    // можно попробовать ещё раз: прежняя ошибка уходит
    test.click(CARD);
    assert_eq!(test.requests(), [open(None)]);
    assert!(!test.shows(why));
}

#[test]
fn the_card_waits_for_the_connection() {
    let mut test = first_screen(studio(true));
    test.arrive(vec![Event::Link(false)]);
    if test.shows(CARD) {
        assert!(disabled(&test, CARD), "открывает Studio программа MixPilot");
    }
    test.arrive(vec![Event::Link(true)]);
    test.click(CARD);
    assert_eq!(test.requests(), [open(None)]);
}

#[test]
fn the_start_screen_has_a_line() {
    let mut test = at_start(None);
    test.click("MixPilot Studio — монтаж и сведение записей");
    assert_eq!(test.requests(), [open(None)]);
    test.arrive(vec![Event::Done(open(None), Ok(Value::Null))]);
    test.state(status_with(json!({ "studio": studio(false) })), Value::Null);
    test.click("Скачать MixPilot Studio — монтаж и сведение записей");
    assert_eq!(*test.opened.borrow(), [STUDIO_PAGE]);
    assert_eq!(test.requests(), Vec::<Request>::new());
}

#[test]
fn a_course_task_opens_its_lesson() {
    let task = "Открыть в Studio: Монтаж";
    // задания видны и на первом экране, и на стартовом: урок монтажа открывается с обоих
    for mode in [Value::Null, json!("home")] {
        let mut test = window(None);
        let mut status = signed_status(Some(("u-1", "Аня Смирнова")));
        status["mode"] = mode;
        test.hello(status.clone(), Value::Null, Value::Null);
        test.arrive(vec![lessons_event(), courses_reply()]);
        test.requests();
        test.click(task);
        assert_eq!(test.requests(), [open(Some("edit-1"))]);
        assert!(disabled(&test, task), "Studio уже открывается");
        test.arrive(vec![Event::Done(open(Some("edit-1")), Ok(Value::Null))]);
        assert!(!disabled(&test, task));

        // программы нет: та же строка ведёт на страницу загрузки
        status["studio"] = studio(false);
        test.state(status, Value::Null);
        test.click("Скачать Studio для урока: Монтаж");
        assert_eq!(*test.opened.borrow(), [STUDIO_PAGE]);
        assert_eq!(test.requests(), Vec::<Request>::new());
    }
}

#[test]
fn a_program_that_knows_nothing_about_studio() {
    // MixPilot до 0.25.0: карточки и строки нет, у задания — только где оно делается
    let mut status = signed_status(Some(("u-1", "Аня Смирнова")));
    status.as_object_mut().unwrap().remove("studio");
    status["mode"] = Value::Null;
    let mut test = window(None);
    test.hello(status.clone(), Value::Null, Value::Null);
    test.arrive(vec![courses_reply()]);
    assert!(test.shows("Как занимаемся сегодня?") && !test.shows(CARD));
    assert!(test.shows("в MixPilot Studio"));
    status["mode"] = json!("home");
    test.state(status, Value::Null);
    test.arrive(vec![lessons_event()]);
    assert!(test.shows("Начать урок"));
    assert!(!test.shows_part("монтаж и сведение записей"));
}
