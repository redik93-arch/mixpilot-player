//! Стенд с пультом Ui24R в окне: стартовый экран стенда (адрес пульта, чем играть записи), огни
//! пульта и плеера, тревога USB, урок, где пульт урока только показывает настоящий пульт, кроме
//! гейна дорожки записи.

mod common;

use common::{lesson, lessons_event, mixer, session, status_with, window, Test};
use egui::{Key, Modifiers, Pos2};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_student::link::{Event, Request, StandCall};
use serde_json::{json, Value};

/// Состояние программы на стенде: пульт на связи, записи играет свой плеер.
fn stand_status() -> Value {
    status_with(json!({
        "mode": "stand", "home": false, "standPlayer": "native", "mixerHost": "192.168.0.101",
        "audio": { "ready": true, "device": "Soundcraft USB Audio ASIO", "version": "0.1.0-beta.4", "problem": null },
    }))
}

/// То же состояние стенда с изменениями.
fn stand_with(changes: Value) -> Value {
    let mut status = stand_status();
    for (key, value) in changes.as_object().unwrap() {
        status[key] = value.clone();
    }
    status
}

/// Окно на стартовом экране стенда, уроки получены.
fn at_stand_start() -> Test {
    let mut test = window(None);
    test.hello(stand_status(), Value::Null, Value::Null);
    assert_eq!(test.requests(), [Request::Lessons], "окно спросило уроки");
    test.arrive(vec![lessons_event()]);
    test
}

/// Урок на стенде идёт, программа прислала пульт; `ever_played` — запись уже играла.
fn stand_lesson(ever_played: bool) -> Test {
    let mut test = window(None);
    let status = stand_with(json!({ "lesson": "probe-1", "session": "running", "mixerSetDb": true }));
    let mut running = session("running", 1, 52.0);
    running["everPlayed"] = json!(ever_played);
    test.hello(status.clone(), lesson(), running.clone());
    test.message(json!({ "type": "state", "status": status, "session": running, "mirror": mixer() }));
    test.message(json!({ "type": "pos", "pos": 52.0, "play": false }));
    test.sent();
    test
}

/// Команды пульта такого вида, которые ушли программе.
fn knobs(test: &Test, kind: &str) -> Vec<Value> {
    test.sent().into_iter().filter(|c| c["type"] == kind).collect()
}

/// Что окно говорит экранному диктору о ручке: её значение словами.
fn value(test: &Test, label: &str) -> String {
    test.window
        .get_by_label(label)
        .accesskit_node()
        .value()
        .unwrap_or_default()
}

/// Поле ввода, в котором набрано `text`.
fn field<'t>(test: &'t Test, text: &'static str) -> egui_kittest::Node<'t> {
    test.window.get_by(move |node| {
        node.role() == egui::accesskit::Role::TextInput && node.value().as_deref() == Some(text)
    })
}

/// Знак MUTE горит.
fn selected(test: &Test, label: &str) -> bool {
    matches!(
        test.window.get_by_label(label).accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True)
    )
}

#[test]
fn the_stand_start_screen_has_the_mixer_and_the_player() {
    let mut test = at_stand_start();
    assert_eq!(test.mode(), "Со стендом");
    assert!(test.shows("192.168.0.101"));
    assert!(test.shows("на связи"));
    assert!(test.shows("свой плеер MixPilot"));
    assert!(test.shows("вернуть REAPER"));
    // огни строки состояния: пульт и свой плеер, звука дома здесь нет
    assert!(test.shows("пульт: в порядке"));
    assert!(test.shows("плеер: в порядке"));
    assert!(
        !test.shows("звук: в порядке") && !test.shows("звук: нет"),
        "огонька «звук» на стенде нет"
    );
    // ни строки о звуке дома, ни пульта на планшете
    assert!(!test.shows_part("Звук считает"));
    assert!(!test.shows("QR-код адреса"));
    assert!(test.shows_part("Стенд теперь в окне MixPilot"));
    // урок начинается без своей программы звука: на стенде играет плеер
    test.type_in("Аня");
    test.click("Начать урок");
    let sent = test.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["type"], "start");
    assert_eq!(sent[0]["lessonId"], "probe-1");
    assert_eq!(sent[0]["student"], "Аня");
}

#[test]
fn the_mixer_address_is_changed_on_the_start_screen() {
    let mut test = at_stand_start();
    test.click("изменить адрес");
    assert!(test.shows("Адрес пульта Ui24R"));
    assert!(test.shows_part("Компьютер и пульт должны быть в одной сети"));
    // в поле — нынешний адрес, курсор уже в нём: стираем и набираем новый
    assert!(field(&test, "192.168.0.101").is_focused());
    test.key(Modifiers::COMMAND, Key::A);
    test.key(Modifiers::NONE, Key::Backspace);
    test.window.event(egui::Event::Text("  192.168.0.50 ".into()));
    test.window.run_steps(3);
    field(&test, "  192.168.0.50 ");
    test.click("Сохранить");
    assert_eq!(
        test.requests(),
        [Request::Stand(StandCall::MixerHost("192.168.0.50".into()))]
    );
    assert!(test.shows("Сохраняю…"));
    // программа не приняла адрес: поле остаётся, слова программы под ним
    test.arrive(vec![Event::Done(
        Request::Stand(StandCall::MixerHost("192.168.0.50".into())),
        Err("«192.168.0.50» не похоже на адрес пульта".into()),
    )]);
    assert!(test.shows("«192.168.0.50» не похоже на адрес пульта"));
    assert!(test.shows("Сохранить"));
    // курсор снова в поле: опечатку правят сразу, а Enter в поле — то же, что «Сохранить»
    assert!(field(&test, "  192.168.0.50 ").is_focused());
    test.key(Modifiers::NONE, Key::Enter);
    assert_eq!(
        test.requests(),
        [Request::Stand(StandCall::MixerHost("192.168.0.50".into()))]
    );
    test.arrive(vec![Event::Done(
        Request::Stand(StandCall::MixerHost("192.168.0.50".into())),
        Ok(json!({ "mixerHost": "192.168.0.50" })),
    )]);
    test.state(
        stand_with(json!({ "mixerHost": "192.168.0.50", "mixer": false })),
        Value::Null,
    );
    assert!(!test.shows("Сохранить"), "адрес сохранён — поле закрылось");
    assert!(test.shows("192.168.0.50"));
    assert!(test.shows("нет связи"));
    assert!(test.shows("пульт: нет"));
    // «Отмена» закрывает поле, ничего не отправив
    test.click("изменить адрес");
    test.click("Отмена");
    assert!(!test.shows("Сохранить"));
    assert_eq!(test.requests(), []);
}

#[test]
fn the_player_is_switched_on_the_start_screen() {
    let mut test = at_stand_start();
    test.click("вернуть REAPER");
    assert_eq!(
        test.requests(),
        [Request::Stand(StandCall::Player("reaper".into()))]
    );
    // выбор виден сразу, пока программа переключает плеер
    assert!(test.shows("REAPER"));
    assert!(test.shows_part("переключаю"));
    test.state(stand_status(), Value::Null);
    assert!(
        test.shows_part("переключаю"),
        "старое состояние выбор не сбрасывает"
    );
    test.arrive(vec![Event::Done(
        Request::Stand(StandCall::Player("reaper".into())),
        Ok(json!({ "reaperOpen": false })),
    )]);
    test.state(
        stand_with(json!({ "standPlayer": "reaper", "audio": null })),
        Value::Null,
    );
    assert!(test.shows("играть своим плеером, без REAPER"));
    assert!(test.shows("REAPER: в порядке"), "огонёк — REAPER, а не плеер");
    // обратно на свой плеер, а REAPER открыт и держит звуковую карту пульта
    test.click("играть своим плеером, без REAPER");
    assert_eq!(
        test.requests(),
        [Request::Stand(StandCall::Player("native".into()))]
    );
    test.arrive(vec![Event::Done(
        Request::Stand(StandCall::Player("native".into())),
        Ok(json!({ "reaperOpen": true })),
    )]);
    test.state(stand_status(), Value::Null);
    assert!(test.shows_part("REAPER сейчас открыт: закрой его"));
    assert!(test.shows("вернуть REAPER"));
}

#[test]
fn a_refused_player_switch_shows_why_and_keeps_the_player() {
    let mut test = at_stand_start();
    test.click("вернуть REAPER");
    test.requests();
    test.arrive(vec![Event::Done(
        Request::Stand(StandCall::Player("reaper".into())),
        Err("идёт урок — закончи его, потом меняй настройки стенда".into()),
    )]);
    assert!(test.shows("идёт урок — закончи его, потом меняй настройки стенда"));
    assert!(
        test.shows("свой плеер MixPilot"),
        "выбор вернулся к тому, что у программы"
    );
    assert!(test.shows("вернуть REAPER"));
}

#[test]
fn the_usb_alarm_says_to_power_cycle_the_mixer() {
    let mut test = at_stand_start();
    assert!(!test.shows("Пульт не получает звук с компьютера"));
    let silent = json!({ "since": 1765181100000.0_f64, "channels": 3, "pos": 42 });
    test.state(stand_with(json!({ "usbSilent": silent })), Value::Null);
    assert!(test.shows("Пульт не получает звук с компьютера"));
    assert!(test.shows_part("а входы пульта на USB молчат"));
    assert!(test.shows_part("Выключи и включи пульт по питанию"));
    // REAPER: сначала проверить, что в нём открыта карта пульта
    test.state(
        stand_with(json!({ "usbSilent": silent, "standPlayer": "reaper", "audio": null })),
        Value::Null,
    );
    assert!(test.shows_part("Проверь, что в REAPER открыта звуковая карта Soundcraft"));
    // звук снова доходит
    test.state(stand_status(), Value::Null);
    assert!(!test.shows("Пульт не получает звук с компьютера"));
}

#[test]
fn the_player_light_tells_what_is_wrong() {
    let mut test = at_stand_start();
    let broken = json!({
        "player": false,
        "audio": { "ready": false, "device": null, "version": "0.1.0-beta.4",
                   "problem": "звуковая карта не открылась: Soundcraft USB Audio ASIO занята" },
    });
    test.state(stand_with(broken), Value::Null);
    assert!(test.shows("плеер: нет"));
    test.state(
        stand_with(json!({ "player": false, "audio": null, "standPlayer": "reaper" })),
        Value::Null,
    );
    assert!(test.shows("REAPER: нет"));
}

#[test]
fn a_trial_stand_has_nothing_to_set_up() {
    let mut test = window(None);
    test.hello(
        stand_with(json!({ "mode": "mock", "mock": true, "audio": null })),
        Value::Null,
        Value::Null,
    );
    test.arrive(vec![lessons_event()]);
    assert_eq!(test.mode(), "Пробный режим");
    assert!(test.shows("пульт (пробный): в порядке"));
    assert!(test.shows("REAPER (пробный): в порядке"));
    assert!(
        !test.shows("изменить адрес"),
        "адреса пульта у пробного режима нет"
    );
    assert!(!test.shows_part("Записи играет"));
    test.type_in("Аня");
    test.click("Начать урок");
    assert_eq!(test.sent().len(), 1, "урок начинается");
}

#[test]
fn before_the_first_start_the_stand_is_prepared_on_the_mixer() {
    let test = stand_lesson(false);
    assert!(test.shows("Пульт в стартовом состоянии."));
    assert!(test.shows_part("Подготовь его и нажми «Старт» или пробел"));
    assert!(
        !test.shows("Открыть пульт в браузере"),
        "на стенде пульт — сам Ui24R, страницы /mixer нет"
    );
    assert!(!test.shows_part("/mixer"));
}

#[test]
fn the_stand_lesson_mixer_only_shows_the_ui24r() {
    let mut test = stand_lesson(true);
    assert!(test.shows_part("Пульт урока показывает Ui24R"));
    assert!(!test.shows_part("/mixer"));
    // фейдер не тянется: программа не получает ничего, значение — от пульта
    let fader = test.window.get_by_label("Голос: фейдер").rect();
    test.drag(fader.center(), Pos2::new(fader.center().x, fader.top()));
    assert_eq!(knobs(&test, "mixer-set-db"), Vec::<Value>::new());
    assert_eq!(value(&test, "Голос: фейдер"), "−6.0 дБ");
    // MUTE — знак, а не кнопка: щелчок ничего не шлёт
    assert!(selected(&test, "Музыка: MUTE"), "музыка закрыта на пульте");
    assert!(!selected(&test, "Голос: MUTE"));
    let mute = test.window.get_by_label("Музыка: MUTE").rect();
    test.press(mute.center());
    assert_eq!(knobs(&test, "mixer-set"), Vec::<Value>::new());
    // гейн дорожки крутится: шкала без сдвига преампа, как у страницы на стенде
    assert_eq!(value(&test, "Голос: гейн"), "0.0 дБ");
    let gain = test.window.get_by_label("Голос: гейн").rect();
    test.drag(gain.center(), Pos2::new(gain.right() + 20.0, gain.center().y));
    let sent = knobs(&test, "gain");
    assert!(!sent.is_empty());
    assert_eq!(sent.last().unwrap()["channel"], json!(1));
    assert_eq!(sent.last().unwrap()["db"], json!(24.0));
}

#[test]
fn lesson_keys_work_on_the_stand() {
    let mut test = stand_lesson(true);
    test.key(Modifiers::NONE, Key::Space);
    assert_eq!(test.sent(), [json!({ "type": "transport", "action": "play" })]);
    test.key(Modifiers::NONE, Key::ArrowRight);
    let sent = test.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["action"], "seek");
    assert_eq!(sent[0]["pos"], json!(57.0));
}
