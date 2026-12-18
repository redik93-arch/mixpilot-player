//! «Задать вопрос ИИ» внизу подсказок урока подсказками: вопрос, ответ, уточнения, строка о том,
//! почему ответа нет, у каждой подсказки свой разговор, на экзамене окошка нет.
//!
//! Настоящих MixPilot и ИИ нет: вопросы уходят подставному собеседнику, который запоминает записи
//! `mixpilot.ask` и отвечает заранее данными словами. Как запись идёт к MixPilot по сети — в
//! проверках `ask.rs`.

mod common;

use common::scratch;
use common::window::{click, key, lesson_window_in, settle, stroke, type_text, LessonWindow, Window};
use egui::accesskit::Role;
use egui::{Key, Modifiers, Vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_editor::ask::{Reply, Speaker, Transport, NO_ANSWER};
use mixpilot_editor::lesson::Stage;
use mixpilot_editor::probe;
use mixpilot_editor_lesson::session::Regime;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SIZE: Vec2 = Vec2::new(1280.0, 760.0);
/// Заголовок окошка внизу подсказки.
const BOX: &str = "Задать вопрос ИИ";

/// Записи вопросов, которые получил подставной собеседник.
type Asked = Arc<Mutex<Vec<Value>>>;

/// Подставной MixPilot: запоминает записи вопросов и отвечает по очереди словами из `replies`.
fn talker(replies: Vec<Reply>) -> (Transport, Asked) {
    let asked: Asked = Arc::default();
    let seen = asked.clone();
    let replies = Mutex::new(VecDeque::from(replies));
    let transport: Transport = Arc::new(move |record: &str| {
        seen.lock()
            .unwrap()
            .push(serde_json::from_str(record).expect("запись вопроса — JSON"));
        replies
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Reply::Failed(NO_ANSWER.into()))
    });
    (transport, asked)
}

fn answer(text: &str) -> Reply {
    Reply::Answer {
        text: text.into(),
        off_topic: false,
    }
}

/// Запись вопроса номер `n`. Её кладёт поток вопроса, когда запустится, а окно его не ждёт: пока
/// ИИ «думает», записи может ещё не быть (на Windows поток запускается заметно позже), поэтому
/// ждём её. И не падаем, держа замок: иначе он отравится и упадёт ещё и поток вопроса.
fn record(asked: &Asked, n: usize) -> Value {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let got = asked.lock().unwrap().get(n).cloned();
        if let Some(record) = got {
            return record;
        }
        assert!(Instant::now() < deadline, "записи вопроса {n} нет за 20 секунд");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Окно с пробным уроком подсказками, начатым в режиме `regime`; вопросы ИИ уходят `transport`.
fn open(name: &str, regime: Regime, transport: Option<Transport>) -> LessonWindow {
    let dir = scratch(name);
    let lesson_dir = probe::write_tour(&dir.join("lessons")).unwrap();
    let mut window = lesson_window_in(&dir, &lesson_dir, Some(regime), None, SIZE, 1.0);
    window.harness.state_mut().set_ask(transport);
    click(&mut window.harness, "Начать урок");
    settle(&mut window.harness);
    let lesson = window.harness.state().lesson().expect("в окне есть урок");
    assert_eq!(lesson.stage(), Stage::Running);
    window
}

fn shown(harness: &Window, label: &str) -> bool {
    harness.query_by_label(label).is_some()
}

fn enabled(harness: &Window, label: &str) -> bool {
    !harness
        .get_by_role_and_label(Role::Button, label)
        .accesskit_node()
        .is_disabled()
}

/// Что набрано в поле вопроса.
fn field(harness: &Window) -> String {
    harness.get_by_role(Role::TextInput).value().unwrap_or_default()
}

/// Щёлкнуть в поле вопроса и набрать `text`.
fn type_question(harness: &mut Window, text: &str) {
    harness.get_by_role(Role::TextInput).click();
    harness.run_steps(2);
    type_text(harness, text);
    harness.run_steps(2);
    assert_eq!(field(harness), text);
}

/// Дождаться ответа: он приходит из другого потока, а окно в это время рисуется дальше.
fn answered(harness: &mut Window) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while harness.state().pane().asking() {
        assert!(Instant::now() < deadline, "ответа нет за 20 секунд");
        harness.run_steps(1);
        std::thread::sleep(Duration::from_millis(2));
    }
    harness.run_steps(3);
}

#[test]
fn the_first_hint_takes_a_question_and_follow_ups_with_the_talk_so_far() {
    let (transport, asked) = talker(vec![
        answer("Дорожка — строка ленты, на которой лежат записи."),
        answer("Чтобы записи звучали одновременно."),
    ]);
    let mut window = open("ask-first", Regime::Learn, Some(transport));
    let harness = &mut window.harness;
    // окошко уже у первого объяснения первого шага
    assert!(shown(harness, BOX));
    assert!(!enabled(harness, "Спросить"), "пустой вопрос не уходит");
    type_question(harness, "Что такое дорожка?");
    assert!(enabled(harness, "Спросить"));
    click(harness, "Спросить");
    answered(harness);
    assert!(shown(harness, "Что такое дорожка?"));
    assert!(shown(harness, "Дорожка — строка ленты, на которой лежат записи."));
    assert_eq!(field(harness), "", "поле готово к следующему вопросу");
    let first = record(&asked, 0);
    assert_eq!(first["schema"], "mixpilot.ask");
    assert_eq!(
        first["lesson"],
        json!({ "id": "probe-tour-01", "title": "Пробное знакомство" })
    );
    assert_eq!(
        first["hint"],
        json!({ "title": "Окно редактора", "text": "Вверху — **меню**, в нём все команды." })
    );
    assert!(first["about"].as_str().unwrap().contains("Пуск / стоп (Пробел)"));
    assert_eq!(
        first["messages"],
        json!([{ "role": "user", "text": "Что такое дорожка?" }])
    );

    // уточнение: Enter в поле, и вопрос уходит вместе с прежним разговором
    type_question(harness, "А зачем их несколько?");
    key(harness, Modifiers::NONE, Key::Enter);
    answered(harness);
    assert!(shown(harness, "Чтобы записи звучали одновременно."));
    assert_eq!(
        record(&asked, 1)["messages"],
        json!([
            { "role": "user", "text": "Что такое дорожка?" },
            { "role": "assistant", "text": "Дорожка — строка ленты, на которой лежат записи." },
            { "role": "user", "text": "А зачем их несколько?" },
        ])
    );
    let chat = harness.state().pane().chat((0, Some(0)));
    assert_eq!(chat.len(), 4);
    assert_eq!(chat[3].speaker, Speaker::Ai);
}

#[test]
fn without_an_answer_the_box_says_why_and_the_question_waits_in_the_field() {
    let offline = "Нет интернета. Подключитесь к интернету и спросите ещё раз.";
    let (transport, asked) = talker(vec![
        Reply::Failed(offline.into()),
        Reply::Failed(NO_ANSWER.into()),
        answer("Меню — строка команд вверху окна."),
    ]);
    let mut window = open("ask-offline", Regime::Learn, Some(transport));
    let harness = &mut window.harness;
    type_question(harness, "Что в меню?");
    click(harness, "Спросить");
    answered(harness);
    assert!(shown(harness, offline));
    assert_eq!(field(harness), "Что в меню?", "вопрос вернулся в поле");
    assert!(harness.state().pane().chat((0, Some(0))).is_empty());
    click(harness, "Спросить");
    answered(harness);
    assert!(!shown(harness, offline));
    assert!(shown(harness, NO_ANSWER));
    // третий раз — ответ; вопросы без ответа в разговор не попали
    click(harness, "Спросить");
    answered(harness);
    assert!(!shown(harness, NO_ANSWER));
    assert!(shown(harness, "Меню — строка команд вверху окна."));
    assert_eq!(
        record(&asked, 2)["messages"],
        json!([{ "role": "user", "text": "Что в меню?" }])
    );
}

#[test]
fn every_hint_has_its_own_talk_and_the_window_works_while_the_ai_thinks() {
    // собеседник отвечает, только когда его отпустят
    let (release, gate) = channel::<()>();
    let gate = Mutex::new(gate);
    let asked: Asked = Arc::default();
    let seen = asked.clone();
    let transport: Transport = Arc::new(move |record: &str| {
        seen.lock().unwrap().push(serde_json::from_str(record).unwrap());
        let _ = gate.lock().unwrap().recv();
        answer("Это панель инструментов.")
    });
    let mut window = open("ask-hints", Regime::Learn, Some(transport));
    let harness = &mut window.harness;
    click(harness, "Дальше");
    type_question(harness, "Что под меню?");
    click(harness, "Спросить");
    assert!(shown(harness, "ИИ думает…"));
    assert!(!enabled(harness, "Спросить"));
    assert!(harness.state().pane().asking());
    assert_eq!(
        record(&asked, 0)["hint"]["text"],
        "Под меню — кнопки частых команд."
    );
    // подсказку листают, пока ИИ думает: у соседней подсказки разговор свой, пустой
    click(harness, "Назад");
    assert!(shown(harness, BOX));
    assert!(!shown(harness, "ИИ думает…"));
    assert!(!shown(harness, "Что под меню?"));
    release.send(()).unwrap();
    answered(harness);
    assert!(harness.state().pane().chat((0, Some(0))).is_empty());
    click(harness, "Дальше");
    assert!(shown(harness, "Что под меню?"));
    assert!(shown(harness, "Это панель инструментов."));
}

#[test]
fn a_task_asks_with_its_text_and_its_checks() {
    let (transport, asked) = talker(vec![answer("M выключает звук дорожки.")]);
    let mut window = open("ask-task", Regime::Learn, Some(transport));
    let harness = &mut window.harness;
    // три объяснения первого шага, объяснение второго — и задание
    for _ in 0..4 {
        click(harness, "Дальше");
    }
    assert!(shown(harness, "Проверить"));
    assert!(shown(harness, BOX));
    type_question(harness, "Где кнопка M?");
    click(harness, "Спросить");
    answered(harness);
    assert!(shown(harness, "M выключает звук дорожки."));
    let hint = record(&asked, 0)["hint"].clone();
    assert_eq!(hint["title"], "Выключи звук дорожки");
    let text = hint["text"].as_str().unwrap();
    assert!(
        text.starts_with(
            "Нажми **M** на панели первой дорожки.\n\nПроверки задания:\n- Звук дорожки выключен ("
        ),
        "{text}"
    );
    assert_eq!(harness.state().pane().chat((1, None)).len(), 2);
}

#[test]
fn letters_and_space_typed_into_the_question_stay_in_it() {
    let (transport, _) = talker(vec![]);
    let mut window = open("ask-keys", Regime::Learn, Some(transport));
    let harness = &mut window.harness;
    let items = harness.state().editor.project().item_count();
    harness.get_by_role(Role::TextInput).click();
    harness.run_steps(2);
    // S режет запись, пробел пускает звук, M ставит маркер — но не в поле вопроса
    for (key, text) in [(Key::S, "s"), (Key::Space, " "), (Key::M, "m")] {
        stroke(harness, Modifiers::NONE, key, text);
    }
    harness.run_steps(2);
    assert_eq!(field(harness), "s m");
    let editor = &harness.state().editor;
    assert!(!editor.playing(), "пробел в поле пустил звук");
    assert!(editor.project().markers.is_empty(), "M в поле поставила маркер");
    assert_eq!(editor.project().item_count(), items, "S в поле разрезала запись");
    // Escape уводит из поля, и клавиши снова у окна
    key(harness, Modifiers::NONE, Key::Escape);
    stroke(harness, Modifiers::NONE, Key::M, "m");
    harness.run_steps(2);
    assert_eq!(harness.state().editor.project().markers.len(), 1);
    assert_eq!(field(harness), "s m");
}

#[test]
fn no_box_on_the_exam_and_without_mixpilot_to_ask() {
    let (transport, _) = talker(vec![]);
    let window = open("ask-exam", Regime::Exam, Some(transport));
    assert!(!shown(&window.harness, BOX));
    let window = open("ask-none", Regime::Learn, None);
    assert!(!shown(&window.harness, BOX));
    // в практике ИИ подсказывает, как и в обучении
    let (transport, _) = talker(vec![]);
    let window = open("ask-practice", Regime::Practice, Some(transport));
    assert!(shown(&window.harness, BOX));
}
