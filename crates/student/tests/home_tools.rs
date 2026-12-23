//! Что окно ученика умеет дома кроме урока, как страница ученика: обновление программы, записи
//! уроков по сети, пульт на планшете (QR-код адреса и прямое подключение), «Проверить компьютер» и
//! «Сообщить о проблеме». Программу играет сам тест.

mod common;

use common::{at_start, in_lesson, status_with, window, Test};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_student::link::{Call, CheckEvent, Event, Issue, Request};
use mixpilot_student::model::{CheckItem, CheckResult, IssueDraft, IssueFile, IssueState};
use serde_json::{json, Value};
use std::time::Duration;

fn disabled(test: &Test, label: &str) -> bool {
    test.window.get_by_label(label).accesskit_node().is_disabled()
}

/// Подождать, пока окно не покажет `label`: то, что делается в своём потоке.
fn wait_for(test: &mut Test, label: &str) {
    for _ in 0..200 {
        if test.shows(label) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
        test.window.run_steps(1);
    }
    panic!("окно так и не показало «{label}»");
}

fn update(phase: &str) -> Value {
    json!({
        "enabled": true, "current": "0.10.2", "latest": "0.11.0", "available": true,
        "notes": "Окно ученика вместо браузера.", "page": "https://mchat-ai.com/downloads/mixpilot/",
        "size": 89_128_960, "phase": phase, "progress": 0.4, "error": null,
    })
}

#[test]
fn a_new_version_is_offered_once_and_installs() {
    let mut test = window(None);
    test.hello(
        status_with(json!({ "update": update("idle") })),
        Value::Null,
        Value::Null,
    );
    let asked = test.requests();
    assert!(
        asked.contains(&Request::Call(Call::CheckUpdate)),
        "окно попросило проверить: {asked:?}"
    );
    // сообщение открывается само, один раз за запуск
    assert!(test.shows("Вышла новая версия MixPilot 0.11.0"));
    assert!(test.shows("Окно ученика вместо браузера."));
    assert!(test.shows_part("Сейчас стоит 0.10.2 · 85 МБ"));
    test.click("страница загрузки");
    assert_eq!(
        *test.opened.borrow(),
        ["https://mchat-ai.com/downloads/mixpilot/"]
    );
    test.click("Позже");
    assert!(!test.shows("Вышла новая версия MixPilot 0.11.0"));
    test.state(status_with(json!({ "update": update("idle") })), Value::Null);
    assert!(
        !test.shows("Вышла новая версия MixPilot 0.11.0"),
        "второй раз само не открывается"
    );
    assert!(
        !test.requests().contains(&Request::Call(Call::CheckUpdate)),
        "проверить просят раз за запуск"
    );

    // кнопка в строке состояния открывает его снова
    test.click("Обновить до 0.11.0");
    test.click("Обновить сейчас");
    assert_eq!(test.requests(), [Request::Call(Call::InstallUpdate)]);
    test.state(
        status_with(json!({ "update": update("downloading") })),
        Value::Null,
    );
    assert!(test.query_all_label("Скачиваю… 40%") >= 1);
    test.state(
        status_with(json!({ "update": update("installing") })),
        Value::Null,
    );
    assert_eq!(
        test.query_all_label("Устанавливается — MixPilot перезапустится сам"),
        2,
        "в строке состояния и в сообщении"
    );
    assert!(!test.window.state().quitting());
    // программа остановилась, чтобы поставить новую версию: окно закрывается само
    test.arrive(vec![Event::Link(false)]);
    assert!(test.window.state().quitting());
}

#[test]
fn a_new_version_waits_for_the_end_of_the_lesson() {
    let mut test = in_lesson(0, 12.0);
    let mut status =
        status_with(json!({ "lesson": "probe-1", "session": "running", "update": update("idle") }));
    test.state(status.clone(), common::session("running", 0, 12.0));
    assert!(
        !test.shows("Вышла новая версия MixPilot 0.11.0"),
        "посреди урока не мешаем"
    );
    assert!(disabled(&test, "Обновить до 0.11.0"));
    status["session"] = Value::Null;
    test.state(status, Value::Null);
    assert!(test.shows("Вышла новая версия MixPilot 0.11.0"));
    // ошибка программы видна в сообщении
    let mut failed = update("error");
    failed["error"] = json!("не удалось скачать установщик");
    test.state(status_with(json!({ "update": failed })), Value::Null);
    assert!(test.query_all_label("не удалось скачать установщик") >= 1);
}

fn media(phase: &str) -> Value {
    json!({
        "enabled": true,
        "missing": [
            { "group": "Песня 1/Мультитреки", "bytes": 1_073_741_824_u64 },
            { "group": "Урок 2/Материалы", "bytes": 536_870_912_u64 },
        ],
        "missingFiles": 14, "missingBytes": 1_610_612_736_u64, "phase": phase,
        "doneBytes": 644_245_120_u64, "needBytes": 1_610_612_736_u64, "current": "Песня 1/Мультитреки/bass.wav",
        "error": null, "speed": 2_621_440, "retry": null,
    })
}

#[test]
fn missing_records_are_offered_and_downloaded() {
    let mut test = window(None);
    test.hello(
        status_with(json!({ "media": media("idle") })),
        Value::Null,
        Value::Null,
    );
    assert!(test.requests().contains(&Request::Call(Call::CheckMedia)));
    assert!(test.shows("Не хватает записей для уроков"));
    assert!(test.shows_part("Песня 1 — Мультитреки"));
    assert!(test.shows_part("Урок 2 — Материалы"));
    test.click("Скачать · 1,5 ГБ");
    assert_eq!(test.requests(), [Request::Call(Call::DownloadMedia)]);
    test.state(status_with(json!({ "media": media("downloading") })), Value::Null);
    assert!(test.shows("Скачиваю записи уроков"));
    assert!(test.shows_part("614 МБ из 1,5 ГБ · 2,5 МБ/с · осталось ~7 мин"));
    assert!(test.shows("Записи уроков: 40%"), "в строке состояния");
    test.click("Остановить");
    assert_eq!(test.requests(), [Request::Call(Call::CancelMedia)]);
    test.click("Закрыть");
    assert!(!test.shows("Скачиваю записи уроков"));
    // не вышло — кнопка ошибки открывает сообщение с «Проверить ещё раз»
    let mut failed = media("error");
    failed["error"] = json!("сервер записей не отвечает");
    test.state(status_with(json!({ "media": failed })), Value::Null);
    assert!(
        !test.shows("Не хватает записей для уроков"),
        "само второй раз не открывается"
    );
    test.click("Записи уроков: ошибка");
    // ошибка — в плитке «Записи уроков» на стартовом экране и в открывшемся окне
    assert!(
        test.window
            .query_all_by_label_contains("сервер записей не отвечает")
            .count()
            >= 2
    );
    test.click("Проверить ещё раз");
    assert_eq!(test.requests(), [Request::Call(Call::CheckMedia)]);
}

fn hotspot(changes: Value) -> Value {
    let mut hotspot = json!({
        "supported": true, "phase": "off", "wanted": false, "owned": false, "ssid": null, "passphrase": null,
        "wifiQr": null, "host": null, "clients": 0, "internet": false, "problem": null, "error": null,
        "detail": null, "loopback": false, "firewall": "ok", "preparing": false, "prepared": null,
        "dhcp": "ok", "dhcpWhy": null, "vpn": [], "blockers": [], "orphan": false, "linkLocal": false,
    });
    for (key, value) in changes.as_object().unwrap() {
        hotspot[key] = value.clone();
    }
    hotspot
}

fn tablet_status(hotspot: Value) -> Value {
    status_with(json!({
        "hosts": ["192.168.1.20", "10.0.0.5"],
        "ui24": { "port": 3001, "ready": true, "clients": 1 },
        "hotspot": hotspot,
    }))
}

fn hotspot_on(changes: Value) -> Value {
    let mut on = json!({
        "phase": "on", "wanted": true, "owned": true, "ssid": "MixPilot-7F2A", "passphrase": "mixpilot42",
        "wifiQr": "WIFI:T:WPA;S:MixPilot-7F2A;P:mixpilot42;;", "host": "192.168.137.1",
    });
    for (key, value) in changes.as_object().unwrap() {
        on[key] = value.clone();
    }
    hotspot(on)
}

#[test]
fn the_tablet_finds_the_mixer_by_address_or_directly() {
    let mut test = at_start(None);
    test.state(tablet_status(hotspot(json!({}))), Value::Null);
    assert!(test.shows_part("Пульт — на планшете в этой же Wi-Fi-сети"));
    // планшет подключён — подсказка про пульт в самом уроке не нужна
    let without = "Нет планшета — в уроке нажми «Интерфейс Ui24R»";
    assert!(!test.shows_part(without));
    let mut alone = tablet_status(hotspot(json!({})));
    alone["ui24"]["clients"] = json!(0);
    test.state(alone, Value::Null);
    assert!(test.shows_part(without));
    test.state(tablet_status(hotspot(json!({}))), Value::Null);
    assert!(test.shows("http://192.168.1.20:3001/"));
    assert!(test.shows("http://10.0.0.5:3001/"));

    // QR-код адреса: у компьютера два адреса, можно выбрать другой
    test.click("QR-код адреса");
    assert!(test.shows("Пульт на планшете"));
    assert!(test.shows("QR-код адреса пульта"));
    test.click("10.0.0.5");
    assert_eq!(
        test.window.query_all_by_label("http://10.0.0.5:3001/").count(),
        2,
        "в окне и на экране"
    );
    test.click("Закрыть");
    assert!(!test.shows("Пульт на планшете"));

    // прямое подключение: окно открывается и точка доступа сразу включается
    test.click("Прямое подключение — без роутера");
    assert_eq!(test.requests(), [Request::Call(Call::HotspotStart)]);
    assert!(test.shows("Прямое подключение планшета"));
    test.arrive(vec![Event::Done(
        Request::Call(Call::HotspotStart),
        Ok(Value::Null),
    )]);
    test.state(
        tablet_status(hotspot(json!({ "phase": "starting", "wanted": true }))),
        Value::Null,
    );
    assert!(test.shows_part("Включаю точку доступа Windows"));
    assert!(test.shows("Wi-Fi для планшета…"), "значок в строке состояния");
    test.state(
        tablet_status(hotspot_on(json!({ "vpn": ["WireGuard"] }))),
        Value::Null,
    );
    assert!(test.shows("MixPilot-7F2A"));
    assert!(test.shows("mixpilot42"));
    assert!(test.shows("QR-код сети Wi-Fi"));
    assert!(test.shows("http://192.168.137.1:3001/"));
    assert!(test.shows_part("На компьютере включён VPN: WireGuard"));
    assert!(test.shows("Wi-Fi для планшета · 0 · VPN"));

    // планшет без адреса: сначала «выключи VPN», потом «Починить раздачу адресов»
    test.state(
        tablet_status(hotspot_on(
            json!({ "vpn": ["WireGuard"], "dhcp": "broken", "orphan": true }),
        )),
        Value::Null,
    );
    assert!(test.shows_part("Выключи VPN на компьютере (WireGuard)"));
    assert!(test.shows_part("К точке доступа подключилось устройство, но адрес не получило"));
    test.click("Починить раздачу адресов");
    assert_eq!(test.requests(), [Request::Call(Call::HotspotRepair)]);
    assert!(
        disabled(&test, "Выключить точку доступа"),
        "ждём ответа программы"
    );
    test.arrive(vec![Event::Done(
        Request::Call(Call::HotspotRepair),
        Err("Windows не разрешила".into()),
    )]);
    assert!(test.shows("Windows не разрешила"));
    assert!(
        test.shows_part("IP-адрес 192.168.137.200, маска подсети 255.255.255.0"),
        "адрес вручную"
    );
    test.click("Выключить точку доступа");
    assert_eq!(test.requests(), [Request::Call(Call::HotspotStop)]);
    test.click("Готово");
    assert!(!test.shows("Прямое подключение планшета"));
}

#[test]
fn a_hotspot_that_does_not_start_says_what_to_do() {
    let mut test = at_start(None);
    let failed = hotspot(json!({
        "phase": "error", "wanted": true, "problem": "no-network",
        "error": "Windows не включает точку доступа без подключения к сети",
        "detail": "Start-NetworkOperatorTethering: 0x80070490",
    }));
    test.state(tablet_status(failed), Value::Null);
    test.click("Wi-Fi для планшета: ошибка");
    assert!(test.shows_part("Не получилось включить точку доступа"));
    assert!(test.shows_part("Microsoft KM-TEST Loopback"));
    test.click("Подготовить компьютер");
    assert_eq!(
        test.requests(),
        [Request::Call(Call::HotspotPrepare { loopback: true })]
    );
    test.arrive(vec![Event::Done(
        Request::Call(Call::HotspotPrepare { loopback: true }),
        Ok(Value::Null),
    )]);
    // другой способ: точка доступа на планшете, адрес компьютера в ней
    assert!(test.shows("Другой способ: точка доступа на планшете или телефоне"));
    assert!(test.query_all_label("http://192.168.1.20:3001/") >= 2);
    test.click("Попробовать снова");
    assert_eq!(test.requests(), [Request::Call(Call::HotspotStart)]);
    test.click("Закрыть");
    assert!(!test.shows("Другой способ: точка доступа на планшете или телефоне"));
}

fn line(id: &str, group: &str, title: &str, status: &str, detail: &str) -> CheckItem {
    CheckItem {
        id: id.into(),
        group: group.into(),
        title: title.into(),
        status: status.into(),
        detail: detail.into(),
        advice: None,
    }
}

#[test]
fn the_self_check_runs_in_the_window() {
    let mut test = at_start(None);
    test.click("Проверить компьютер");
    assert_eq!(test.requests(), [Request::SelfCheck, Request::Latency]);
    // дома проверяется компьютер
    assert!(
        test.shows_some("Проверка компьютера"),
        "в верхней строке и на экране"
    );
    assert!(disabled(&test, "Проверить ещё раз"), "пока проверка идёт");
    test.arrive(vec![
        Event::Check(CheckEvent::Total(10)),
        Event::Check(CheckEvent::Stage("пульт".into())),
        Event::Check(CheckEvent::Item(line(
            "mixer",
            "Пульт",
            "Пульт на связи",
            "ok",
            "виртуальный пульт",
        ))),
    ]);
    assert!(test.shows_part("пульт · "));
    assert!(test.shows_part(" из 13"));
    assert!(test.shows("Пульт на связи"));
    // своё окно проверяет само: версию, задержку до программы, видео урока
    assert!(test.shows("Окно MixPilot"));
    test.arrive(vec![Event::Latency(Some(4.2))]);
    assert!(test.shows("4 мс"));
    wait_for(&mut test, "Пробный урок: громкость и баланс: 160×90, 180 с");
    assert_eq!(
        test.wire.borrow().videos.lock().unwrap().opened,
        ["/media/probe-1/video"]
    );
    let mut sound = line(
        "device",
        "Звук",
        "Устройство вывода",
        "warn",
        "громкость Windows 20 %",
    );
    sound.advice = Some("Подними громкость в Windows".into());
    test.arrive(vec![Event::Check(CheckEvent::Done(CheckResult {
        at: "2026-12-07T10:00:00Z".into(),
        ms: 6400.0,
        items: vec![
            line("mixer", "Пульт", "Пульт на связи", "ok", "виртуальный пульт"),
            sound,
        ],
    }))]);
    assert!(test.shows("ошибок нет, 1 замечание"));
    assert!(test.shows("→ Подними громкость в Windows"));
    assert!(test.shows_part("проверено за 6,4 с"));
    assert!(!disabled(&test, "Проверить ещё раз"));

    // что-то не так — обращение с итогом этой проверки
    test.click("Сообщить о проблеме с итогом проверки");
    assert_eq!(test.requests(), [Request::IssueDraft { selfcheck: true }]);
    test.arrive(vec![Event::IssueDraft(Ok(IssueDraft {
        files: vec![IssueFile {
            key: "selfcheck".into(),
            name: "selfcheck.json".into(),
            bytes: 900.0,
        }],
        enabled: true,
    }))]);
    assert!(test.shows("Итог проверки стенда"));
    test.click("Отмена");

    // проверить ещё раз: строки прошлой проверки уходят
    test.click("Проверить ещё раз");
    assert_eq!(test.requests(), [Request::SelfCheck, Request::Latency]);
    assert!(!test.shows("Пульт на связи"));
    test.arrive(vec![Event::Check(CheckEvent::Failed(
        "нет связи с программой MixPilot — она остановилась".into(),
    ))]);
    assert!(test.shows("нет связи с программой MixPilot — она остановилась"));
    test.click("← Назад");
    assert!(test.shows("Начать урок"));
}

#[test]
fn a_failed_check_comes_first_with_its_fix() {
    let mut test = at_start(None);
    test.click("Проверить компьютер");
    test.requests();
    let mut media_line = line(
        "media",
        "Уроки",
        "Записи уроков",
        "fail",
        "нет 14 файлов (1,5 ГБ)",
    );
    media_line.advice = Some("Скачай записи уроков".into());
    test.arrive(vec![Event::Check(CheckEvent::Done(CheckResult {
        at: "2026-12-07T10:00:00Z".into(),
        ms: 1000.0,
        items: vec![
            line("mixer", "Пульт", "Пульт на связи", "ok", "виртуальный пульт"),
            line(
                "device",
                "Звук",
                "Устройство вывода",
                "warn",
                "громкость Windows 20 %",
            ),
            media_line,
        ],
    }))]);
    assert!(test.shows_part("1 ошибка — урок начинать рано"));
    // «Исправить»: ошибка, потом замечание; что в порядке — ниже
    let top = |label: &str| test.window.get_by_label(label).rect().top();
    let fail = top("Записи уроков: ошибка — нет 14 файлов (1,5 ГБ)");
    let warn = top("Устройство вывода: внимание — громкость Windows 20 %");
    let ok = top("Пульт на связи: ок — виртуальный пульт");
    assert!(fail < warn && warn < ok, "{fail} {warn} {ok}");
    // записи уроков можно скачать прямо отсюда: окно о записях закрыли «Позже» — кнопка
    // открывает его снова
    test.state(status_with(json!({ "media": media("idle") })), Value::Null);
    if test.shows("Не хватает записей для уроков") {
        test.click("Позже");
    }
    assert!(!test.shows("Не хватает записей для уроков"));
    test.click("Скачать записи уроков");
    assert!(test.shows("Не хватает записей для уроков"));
}

#[test]
fn a_problem_report_goes_to_mchat_or_waits_for_it() {
    let mut test = at_start(None);
    // кнопка — в строке состояния
    test.click("Сообщить о проблеме");
    assert_eq!(test.requests(), [Request::IssueDraft { selfcheck: false }]);
    assert!(test.shows_part("Собираю, что ещё можно приложить"));
    assert!(disabled(&test, "Отправить"), "пустое обращение не отправить");
    test.arrive(vec![Event::IssueDraft(Ok(IssueDraft {
        files: vec![
            IssueFile {
                key: "journal".into(),
                name: "journal.jsonl".into(),
                bytes: 2048.0,
            },
            IssueFile {
                key: "log".into(),
                name: "mixpilot.log".into(),
                bytes: 1_363_149.0,
            },
        ],
        enabled: true,
    }))]);
    assert!(test.shows("Журнал работы за неделю · 2 КБ"));
    assert!(test.shows("Текстовый лог программы · mixpilot.log (1,3 МБ)"));
    // поле «Что случилось» ждёт текста сразу
    test.window.run_steps(2);
    test.window.get_by_label("Отправить").type_text("музыка не идёт");
    test.window.run_steps(3);
    test.click("Текстовый лог программы · mixpilot.log (1,3 МБ)");
    test.click("Отправить");
    assert_eq!(
        test.requests(),
        [Request::SendIssue(Issue {
            text: "музыка не идёт".into(),
            contact: String::new(),
            journal: true,
            log: false,
            selfcheck: None,
        })]
    );
    assert!(test.shows("Собираю…"));
    test.arrive(vec![Event::Done(
        Request::SendIssue(Issue::default()),
        Ok(json!({
            "id": "i-1",
            "state": { "state": "queued", "number": null, "filesSent": 0, "filesTotal": 1, "skipped": [] },
            "outbox": { "enabled": true, "pending": 1, "waiting": 0, "error": "нет связи с MChat" },
        })),
    )]);
    assert!(test.shows_part("Нет связи с MChat. Обращение лежит в очереди"));
    test.click("Сохранить на рабочий стол");
    // окно уже могло спросить, что с обращением: первый раз — через полсекунды
    let mut asked = test.requests();
    assert!(asked.contains(&Request::Call(Call::SaveIssue("i-1".into()))));
    test.arrive(vec![Event::Done(
        Request::Call(Call::SaveIssue("i-1".into())),
        Ok(json!({ "folder": "C:\\Users\\Аня\\Desktop\\MixPilot — обращение" })),
    )]);
    assert!(test.shows("Сохранено: C:\\Users\\Аня\\Desktop\\MixPilot — обращение"));

    // окно спрашивает, что с обращением, пока оно не ушло
    std::thread::sleep(Duration::from_millis(600));
    test.window.run_steps(1);
    asked.extend(test.requests());
    assert!(asked.contains(&Request::IssueState("i-1".into())), "{asked:?}");
    test.arrive(vec![Event::IssueState(Ok(IssueState {
        state: "sent".into(),
        number: Some(42),
        files_sent: 1,
        files_total: 1,
        ..IssueState::default()
    }))]);
    assert!(test.shows("Обращение № 42 принято"));
    std::thread::sleep(Duration::from_millis(1600));
    test.window.run_steps(2);
    assert!(test.requests().is_empty(), "ушло — спрашивать нечего");
    test.click("Готово");
    assert!(!test.shows("Обращение № 42 принято"));
}

#[test]
fn typing_a_report_during_a_lesson_does_not_play_the_lesson() {
    let mut test = in_lesson(0, 12.0);
    test.sent();
    test.click("Сообщить о проблеме");
    test.arrive(vec![Event::IssueDraft(Err("программа не ответила".into()))]);
    test.window.run_steps(2);
    // пробел в поле — буква, а не «Старт»
    test.window.key_press(egui::Key::Space);
    test.window
        .get_by_label("Отправить")
        .type_text("пульт молчит и пробел печатается");
    test.window.run_steps(3);
    test.window.key_press(egui::Key::ArrowRight);
    test.window.run_steps(3);
    let typed: Vec<String> = test
        .window
        .query_all_by_role(Role::MultilineTextInput)
        .filter_map(|n| n.value())
        .collect();
    assert_eq!(typed, ["пульт молчит и пробел печатается"]);
    assert!(
        test.sent().iter().all(|c| c["type"] != "transport"),
        "клавиши урока молчат, пока открыто окно"
    );
    test.click("Отмена");
    test.key(egui::Modifiers::NONE, egui::Key::Space);
    assert_eq!(test.sent(), [json!({ "type": "transport", "action": "play" })]);
}

/// Окно у программы без всего этого (старше 0.5): ни кнопок, ни сообщений, ни лишних вопросов.
#[test]
fn an_old_program_gets_no_extra_questions() {
    let test = at_start(None);
    assert!(!test.shows("QR-код адреса пульта"));
    assert!(test.shows_part("компьютер пока не подключён ни к одной сети"));
    assert!(!test.shows("Прямое подключение — без роутера"));
    assert!(test.requests().is_empty());
}

trait Count {
    fn query_all_label(&self, label: &str) -> usize;
}

impl Count for Test {
    fn query_all_label(&self, label: &str) -> usize {
        self.window.query_all_by_label(label).count()
    }
}
