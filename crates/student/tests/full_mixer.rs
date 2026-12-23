//! Интерфейс Ui24R на экране урока: кнопка в правом нижнем углу, страница пульта на весь экран,
//! полоса с шагом, проверками и песней под ней и дорога назад к видео. Саму страницу здесь играет
//! тест: что окно с ней делает, видно по её месту, а что она говорит, тест присылает сам.

mod common;

use common::{
    lesson, mixer, session, stage_lesson, stage_running, status_with, ui24_status, window_with_pages, Pages,
    Test,
};
use egui::{Rect, Vec2};
use egui_kittest::kittest::Queryable;
use mixpilot_webview::{Area, Event, Failure, Place};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::rc::Rc;

const LAPTOP: Vec2 = Vec2::new(1280.0, 667.0);
const FULL_HD: Vec2 = Vec2::new(1920.0, 1000.0);
const OPEN: &str = "Интерфейс Ui24R";
const BACK: &str = "К видео";

type Shared = Rc<RefCell<Pages>>;

/// Идёт пробный урок дома, интерфейс Ui24R раздаётся на порту 3001.
fn at_home(size: Vec2) -> (Test, Shared) {
    lesson_with(ui24_status("probe-1", 0), size)
}

/// Идёт пробный урок, состояние программы — `status`.
fn lesson_with(status: Value, size: Vec2) -> (Test, Shared) {
    let (mut test, pages) = window_with_pages(size, 1.0);
    test.hello(status.clone(), lesson(), session("running", 1, 52.0));
    now(&mut test, &status, &session("running", 1, 52.0));
    (test, pages)
}

/// Программа прислала новое состояние урока вместе с пультом.
fn now(test: &mut Test, status: &Value, session: &Value) {
    test.message(json!({ "type": "state", "status": status, "session": session, "mirror": mixer() }));
}

/// Страница пульта сказала окну `events`.
fn page_says(test: &mut Test, pages: &Shared, events: Vec<Event>) {
    pages.borrow_mut().inbox.extend(events);
    test.window.run_steps(3);
}

/// Страница пульта соединилась с пультом.
fn ready(test: &mut Test, pages: &Shared) {
    page_says(test, pages, vec![Event::Loaded, Event::Message("ready".into())]);
}

/// Полный пульт открыт и показывает живую страницу.
fn opened(size: Vec2) -> (Test, Shared) {
    let (mut test, pages) = at_home(size);
    test.click(OPEN);
    ready(&mut test, &pages);
    (test, pages)
}

fn place(pages: &Shared) -> Option<Place> {
    pages.borrow().place
}

/// Место, на котором страница видна.
fn shown(pages: &Shared) -> Area {
    match place(pages) {
        Some(Place::Shown(area)) => area,
        other => panic!("страница пульта не на экране: {other:?}"),
    }
}

fn addresses(pages: &Shared) -> Vec<String> {
    pages
        .borrow()
        .opened
        .iter()
        .map(|setup| setup.url.clone())
        .collect()
}

fn rect_of(test: &Test, label: &str) -> Rect {
    test.window.get_by_label(label).rect()
}

/// Проверка шага на полосе: «название: итог».
fn check_rect(test: &Test, message: &str) -> Rect {
    test.window
        .query_by_label_contains(&format!("{message}: "))
        .unwrap_or_else(|| panic!("в полосе нет проверки «{message}»"))
        .rect()
}

#[test]
fn the_button_opens_the_mixer_and_the_same_corner_leads_back_to_the_video() {
    let (mut test, pages) = at_home(FULL_HD);
    assert!(test.shows("Видео урока"));
    assert_eq!(
        addresses(&pages),
        [""; 0],
        "пока пульт не просили, страница не открыта"
    );
    let door = rect_of(&test, OPEN);
    assert!(
        door.right() > FULL_HD.x - 40.0 && door.bottom() > FULL_HD.y - 40.0,
        "кнопка пульта — справа внизу: {door:?}"
    );

    test.click(OPEN);
    // имя, а не 127.0.0.1: с ним интерфейс Ui24R к пульту не подключается
    assert_eq!(addresses(&pages), ["http://localhost:3001/mixer.html"]);
    assert!(test.shows("Открываю пульт…"));
    assert!(
        matches!(place(&pages), Some(Place::Aside(_))),
        "пока пульт на странице не живой, её не видно: {:?}",
        place(&pages)
    );

    ready(&mut test, &pages);
    assert!(!test.shows("Открываю пульт…"));
    let page = shown(&pages);
    assert_eq!((page.left, page.top), (0, 0), "страница — от верхнего угла окна");
    assert_eq!(page.width, 1920, "страница — во всю ширину");
    assert!(
        page.height >= 720,
        "пульту хватает высоты на полный размер: {}",
        page.height
    );

    let back = rect_of(&test, BACK);
    assert!(
        back.right() > FULL_HD.x - 40.0 && back.bottom() > FULL_HD.y - 40.0,
        "«К видео» — в том же углу: {back:?}"
    );
    assert!(!test.shows("Видео урока"));

    test.click(BACK);
    assert_eq!(
        place(&pages),
        Some(Place::Hidden),
        "страница спрятана, но не закрыта"
    );
    assert!(test.shows("Видео урока"));

    // второй раз пульт приходит сразу: страница та же
    test.click(OPEN);
    shown(&pages);
    assert_eq!(addresses(&pages).len(), 1);
    assert_eq!(
        pages.borrow().returned,
        1,
        "ушла со своего адреса — вернётся на него"
    );
}

#[test]
fn under_the_mixer_there_is_the_song_and_every_check_of_the_step() {
    for size in [FULL_HD, Vec2::new(1536.0, 800.0), LAPTOP] {
        let (mut test, pages) = window_with_pages(size, 1.0);
        let status = ui24_status("stage-1", 0);
        test.hello(status.clone(), stage_lesson(), stage_running(0, 47.0));
        now(&mut test, &status, &stage_running(0, 47.0));
        test.click(OPEN);
        ready(&mut test, &pages);

        let page = shown(&pages);
        let below = page.height as f32;
        let song = rect_of(&test, "Полоса урока");
        assert!(song.top() >= below, "{size:?}: песня видна под страницей");
        assert!(song.width() > size.x * 0.5, "{size:?}: песня во всю полосу");
        let messages = [
            "Оркестр, ритм-группа, хор, рояль и оба солиста открыты до начала",
            "Открытые каналы стоят в рабочей зоне фейдера (−20…+6 дБ)",
            "Запасные Вокал 3 и Вокал 4 закрыты до начала: MUTE или фейдер ниже −30 дБ",
            "Срез низа (HPF) от 80 Гц на гитаре, хоре и вокалах",
            "Мастер-фейдер стоит между −6 и +3 дБ",
        ];
        for message in messages {
            let rect = check_rect(&test, message);
            assert!(
                rect.top() >= below && rect.bottom() <= song.top() && rect.right() <= size.x,
                "{size:?}: проверка «{message}» видна целиком: {rect:?}, страница до {below}"
            );
        }
        assert!(test.shows("Настройка перед номером"));
        // пульту — большая часть окна
        assert!(
            below >= size.y * 0.7,
            "{size:?}: странице досталось {below} из {}",
            size.y
        );
    }
}

/// Страница пульта не меняет размер посреди песни: ни от шага к шагу, ни когда у проверок появляются
/// пояснения. Иначе фейдер уезжал бы из-под руки.
#[test]
fn the_page_keeps_its_size_through_the_whole_lesson() {
    for size in [FULL_HD, LAPTOP, Vec2::new(853.0, 533.0)] {
        let (mut test, pages) = window_with_pages(size, 1.0);
        let status = ui24_status("stage-1", 0);
        test.hello(status.clone(), stage_lesson(), stage_running(0, 47.0));
        let mut fresh = stage_running(0, 0.0);
        fresh["everPlayed"] = json!(false);
        for check in fresh["checks"].as_array_mut().unwrap() {
            check["status"] = json!("pending");
            check["value"] = json!("");
            check["detail"] = json!("");
        }
        now(&mut test, &status, &fresh);
        test.click(OPEN);
        ready(&mut test, &pages);
        let first = shown(&pages);
        for (step, pos) in [0.0, 82.0, 105.0, 163.0, 182.0, 221.0, 276.0]
            .into_iter()
            .enumerate()
        {
            now(&mut test, &status, &stage_running(step, pos));
            assert_eq!(shown(&pages), first, "{size:?}: шаг {}", step + 1);
        }
        let mut again = stage_running(1, 90.0);
        again["steps"][1]["attempt"] = json!(3);
        now(&mut test, &status, &again);
        assert_eq!(shown(&pages), first, "{size:?}: шаг заново");
        let mut between = stage_running(1, 104.0);
        between["activeStep"] = json!(-1);
        now(&mut test, &status, &between);
        assert_eq!(shown(&pages), first, "{size:?}: между шагами");
        let mut over = stage_running(6, 292.0);
        over["atEnd"] = json!(true);
        now(&mut test, &status, &over);
        assert_eq!(shown(&pages), first, "{size:?}: запись закончилась");
    }
}

#[test]
fn the_strip_can_be_short_or_with_everything() {
    let step_text = "Открой всех, кто звучит с первой ноты";
    let status = ui24_status("stage-1", 0);
    let open = |size: Vec2| {
        let (mut test, pages) = window_with_pages(size, 1.0);
        test.hello(status.clone(), stage_lesson(), stage_running(0, 47.0));
        now(&mut test, &status, &stage_running(0, 47.0));
        test.click(OPEN);
        ready(&mut test, &pages);
        (test, pages)
    };
    // на ноутбуке сначала коротко: страница важнее
    let (mut test, pages) = open(LAPTOP);
    assert!(!test.shows_part(step_text));
    let brief = shown(&pages);
    test.click("подробнее");
    assert!(test.shows_part(step_text));
    let wordy = shown(&pages);
    assert!(
        wordy.height < brief.height,
        "подробной полосе нужно больше места: {wordy:?} и {brief:?}"
    );
    test.click("короче");
    assert_eq!(shown(&pages), brief);

    // в большом окне хватает места и на текст шага
    let (test, _pages) = open(FULL_HD);
    assert!(test.shows_part(step_text));
    assert!(test.shows("короче"));
}

#[test]
fn keys_pressed_on_the_mixer_page_lead_the_lesson() {
    let (mut test, pages) = opened(LAPTOP);
    test.sent();
    page_says(&mut test, &pages, vec![Event::Message("space".into())]);
    assert_eq!(test.sent(), [json!({ "type": "transport", "action": "play" })]);
    page_says(&mut test, &pages, vec![Event::Message("step-next".into())]);
    let sent = test.sent();
    assert_eq!(sent.len(), 1, "к соседнему шагу: {sent:?}");
    assert_eq!(sent[0]["type"], "transport");
    assert_eq!(sent[0]["action"], "seek");
    // чужие слова страницы окно не слушает
    page_says(&mut test, &pages, vec![Event::Message("finish".into())]);
    assert_eq!(test.sent(), [] as [Value; 0]);

    // страница спрятана: с неё ничего не приходит и ничего не делает
    test.click(BACK);
    test.sent();
    page_says(&mut test, &pages, vec![Event::Message("space".into())]);
    assert_eq!(test.sent(), [] as [Value; 0]);
}

#[test]
fn the_page_steps_aside_for_the_theory() {
    let (mut test, pages) = opened(LAPTOP);
    shown(&pages);
    test.click("Теория");
    assert_eq!(
        place(&pages),
        Some(Place::Hidden),
        "страница не закрывает окно с теорией"
    );
    // пока окно с теорией открыто, клавиши урока не работают
    test.sent();
    page_says(&mut test, &pages, vec![Event::Message("space".into())]);
    assert_eq!(test.sent(), [] as [Value; 0]);
    test.key(egui::Modifiers::NONE, egui::Key::Escape);
    test.window.run_steps(3);
    shown(&pages);
    assert!(test.shows(BACK), "Esc закрыл теорию, а пульт остался");
}

#[test]
fn without_webview2_the_window_says_what_to_do() {
    let (mut test, pages) = at_home(LAPTOP);
    test.click(OPEN);
    page_says(&mut test, &pages, vec![Event::Failed(Failure::NoRuntime)]);
    assert_eq!(place(&pages), None);
    assert!(test.shows("Чтобы показать пульт здесь, нужен WebView2"));
    // урок идёт и без страницы
    assert!(test.shows("Полоса урока") && test.shows(BACK));

    test.click("Скачать WebView2");
    test.click("Открыть пульт в браузере");
    assert_eq!(
        *test.opened.borrow(),
        [
            "https://developer.microsoft.com/microsoft-edge/webview2/consumer/",
            "http://localhost:3001/mixer.html"
        ]
    );
    test.click("Попробовать ещё раз");
    assert_eq!(addresses(&pages).len(), 2);
    ready(&mut test, &pages);
    shown(&pages);
    assert!(!test.shows("Чтобы показать пульт здесь, нужен WebView2"));
}

#[test]
fn a_page_that_stopped_comes_back_by_itself_but_not_forever() {
    let (mut test, pages) = opened(LAPTOP);
    page_says(&mut test, &pages, vec![Event::Failed(Failure::Stopped)]);
    assert_eq!(addresses(&pages).len(), 2, "окно открыло страницу заново");
    assert!(test.shows("Открываю пульт…"));
    page_says(&mut test, &pages, vec![Event::Failed(Failure::Stopped)]);
    assert_eq!(addresses(&pages).len(), 2, "второй раз подряд — спрашивает");
    assert!(test.shows("Страница пульта остановилась"));

    // вернуться к видео и снова к пульту — тоже попытка
    test.click(BACK);
    test.click(OPEN);
    assert_eq!(addresses(&pages).len(), 3);
}

#[test]
fn a_page_that_says_nothing_is_shown_anyway() {
    let (mut test, pages) = at_home(LAPTOP);
    test.click(OPEN);
    page_says(&mut test, &pages, vec![Event::Loaded]);
    assert!(matches!(place(&pages), Some(Place::Aside(_))));
    std::thread::sleep(std::time::Duration::from_millis(4100));
    test.window.run_steps(2);
    shown(&pages);
}

/// Состояние программы на стенде: пульт по адресу `host`.
fn stand(host: &str, mock: bool) -> Value {
    status_with(json!({
        "mode": "stand", "home": false, "standPlayer": "native", "mixerHost": host, "mock": mock,
        "lesson": "probe-1", "session": "running",
        "audio": { "ready": true, "device": "Soundcraft USB Audio ASIO", "version": "0.1.0-beta.4", "problem": null },
    }))
}

#[test]
fn on_the_stand_it_is_the_real_mixer() {
    let (mut test, pages) = lesson_with(stand("192.168.0.101", false), LAPTOP);
    assert!(
        test.shows_part("или по кнопке «Интерфейс Ui24R»"),
        "подпись под пультом урока говорит, где его крутить"
    );
    test.click(OPEN);
    assert_eq!(addresses(&pages), ["http://192.168.0.101/mixer.html"]);
    page_says(
        &mut test,
        &pages,
        vec![Event::Failed(Failure::Address("нет связи".into()))],
    );
    assert!(test.shows("Пульт не отвечает: нет связи"));
    assert!(test.shows_part("пульт 192.168.0.101 включён"));
}

#[test]
fn without_a_mixer_there_is_no_button() {
    let (test, _pages) = lesson_with(stand("192.168.0.101", true), LAPTOP);
    assert!(!test.shows(OPEN), "пробный стенд: пульта нет");
    let (test, _pages) = lesson_with(stand(" ", false), LAPTOP);
    assert!(!test.shows(OPEN), "адрес пульта не задан");
}

#[test]
fn without_the_ui24r_copy_the_mixer_is_mixpilots_own() {
    let mut status = ui24_status("probe-1", 0);
    status["ui24"] = json!({ "port": 0, "ready": false, "clients": 0 });
    let (mut test, pages) = lesson_with(status, LAPTOP);
    assert!(!test.shows(OPEN));
    test.click("Полный пульт");
    assert_eq!(addresses(&pages), ["http://localhost:3000/mixer"]);
}

#[test]
fn when_the_lesson_ends_the_mixer_closes_and_the_next_one_starts_with_the_video() {
    let (mut test, pages) = opened(LAPTOP);
    let finished = status_with(json!({ "lesson": "probe-1", "session": "finished" }));
    now(&mut test, &finished, &session("finished", -1, 180.0));
    assert_eq!(place(&pages), None, "страница закрыта");
    let again = ui24_status("probe-1", 0);
    now(&mut test, &again, &session("running", 0, 0.0));
    assert!(test.shows("Видео урока"));
    assert_eq!(place(&pages), None);
}

#[test]
fn the_end_of_the_recording_offers_to_finish() {
    let (mut test, _pages) = opened(LAPTOP);
    assert!(
        !test.shows("Закончить урок"),
        "посреди песни рядом с «К видео» нечего нажать по ошибке"
    );
    let mut over = session("running", 2, 180.0);
    over["atEnd"] = json!(true);
    now(&mut test, &ui24_status("probe-1", 1), &over);
    test.sent();
    test.click("Закончить урок");
    assert_eq!(test.sent(), [json!({ "type": "finish" })]);
}

#[test]
fn a_lost_link_is_seen_over_the_mixer() {
    let (mut test, pages) = opened(LAPTOP);
    let top = shown(&pages).top;
    assert_eq!(top, 0);
    assert!(
        !test.shows("Сообщить о проблеме"),
        "верхней строки над пультом нет"
    );
    test.arrive(vec![mixpilot_student::link::Event::Link(false)]);
    assert!(
        test.shows("Сообщить о проблеме"),
        "без связи верхняя строка вернулась"
    );
}

#[test]
fn a_new_mixer_address_opens_the_new_mixer() {
    let (mut test, pages) = lesson_with(stand("192.168.0.101", false), LAPTOP);
    test.click(OPEN);
    ready(&mut test, &pages);
    now(
        &mut test,
        &stand("192.168.0.102", false),
        &session("running", 1, 52.0),
    );
    test.window.run_steps(2);
    assert_eq!(
        addresses(&pages),
        [
            "http://192.168.0.101/mixer.html",
            "http://192.168.0.102/mixer.html"
        ]
    );
}

#[test]
fn links_of_the_page_open_in_the_browser() {
    let (mut test, pages) = opened(LAPTOP);
    page_says(
        &mut test,
        &pages,
        vec![Event::Outside("https://www.soundcraft.com/".into())],
    );
    assert_eq!(*test.opened.borrow(), ["https://www.soundcraft.com/"]);
}

/// Урок дома на тринадцати каналах в окне такого размера.
fn on_thirteen_channels(size: Vec2) -> (Test, Shared) {
    let (mut test, pages) = window_with_pages(size, 1.0);
    let status = ui24_status("probe-1", 0);
    let mut wide = mixer();
    let one = wide["channels"][0].clone();
    for k in 4..=13 {
        let mut channel = one.clone();
        channel["index"] = json!(k);
        channel["name"] = json!(format!("Вокал {k}"));
        wide["channels"].as_array_mut().unwrap().push(channel);
    }
    test.hello(status.clone(), lesson(), session("running", 1, 52.0));
    test.message(json!({
        "type": "state", "status": status, "session": session("running", 1, 52.0), "mirror": wide,
    }));
    (test, pages)
}

#[test]
fn on_a_laptop_the_button_is_smaller_and_still_in_the_corner() {
    let size = Vec2::new(1536.0, 800.0);
    let (mut test, pages) = on_thirteen_channels(size);
    let door = rect_of(&test, OPEN);
    assert!(
        door.width() > 100.0 && door.width() < 140.0 && door.height() < 100.0,
        "{door:?}"
    );
    assert!(
        door.right() > size.x - 40.0 && door.bottom() > size.y - 40.0,
        "{door:?}"
    );
    test.click(OPEN);
    assert_eq!(addresses(&pages), ["http://localhost:3001/mixer.html"]);
}

#[test]
fn in_a_narrow_window_the_button_is_a_tab_at_the_edge() {
    let (mut test, pages) = on_thirteen_channels(Vec2::new(853.0, 533.0));
    let door = rect_of(&test, OPEN);
    assert!(door.width() < 60.0 && door.height() > 150.0, "{door:?}");
    // «Мастер» и каналы кнопка не закрывает
    let first = rect_of(&test, "Голос: панель канала");
    assert!(first.right() < door.left());
    test.click(OPEN);
    ready(&mut test, &pages);
    let page = shown(&pages);
    assert!(page.height as f32 > 533.0 * 0.5, "{page:?}");
}

#[test]
fn the_page_of_this_window_is_not_a_tablet() {
    let (mut test, pages) = opened(LAPTOP);
    // программа видит одну страницу пульта — это окно
    let status = |clients: u32| {
        let mut status = ui24_status("probe-1", clients);
        status["session"] = Value::Null;
        status["lesson"] = Value::Null;
        status["tabletAddresses"] = json!(["192.168.0.10"]);
        status
    };
    now(
        &mut test,
        &ui24_status("probe-1", 1),
        &session("running", 1, 52.0),
    );
    assert_eq!(test.window.state().tablets(), 0);
    now(
        &mut test,
        &ui24_status("probe-1", 2),
        &session("running", 1, 52.0),
    );
    assert_eq!(test.window.state().tablets(), 1);
    // урок закончен, страница закрыта: теперь все они — планшеты
    now(&mut test, &status(1), &Value::Null);
    assert_eq!(place(&pages), None);
    assert_eq!(test.window.state().tablets(), 1);
}
