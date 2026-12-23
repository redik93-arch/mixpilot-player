//! Вход через MChat в окне ученика: экран входа, код для телефона, список тех, кто уже входил,
//! задания из курсов, журнал работы и итог урока для MChat. Программу играет сам тест.

mod common;

use common::{
    account, courses_reply, idle_link, journal, lessons_event, session, signed_status, status_with,
    two_profiles, window,
};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_student::link::{AccountCall, Event, JournalCall, Request};
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};

fn disabled(test: &common::Test, label: &str) -> bool {
    test.window.get_by_label(label).accesskit_node().is_disabled()
}

#[test]
fn nobody_signed_in_sees_only_the_sign_in() {
    let mut test = window(None);
    test.hello(signed_status(None), Value::Null, Value::Null);
    assert!(test.shows("Ученик: вход через MChat"));
    assert!(test.shows_part("Сначала войди через свой аккаунт MChat"));
    // дальше экрана входа не пускают: ни уроков, ни выбора режима
    assert!(!test.shows("Начать урок"));
    assert!(!test.shows("Как занимаемся сегодня?"));
    assert!(test.requests().is_empty(), "уроки до входа не нужны");
    // журнал уходит и до входа: строка с выключателем видна сразу
    assert!(test.shows("Журнал работы программы уходит в MChat"));
    assert!(test.shows_part("Уже занимался на этом компьютере?"));
    assert!(test.shows("Меня нет в списке — войти через MChat"));
    assert!(test.shows("нужно войти заново"));

    // выбрать себя из списка: пока программа отвечает, кнопки входа не нажимаются
    test.click("Это я: Аня Смирнова");
    assert_eq!(
        test.requests(),
        [Request::Account(AccountCall::Select("u-1".into()))]
    );
    assert!(disabled(&test, "Меня нет в списке — войти через MChat"));
    test.arrive(vec![Event::Done(
        Request::Account(AccountCall::Select("u-1".into())),
        Ok(json!({ "ok": true })),
    )]);
    assert!(!disabled(&test, "Меня нет в списке — войти через MChat"));

    // программа приняла: стартовый экран, имя — из MChat, поля для имени нет
    test.state(signed_status(Some(("u-1", "Аня Смирнова"))), Value::Null);
    let asked = test.requests();
    assert!(asked.contains(&Request::Lessons), "{asked:?}");
    assert!(
        asked.contains(&Request::Courses),
        "задания из курсов вошедшего: {asked:?}"
    );
    test.arrive(vec![lessons_event()]);
    assert!(test.shows("Сменить ученика"));
    assert!(test.shows("Выйти и забыть на этом компьютере"));
    assert!(
        test.window.query_by_role(Role::TextInput).is_none(),
        "имя не набирают"
    );
    // кто вошёл, видно и в строке состояния
    assert!(test.window.query_all_by_label("Аня Смирнова").count() >= 2);
    test.click("Начать урок");
    assert_eq!(
        test.sent(),
        [
            json!({ "type": "start", "lessonId": "probe-1", "student": "Аня Смирнова", "startState": "preset" })
        ]
    );
}

/// Строки учеников и вход по коду — крупные кнопки во всю ширину блока, а не строки, похожие на поле
/// ввода (снимок владельца 18.12.2026). Строку ученика нажимают и с клавиатуры.
#[test]
fn the_sign_in_buttons_are_big() {
    let mut test = window(None);
    test.hello(signed_status(None), Value::Null, Value::Null);
    let row = test.window.get_by_label("Это я: Аня Смирнова").rect();
    let code = test
        .window
        .get_by_label("Меня нет в списке — войти через MChat")
        .rect();
    let again = test.window.get_by_label("Войти заново: Боря").rect();
    let cross = test
        .window
        .get_by_label("Убрать «Боря» из списка на этом компьютере")
        .rect();
    assert!(row.height() >= 60.0, "строка ученика — крупная кнопка: {row:?}");
    assert!(code.height() >= 48.0, "вход по коду — крупная кнопка: {code:?}");
    assert!(
        row.width() > 500.0 && (code.width() - row.width()).abs() < 1.0,
        "обе во всю ширину блока: {row:?}, {code:?}"
    );
    assert!(code.top() > row.bottom(), "вход по коду — под списком");
    assert!(
        again.height() >= 34.0 && cross.height() >= 34.0,
        "кнопки в строке отключённого ученика не мелкие: {again:?}, {cross:?}"
    );

    // Tab дошёл до строки, Enter — выбрать себя
    test.window.get_by_label("Это я: Аня Смирнова").focus();
    test.window.run_steps(2);
    test.key(egui::Modifiers::NONE, egui::Key::Enter);
    assert_eq!(
        test.requests(),
        [Request::Account(AccountCall::Select("u-1".into()))]
    );
    // пока программа отвечает, строки не нажимаются
    assert!(disabled(&test, "Это я: Аня Смирнова"));
}

#[test]
fn a_new_student_signs_in_with_a_phone() {
    let mut test = window(None);
    let mut status = signed_status(None);
    status["account"]["profiles"] = json!([]);
    test.hello(status.clone(), Value::Null, Value::Null);
    assert!(test.shows_part("Появится QR-код: вход подтверждается со своего телефона на mchat-ai.com"));
    test.click("Войти через MChat");
    assert_eq!(test.requests(), [Request::Account(AccountCall::Link)]);
    assert!(test.shows("Прошу код у MChat…"));

    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as f64;
    status["account"]["link"] = json!({
        "phase": "waiting", "code": "1234-5678", "url": "https://mchat-ai.com/link?c=12345678",
        "manualUrl": "https://mchat-ai.com/link", "expiresAt": now + 300_000.0, "note": null,
    });
    test.state(status.clone(), Value::Null);
    test.arrive(vec![Event::Done(
        Request::Account(AccountCall::Link),
        Ok(Value::Null),
    )]);
    assert!(test.shows("QR-код для входа через MChat"));
    assert!(test.shows("Код входа 1234-5678"));
    assert!(test.shows("mchat-ai.com/link"));
    assert!(test.shows_part("Код действует ещё 4:") || test.shows("Код действует ещё 5:00."));
    test.click("Отмена");
    assert_eq!(test.requests(), [Request::Account(AccountCall::Cancel)]);

    // код истёк: сказать и дать новый
    status["account"]["link"] = json!({ "phase": "expired", "code": null, "url": null, "manualUrl": null,
                                         "expiresAt": null, "note": null });
    test.state(status.clone(), Value::Null);
    test.arrive(vec![Event::Done(
        Request::Account(AccountCall::Cancel),
        Ok(Value::Null),
    )]);
    assert!(test.shows_part("Код истёк: он действует десять минут."));
    test.click("Получить новый код");
    assert_eq!(test.requests(), [Request::Account(AccountCall::Link)]);
    // программа отказала: её слова на экране
    test.arrive(vec![Event::Done(
        Request::Account(AccountCall::Link),
        Err("идёт урок — сначала закончи его".into()),
    )]);
    assert!(test.shows("идёт урок — сначала закончи его"));

    // вход выключен в настройках установки
    status["account"]["enabled"] = json!(false);
    status["account"]["link"] = idle_link();
    test.state(status, Value::Null);
    assert!(test.shows_part("Вход через MChat выключен в настройках этой установки"));
    assert!(disabled(&test, "Войти через MChat"));
}

#[test]
fn forgetting_a_student_asks_first() {
    let mut test = window(None);
    test.hello(signed_status(None), Value::Null, Value::Null);
    test.click("Убрать «Боря» из списка на этом компьютере");
    assert!(test.shows("Убрать «Боря» с этого компьютера?"));
    assert!(
        test.requests().is_empty(),
        "без подтверждения ничего не убирается"
    );
    test.click("Отмена");
    assert!(!test.shows("Убрать «Боря» с этого компьютера?"));
    assert!(test.requests().is_empty());

    test.click("Убрать «Боря» из списка на этом компьютере");
    test.click("Убрать");
    assert_eq!(
        test.requests(),
        [Request::Account(AccountCall::Forget("u-2".into()))]
    );
    assert!(!test.shows("Убрать «Боря» с этого компьютера?"));
    // здесь убрали, а сайт не узнал
    test.arrive(vec![Event::Done(
        Request::Account(AccountCall::Forget("u-2".into())),
        Ok(json!({ "unlinked": false })),
    )]);
    assert!(test.shows_part("до MChat достучаться не вышло"));

    // «Войти» у отключённого ученика — тот же вход по коду
    test.click("Войти заново: Боря");
    assert_eq!(test.requests(), [Request::Account(AccountCall::Link)]);
}

#[test]
fn the_signed_in_student_can_step_away() {
    let mut test = window(None);
    test.hello(
        signed_status(Some(("u-1", "Аня Смирнова"))),
        Value::Null,
        Value::Null,
    );
    test.arrive(vec![lessons_event()]);
    test.requests();
    test.click("Сменить ученика");
    assert_eq!(test.requests(), [Request::Account(AccountCall::SignOut)]);
    test.arrive(vec![Event::Done(
        Request::Account(AccountCall::SignOut),
        Ok(Value::Null),
    )]);
    test.click("Выйти и забыть на этом компьютере");
    test.click("Убрать");
    assert_eq!(
        test.requests(),
        [Request::Account(AccountCall::Forget("u-1".into()))]
    );
}

#[test]
fn course_tasks_pick_a_lesson() {
    let mut test = window(None);
    test.hello(
        signed_status(Some(("u-1", "Аня Смирнова"))),
        Value::Null,
        Value::Null,
    );
    let asked = test.requests();
    assert!(asked.contains(&Request::Courses), "{asked:?}");
    test.arrive(vec![lessons_event(), courses_reply()]);
    assert!(test.shows("Задания из курсов MChat"));
    assert!(test.shows("Курс «Звукооператор с нуля»: пройдено 25 %"));
    assert!(test.shows("сдано 5 декабря"));
    assert!(
        test.shows("Открыть в Studio: Монтаж") && !test.shows("Выбрать: Монтаж"),
        "урок «Звукоредактора» здесь не выбирают: он в MixPilot Studio"
    );
    assert!(test.shows("этого урока нет в этой версии MixPilot — обнови программу"));
    assert!(test.shows_part("он ещё закрыт, но практику можно сдать заранее"));
    // «Выбрать» ставит урок в список «Урок»
    assert_eq!(test.window.state().form().lesson, "probe-1");
    test.click("Выбрать: Пробный урок: реверберация");
    assert_eq!(test.window.state().form().lesson, "probe-2");
    assert!(test.shows("выбран ниже"));
    // страница курса на сайте — в браузере
    test.click("Звукооператор с нуля");
    assert_eq!(*test.opened.borrow(), ["https://mchat-ai.com/courses/c1"]);

    test.click("обновить");
    assert_eq!(test.requests(), [Request::RefreshCourses]);
    // сайт ответил о заданиях заново: программа сменила номер — окно перечитывает
    let mut status = signed_status(Some(("u-1", "Аня Смирнова")));
    status["account"]["courses"] = json!({ "rev": 2, "checking": false, "known": true });
    test.state(status, Value::Null);
    assert_eq!(test.requests(), [Request::Courses]);
}

#[test]
fn the_journal_notice_and_its_switch() {
    let mut test = window(None);
    let mut status = signed_status(Some(("u-1", "Аня Смирнова")));
    status["journal"] = journal(true, false);
    test.hello(status.clone(), Value::Null, Value::Null);
    test.arrive(vec![lessons_event()]);
    assert!(test.shows("MixPilot отправляет в MChat журнал работы"));
    assert!(
        !test.shows("Журнал работы программы уходит в MChat"),
        "строка — после предупреждения"
    );
    test.click("Не отправлять");
    assert!(test.requests().contains(&Request::Journal(JournalCall::Refuse)));
    test.arrive(vec![Event::Done(
        Request::Journal(JournalCall::Refuse),
        Ok(Value::Null),
    )]);
    status["journal"] = journal(false, true);
    test.state(status.clone(), Value::Null);
    assert!(!test.shows("MixPilot отправляет в MChat журнал работы"));
    assert!(test.shows("Журнал работы программы в MChat не отправляется"));
    test.click("отправлять");
    assert_eq!(test.requests(), [Request::Journal(JournalCall::Send(true))]);
    test.arrive(vec![Event::Done(
        Request::Journal(JournalCall::Send(true)),
        Err("нет связи с программой MixPilot — она остановилась".into()),
    )]);
    assert!(test.shows("нет связи с программой MixPilot — она остановилась"));
}

#[test]
fn the_result_goes_to_mchat() {
    let mut test = window(None);
    let mut status = signed_status(Some(("u-1", "Аня Смирнова")));
    status["session"] = json!("finished");
    status["result"] = json!({ "state": "sent", "error": null, "needsSignIn": false,
                               "credited": { "lessons": 1, "courses": 0 } });
    test.hello(status.clone(), Value::Null, session("finished", -1, 180.0));
    assert!(test.shows(
        "Итог урока отправлен в MChat — он в разделе «Практика в MixPilot». Практика засчитана: в курсе закрыт урок."
    ));
    // ждёт входа: компьютер отключили от ученика на сайте
    status["result"] = json!({ "state": "queued", "error": null, "needsSignIn": true, "credited": null });
    status["outbox"] = json!({ "enabled": true, "pending": 2, "waiting": 1, "failed": 0, "sending": false,
                                "lastSentAt": null, "error": null, "retryAt": null });
    test.state(status.clone(), session("finished", -1, 180.0));
    assert!(test.shows_part("Итог урока ждёт: этот компьютер отключили от ученика в MChat."));
    assert!(test.shows("MChat: ждёт отправки 2"));
    // в уроке имя вошедшего в строке состояния — из урока, без повтора
    assert_eq!(test.window.query_all_by_label("Аня Смирнова").count(), 0);
}

#[test]
fn a_lesson_already_running_is_not_hidden_by_the_sign_in() {
    // программу перезапустили посреди урока, а вход никто не подтвердил: урок важнее
    let mut test = window(None);
    let status = status_with(json!({
        "lesson": "probe-1", "session": "running",
        "account": account(None, two_profiles(), idle_link()),
    }));
    test.hello(status, common::lesson(), session("running", 1, 52.0));
    assert!(test.shows("Закончить урок"));
    assert!(!test.shows("Ученик: вход через MChat"));
}

#[test]
fn closing_the_window_tells_the_program() {
    let mut test = window(None);
    test.hello(signed_status(None), Value::Null, Value::Null);
    assert!(!test.wire.borrow().closed);
    test.window.state_mut().closing();
    assert!(test.wire.borrow().closed);
}
