//! Общие заготовки тестов окна ученика: программа MixPilot, роль которой играет сам тест, и
//! сообщения, какие она присылает. Урок в них пробный, придуманный для тестов.
#![allow(dead_code)]

use egui::{Pos2, Vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use mixpilot_student::app::StudentApp;
use mixpilot_student::full_mixer::MixerPage;
use mixpilot_student::link::{Event, Request, Server, VideoOpener};
use mixpilot_student::model::ServerMessage;
use mixpilot_video::{Frame, Source};
use mixpilot_webview::{Place, Setup};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

pub type Window = Harness<'static, StudentApp>;

/// Провод между окном и «программой»: что программа пришлёт в следующем кадре и что ей прислало
/// окно.
#[derive(Default)]
pub struct Wire {
    pub inbox: Vec<Event>,
    pub sent: Vec<Value>,
    pub requests: Vec<Request>,
    /// Окно сказало программе, что его закрывают.
    pub closed: bool,
    /// Видео урока: какие открывали и почему следующее не откроется (`None` — откроется).
    pub videos: Arc<Mutex<Videos>>,
}

#[derive(Default)]
pub struct Videos {
    pub opened: Vec<String>,
    pub broken: Option<String>,
}

/// Видео урока в тестах: три минуты, 25 кадров в секунду, 160×90, ключевой кадр раз в секунду.
/// На кадре тёмная сцена и пятно света, которое медленно ходит из стороны в сторону.
pub struct FakeVideo {
    at: u32,
}

/// Кадров в выдуманном видео.
const VIDEO_FRAMES: u32 = 180 * 25;
const VIDEO_SIZE: (u32, u32) = (160, 90);

/// Кадр номер `k` выдуманного видео.
fn stage(k: u32) -> Vec<u8> {
    let (w, h) = VIDEO_SIZE;
    let phase = f64::from(k) / 25.0 * 0.3;
    let (cx, cy) = (f64::from(w) * (0.5 + 0.25 * phase.sin()), f64::from(h) * 0.5);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let (dx, dy) = ((f64::from(x) - cx) / 34.0, (f64::from(y) - cy) / 26.0);
            // пол сцены чуть темнее
            let floor = if y > h * 3 / 4 { 0.55 } else { 1.0 };
            let light = (-(dx * dx + dy * dy)).exp() * floor;
            let mix = |dark: f64, lit: f64| (dark + (lit - dark) * light).round() as u8;
            rgba.extend([mix(16.0, 236.0), mix(20.0, 198.0), mix(32.0, 152.0), 255]);
        }
    }
    rgba
}

impl Source for FakeVideo {
    fn size(&self) -> (u32, u32) {
        VIDEO_SIZE
    }

    fn duration(&self) -> Option<f64> {
        Some(f64::from(VIDEO_FRAMES) / 25.0)
    }

    fn seek(&mut self, time: f64) -> Result<(), String> {
        self.at = ((time * 25.0 + 1e-6).floor().max(0.0) as u32) / 25 * 25;
        Ok(())
    }

    fn next(&mut self) -> Result<Option<Frame>, String> {
        if self.at >= VIDEO_FRAMES {
            return Ok(None);
        }
        let k = self.at;
        self.at += 1;
        Ok(Some(Frame {
            time: f64::from(k) / 25.0,
            width: VIDEO_SIZE.0,
            height: VIDEO_SIZE.1,
            rgba: stage(k),
        }))
    }
}

pub struct Fake(pub Rc<RefCell<Wire>>);

impl Server for Fake {
    fn events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.0.borrow_mut().inbox)
    }

    fn send(&mut self, command: Value) {
        self.0.borrow_mut().sent.push(command);
    }

    fn request(&mut self, request: Request) {
        self.0.borrow_mut().requests.push(request);
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:3000{path}")
    }

    fn closing(&mut self) {
        self.0.borrow_mut().closed = true;
    }

    fn video(&self) -> VideoOpener {
        let videos = self.0.borrow().videos.clone();
        Arc::new(move |path: &str| {
            let mut videos = videos.lock().unwrap();
            videos.opened.push(path.to_string());
            match &videos.broken {
                Some(why) => Err(why.clone()),
                None => Ok(Box::new(FakeVideo { at: 0 }) as Box<dyn Source>),
            }
        })
    }
}

/// Страница полного пульта в тестах: какую открывали, где она стоит и что скажет в следующем кадре.
#[derive(Default)]
pub struct Pages {
    /// Какие страницы открывали, по порядку.
    pub opened: Vec<Setup>,
    /// Где страница сейчас; `None` — закрыта.
    pub place: Option<Place>,
    pub inbox: Vec<mixpilot_webview::Event>,
    /// Сколько раз страницу возвращали на её адрес.
    pub returned: usize,
}

struct FakePage(Rc<RefCell<Pages>>);

impl MixerPage for FakePage {
    fn place(&mut self, place: Place) {
        self.0.borrow_mut().place = Some(place);
    }

    fn come_back(&mut self) {
        self.0.borrow_mut().returned += 1;
    }

    fn events(&mut self) -> Vec<mixpilot_webview::Event> {
        std::mem::take(&mut self.0.borrow_mut().inbox)
    }
}

impl Drop for FakePage {
    fn drop(&mut self) {
        self.0.borrow_mut().place = None;
    }
}

/// Окно, которому есть чем показать страницу пульта: вместо WebView2 её играет сам тест.
pub fn window_with_pages(size: Vec2, scale: f32) -> (Test, Rc<RefCell<Pages>>) {
    let pages: Rc<RefCell<Pages>> = Rc::default();
    let theirs = pages.clone();
    let test = build(None, size, scale, move |app| {
        let open = move |setup: Setup, _wake: Box<dyn Fn()>| -> Box<dyn MixerPage> {
            let mut pages = theirs.borrow_mut();
            pages.opened.push(setup);
            pages.place = Some(Place::Hidden);
            Box::new(FakePage(theirs.clone()))
        };
        app.set_mixer_pages(PathBuf::from("WebView2"), Box::new(open));
    });
    (test, pages)
}

/// Окно в тесте, провод к нему и адреса, которые окно открывало в браузере.
pub struct Test {
    pub window: Window,
    pub wire: Rc<RefCell<Wire>>,
    pub opened: Rc<RefCell<Vec<String>>>,
}

/// Пустая папка для одного теста.
pub fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("student").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Тема, в которой тесты снимают окно: `MIXPILOT_THEME=light` или `dark`; без переменной —
/// тёмная (у самого окна по умолчанию светлая, это проверяет тест выбора темы).
pub fn test_theme() -> mixpilot_ui::theme::Choice {
    std::env::var("MIXPILOT_THEME")
        .ok()
        .map(|word| mixpilot_ui::theme::Choice::from_word(word.trim()))
        .unwrap_or(mixpilot_ui::theme::Choice::Dark)
}

/// Окно размером с экран ноутбука. `prefs` — где окно помнит имя ученика.
pub fn window(prefs: Option<PathBuf>) -> Test {
    window_sized(prefs, Vec2::new(1280.0, 800.0), 1.0)
}

pub fn window_sized(prefs: Option<PathBuf>, size: Vec2, scale: f32) -> Test {
    build(prefs, size, scale, |_| {})
}

/// Окно, которое тест сначала настроил: например, дал ему, чем запускать MixPilot.
pub fn window_with(configure: impl FnOnce(&mut StudentApp) + 'static) -> Test {
    build(None, Vec2::new(1280.0, 800.0), 1.0, configure)
}

fn build(
    prefs: Option<PathBuf>,
    size: Vec2,
    scale: f32,
    configure: impl FnOnce(&mut StudentApp) + 'static,
) -> Test {
    let wire: Rc<RefCell<Wire>> = Rc::default();
    let opened: Rc<RefCell<Vec<String>>> = Rc::default();
    let (to_app, seen) = (wire.clone(), opened.clone());
    // окно создаётся раньше, чем помощник тестов ставит свою тему, поэтому тема — и здесь
    let light = test_theme() == mixpilot_ui::theme::Choice::Light;
    let mut window = Harness::builder()
        .with_size(size)
        .with_pixels_per_point(scale)
        .with_theme(if light {
            egui::Theme::Light
        } else {
            egui::Theme::Dark
        })
        .build_eframe(move |cc| {
            let mut app = StudentApp::new(&cc.egui_ctx, Box::new(Fake(to_app)), prefs);
            // прокрутка к кнопке сразу, без плавного хода: щелчок попадает туда, где кнопка видна
            cc.egui_ctx
                .all_styles_mut(|style| style.scroll_animation = egui::style::ScrollAnimation::none());
            app.set_opener(Box::new(move |url| seen.borrow_mut().push(url.to_string())));
            // снимки в светлой теме: MIXPILOT_THEME=light
            app.set_theme(test_theme());
            configure(&mut app);
            app
        });
    window.run_steps(2);
    Test { window, wire, opened }
}

impl Test {
    /// Программа прислала события: окно разбирает их в следующем кадре.
    pub fn arrive(&mut self, events: Vec<Event>) {
        self.wire.borrow_mut().inbox.extend(events);
        self.window.run_steps(3);
    }

    /// Программа прислала сообщение по WebSocket.
    pub fn message(&mut self, message: Value) {
        let parsed = ServerMessage::parse(&message.to_string()).unwrap();
        self.arrive(vec![Event::Message(parsed)]);
    }

    /// Связь есть, и программа поздоровалась.
    pub fn hello(&mut self, status: Value, lesson: Value, session: Value) {
        self.arrive(vec![Event::Link(true)]);
        self.message(json!({
            "type": "hello", "status": status, "lesson": lesson, "session": session,
            "mirror": null, "pos": 0, "play": false,
        }));
    }

    pub fn state(&mut self, status: Value, session: Value) {
        self.message(json!({ "type": "state", "status": status, "session": session, "mirror": null }));
    }

    /// Команды, которые окно отправило по WebSocket (и забыть их).
    pub fn sent(&self) -> Vec<Value> {
        std::mem::take(&mut self.wire.borrow_mut().sent)
    }

    /// Запросы, которые окно сделало по HTTP (и забыть их).
    pub fn requests(&self) -> Vec<Request> {
        std::mem::take(&mut self.wire.borrow_mut().requests)
    }

    /// Щёлкнуть по тому, что так подписано; ниже края окна — сначала прокрутить к нему. После
    /// прокрутки egui пропускает щелчок, если мышь до него не побывала над кнопкой.
    pub fn click(&mut self, label: &str) {
        self.window.get_by_label(label).scroll_to_me();
        self.window.run_steps(2);
        self.window.get_by_label(label).hover();
        self.window.run_steps(2);
        self.window.get_by_label(label).click();
        self.window.run_steps(3);
    }

    /// Нажать и отпустить левую кнопку мыши в точке окна.
    pub fn press(&mut self, pos: Pos2) {
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.window.event(egui::Event::PointerMoved(pos));
        self.window.step();
        self.window.event(button(true));
        self.window.step();
        self.window.event(button(false));
        self.window.run_steps(3);
    }

    /// Двойной щелчок. Кадр теста — четверть секунды, а egui ждёт второй щелчок 0,3 с, поэтому на
    /// время щелчка ожидание длиннее. Перед ним — пауза: щелчок, бывший незадолго до этого, egui
    /// посчитал бы третьим, и вышел бы тройной.
    pub fn double_click(&mut self, pos: Pos2) {
        self.window.run_steps(10);
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let usual = self
            .window
            .ctx
            .options(|o| o.input_options.max_double_click_delay);
        self.window
            .ctx
            .options_mut(|o| o.input_options.max_double_click_delay = 2.0);
        self.window.event(egui::Event::PointerMoved(pos));
        self.window.step();
        for pressed in [true, false, true, false] {
            self.window.event(button(pressed));
            self.window.step();
        }
        self.window.run_steps(3);
        self.window
            .ctx
            .options_mut(|o| o.input_options.max_double_click_delay = usual);
    }

    /// Потянуть мышью с нажатой левой кнопкой из `from` в `to` (по кадру на каждый шаг пути).
    pub fn drag(&mut self, from: Pos2, to: Pos2) {
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.window.event(egui::Event::PointerMoved(from));
        self.window.step();
        self.window.event(button(from, true));
        self.window.step();
        for k in 1..=4 {
            let t = k as f32 / 4.0;
            self.window
                .event(egui::Event::PointerMoved(from + (to - from) * t));
            self.window.step();
        }
        self.window.event(button(to, false));
        self.window.run_steps(3);
    }

    /// Набрать текст в поле ввода (на экране оно одно): щелчок по полю, потом текст.
    pub fn type_in(&mut self, text: &str) {
        self.window.get_by_role(egui::accesskit::Role::TextInput).focus();
        self.window.run_steps(2);
        self.window
            .get_by_role(egui::accesskit::Role::TextInput)
            .type_text(text);
        self.window.run_steps(3);
    }

    /// Провернуть колесо мыши над точкой окна на `lines` щелчков: от себя — плюс.
    pub fn wheel(&mut self, pos: Pos2, lines: f32) {
        self.window.event(egui::Event::PointerMoved(pos));
        self.window.run_steps(2);
        self.window.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: Vec2::new(0.0, lines),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        });
        self.window.run_steps(3);
    }

    pub fn key(&mut self, modifiers: egui::Modifiers, key: egui::Key) {
        self.window.key_press_modifiers(modifiers, key);
        self.window.run_steps(2);
    }

    /// Есть ли в окне надпись или кнопка с таким текстом.
    pub fn shows(&self, label: &str) -> bool {
        self.window.query_by_label(label).is_some()
    }

    /// Есть ли в окне надпись, в которой встречается `part`.
    pub fn shows_part(&self, part: &str) -> bool {
        self.window.query_by_label_contains(part).is_some()
    }

    /// Есть ли в окне хотя бы одна надпись с таким текстом (их может быть несколько: путь в
    /// верхней строке и заголовок экрана).
    pub fn shows_some(&self, label: &str) -> bool {
        self.window.query_all_by_label(label).next().is_some()
    }

    /// Режим в верхней строке: «Со стендом», «Дома, без пульта». Пусто — режим не выбран.
    pub fn mode(&self) -> String {
        ["сменить режим", "режим"]
            .into_iter()
            .find_map(|label| self.window.query_by_label(label))
            .and_then(|node| node.accesskit_node().value())
            .unwrap_or_default()
    }
}

/// Окно дома на стартовом экране, уроки получены.
pub fn at_start(prefs: Option<PathBuf>) -> Test {
    let mut test = window(prefs);
    test.hello(home_status(), Value::Null, Value::Null);
    assert_eq!(test.requests(), [Request::Lessons], "окно спросило уроки");
    test.arrive(vec![lessons_event()]);
    test
}

/// Окно с идущим уроком: шаг `active` (−1 — между шагами), позиция `pos`.
pub fn in_lesson(active: i64, pos: f64) -> Test {
    let mut test = window(None);
    let status = status_with(json!({ "lesson": "probe-1", "session": "running" }));
    test.hello(status, lesson(), session("running", active, pos));
    test.message(json!({ "type": "pos", "pos": pos, "play": false }));
    test
}

/// Состояние программы дома: пульт виртуальный, звук считает своя программа, MixPilot Studio на
/// этом компьютере стоит.
pub fn home_status() -> Value {
    json!({
        "mock": false, "mode": "home", "modes": ["stand", "home"], "home": true,
        "mixer": true, "player": true, "playing": false, "pos": 0,
        "homeSound": "native",
        "audio": { "ready": true, "device": "Динамики (Realtek)", "version": "0.1.0-beta.3", "problem": null },
        "lesson": null, "session": null, "version": "0.9.0", "port": 3000, "studio": studio(true),
    })
}

/// Страница загрузки MixPilot Studio, как её называет программа.
pub const STUDIO_PAGE: &str = "https://mchat-ai.com/downloads/mixpilot/#studio";

/// Что программа говорит о MixPilot Studio: стоит на этом компьютере или нет.
pub fn studio(installed: bool) -> Value {
    json!({ "installed": installed, "version": installed.then_some("0.2.0"), "url": STUDIO_PAGE })
}

/// То же состояние с изменениями.
pub fn status_with(changes: Value) -> Value {
    let mut status = home_status();
    for (key, value) in changes.as_object().unwrap() {
        status[key] = value.clone();
    }
    status
}

/// Список уроков, как его отдаёт программа: два урока и урок с ошибкой.
pub fn lessons() -> Value {
    json!([
        { "id": "probe-1", "title": "Пробный урок: громкость и баланс", "dir": "probe-1" },
        { "id": "probe-2", "title": "Пробный урок: реверберация", "dir": "probe-2" },
        { "id": "broken", "title": "Урок с ошибкой", "dir": "broken",
          "error": "шаг 2, проверка 1: нет поля target" },
    ])
}

pub fn lessons_event() -> Event {
    Event::Lessons(Ok(serde_json::from_value(lessons()).unwrap()))
}

/// Пробный урок: три шага по песне в три минуты, маркер и регион.
pub fn lesson() -> Value {
    json!({
        "id": "probe-1", "title": "Пробный урок: громкость и баланс", "description": "", "duration": 180,
        "home": true, "video": { "position": 0, "soffs": 0, "url": "/media/probe-1/video" },
        "steps": [
            { "id": "voice", "title": "Голос над музыкой", "text": "", "from": 0, "to": 40, "videoFrom": 0 },
            { "id": "balance", "title": "Баланс", "text": "", "from": 40, "to": 90, "videoFrom": 40 },
            { "id": "space", "title": "Пространство", "text": "", "from": 100, "to": 150, "videoFrom": 100 },
        ],
        "markers": [
            { "name": "Куплет", "pos": 12, "isRegion": false },
            { "name": "Припев", "pos": 60, "end": 84, "isRegion": true },
        ],
    })
}

/// Пульт пробного урока, как его шлёт программа: голос (гейн дорожки), музыка (закрыта, фейдер
/// внизу), бас (перегруз на входе), реверберация и мастер.
pub fn mixer() -> Value {
    json!({
        "master": { "fader": -3.5, "mute": false, "meter": -12, "peak": -6.5, "clip": false },
        "fx": [{ "index": 1, "preset": "Plate", "type": "реверб", "fader": -200, "mute": true, "meter": -200 }],
        "channels": [
            { "index": 1, "name": "Голос", "mixerName": "Vox", "fader": -6, "mute": false, "solo": false,
              "hpf": 80, "pan": 0.5, "gain": 0, "gainKind": "track", "source": "usb.1", "meter": -20,
              "post": -18, "pre": -14, "peak": -9, "clip": false, "quiet": false, "gr": 0 },
            { "index": 2, "name": "Музыка", "mixerName": "Mus", "fader": -200, "mute": true, "gain": 0,
              "gainKind": "track", "source": "usb.2", "meter": -200, "pre": -30, "peak": -24, "clip": false },
            { "index": 3, "name": "Бас", "mixerName": "Bass", "fader": 0, "mute": false, "gain": null,
              "gainKind": null, "source": "usb.3", "meter": -8, "pre": -2, "peak": -0.5, "clip": true },
        ],
    })
}

/// Пульт урока на 13 каналах, как у настоящих уроков на сцене (имена выдуманы для снимка):
/// оркестр, ритм-группа, четыре вокала, хор, рояль, реверберация и мастер.
pub fn thirteen_channels() -> Value {
    let names = [
        "Оркестр L",
        "Оркестр R",
        "Барабаны",
        "Бас",
        "Гитара",
        "Вокал 1",
        "Вокал 2",
        "Вокал 3",
        "Вокал 4",
        "Хор L",
        "Хор R",
        "Рояль L",
        "Рояль R",
    ];
    let channels: Vec<Value> = names
        .iter()
        .enumerate()
        .map(|(k, name)| {
            let quiet = matches!(k, 9 | 10);
            json!({
                "index": k + 1, "name": name, "mixerName": name, "fader": if quiet { -200.0 } else { -6.0 + (k % 4) as f64 },
                "mute": quiet, "solo": false, "hpf": if (5..=8).contains(&k) { 100 } else { 0 },
                "eq": k == 6, "comp": (5..=8).contains(&k), "gr": if k == 6 { 0.15 } else { 0.0 },
                "pan": 0.5, "gain": 0, "gainKind": "track", "source": format!("usb.{}", k + 1),
                "meter": if quiet { -200 } else { -24 + (k % 5) as i64 * 2 },
                "pre": if quiet { -60 } else { -16 + (k % 3) as i64 * 2 },
                "peak": if quiet { -200 } else { -10 - (k % 4) as i64 }, "clip": false, "quiet": quiet,
            })
        })
        .collect();
    json!({
        "master": { "fader": -3.5, "mute": false, "meter": -10, "peak": -5.5, "clip": false },
        // как в уроках на сцене: три эффекта, возвраты второго и четвёртого ещё закрыты
        "fx": [
            { "index": 1, "preset": "Plate", "type": "реверб", "fader": -12.5, "mute": false, "meter": -30 },
            { "index": 2, "preset": "Large Hall", "type": "реверб", "fader": -200, "mute": true, "meter": -200 },
            { "index": 4, "preset": "", "type": "room", "fader": -200, "mute": true, "meter": -200 },
        ],
        "channels": channels,
    })
}

/// Панель канала `detail` с открытыми посылами на эффекты `fx`: номер и пресет.
pub fn with_sends(mut detail: Value, fx: &[(u32, &str)]) -> Value {
    let channel = detail["channel"].as_u64().unwrap_or(1);
    let mut sends = Vec::new();
    for (fx, name) in fx {
        for (part, value) in [("value", 0.6), ("mute", 0.0), ("post", 1.0)] {
            detail["raw"][format!("i.{}.fx.{}.{part}", channel - 1, fx - 1)] = json!(value);
        }
        sends.push(json!({ "fx": fx, "name": name, "db": -12.5, "on": true, "post": true }));
    }
    detail["units"]["sends"] = json!(sends);
    detail
}

/// Панель канала, как её присылает программа (числа выдуманы для теста).
pub fn channel_detail(channel: u32) -> Value {
    let p = format!("i.{}.", channel - 1);
    let mut raw = serde_json::Map::new();
    for (key, value) in [
        ("eq.bypass", 0.0),
        ("eq.hpf.freq", 0.2),
        ("eq.hpf.slope", 0.0),
        ("eq.lpf.freq", 1.0),
        ("eq.lpf.slope", 0.0),
        ("eq.b1.freq", 0.25),
        ("eq.b1.gain", 0.5),
        ("eq.b1.q", 0.55),
        ("eq.b2.freq", 0.5),
        ("eq.b2.gain", 0.5),
        ("eq.b2.q", 0.5),
        ("eq.b3.freq", 0.7),
        ("eq.b3.gain", 0.35),
        ("eq.b3.q", 0.5),
        ("eq.b4.freq", 0.85),
        ("eq.b4.gain", 0.5),
        ("eq.b4.q", 0.4),
        ("gate.bypass", 1.0),
        ("gate.enabled", 0.0),
        ("gate.thresh", 0.5),
        ("gate.depth", 0.5),
        ("gate.attack", 0.2),
        ("gate.hold", 0.3),
        ("gate.release", 0.3),
        ("dyn.bypass", 0.0),
        ("dyn.threshold", 0.75),
        ("dyn.ratio", 0.25),
        ("dyn.attack", 0.3),
        ("dyn.release", 0.4),
        ("dyn.outgain", 0.36),
        ("dyn.softknee", 0.0),
        ("deesser.enabled", 1.0),
        ("deesser.freq", 0.6),
        ("deesser.threshold", 0.5),
        ("deesser.ratio", 0.5),
        ("fx.0.value", 0.0),
        ("fx.0.mute", 0.0),
        ("fx.0.post", 1.0),
        ("pan", 0.5),
        ("invert", 0.0),
    ] {
        raw.insert(format!("{p}{key}"), json!(value));
    }
    json!({
        "type": "mixer-detail", "channel": channel, "name": "Голос", "raw": raw,
        "limits": { format!("{p}eq.hpf.freq"): [0, 0.5], format!("{p}eq.lpf.freq"): [0.5, 1], format!("{p}dyn.ratio"): [0.02, 1] },
        "units": {
            "eq": { "on": true, "hpf": 80, "hpfSlope": 12, "lpf": 0, "lpfSlope": 12, "bands": [
                { "hz": 120, "db": 0, "q": 1.37 }, { "hz": 1000, "db": 0, "q": 1 },
                { "hz": 4000, "db": -6, "q": 1 }, { "hz": 10000, "db": 0, "q": 0.62 } ] },
            "gate": { "on": false, "threshold": -42, "depth": -30, "attack": 2.6, "hold": 120, "release": 300 },
            "comp": { "on": true, "threshold": -18, "ratio": 4, "attack": 10, "release": 120, "out": 2, "soft": false },
            "deesser": { "on": true, "hz": 7000, "threshold": -30, "ratio": 2, "q": 0.2, "range": [2500, 14_000],
                         "reset": [0.7, 0.4, 0.25] },
            "sends": [ { "fx": 1, "name": "Plate", "db": null, "on": true, "post": true } ],
            "pan": 0, "invert": false,
        },
    })
}

/// Частоты полос графического EQ мастера: терции от 20 Гц до 20 кГц.
pub const GEQ_HZ: [f64; 31] = [
    20.0, 25.0, 31.5, 40.0, 50.0, 63.0, 80.0, 100.0, 125.0, 160.0, 200.0, 250.0, 315.0, 400.0, 500.0, 630.0,
    800.0, 1000.0, 1250.0, 1600.0, 2000.0, 2500.0, 3150.0, 4000.0, 5000.0, 6300.0, 8000.0, 10000.0, 12500.0,
    16000.0, 20000.0,
];

/// Панель мастера, как её присылает программа (числа выдуманы для теста): у левой стороны полоса
/// 1 кГц +6 дБ и HPF 40 Гц; у правой, если стороны врозь, — полоса 63 Гц −6 дБ и свой компрессор.
pub fn master_detail(linked: bool) -> Value {
    let mut raw = serde_json::Map::new();
    let mut put = |key: String, value: f64| {
        raw.insert(key, json!(value));
    };
    put("m.eq.bypass".into(), 0.0);
    put("m.eq.linked".into(), if linked { 1.0 } else { 0.0 });
    put("m.dyn.bypass".into(), 0.0);
    put("m.dyn.linked".into(), if linked { 1.0 } else { 0.0 });
    let mut sides = Vec::new();
    for s in ["l", "r"] {
        let right = s == "r" && !linked;
        put(format!("m.eq.hpf.{s}"), if right { 0.0 } else { 0.1 });
        put(format!("m.eq.lpf.{s}"), 1.0);
        let mut bands = Vec::new();
        for (k, hz) in GEQ_HZ.iter().enumerate() {
            let db = match (right, k) {
                (false, 17) => 6.0,
                (true, 5) => -6.0,
                _ => 0.0,
            };
            put(format!("m.eq.peak.{s}.{k}"), (db + 15.0) / 30.0);
            bands.push(json!({ "hz": hz, "db": db }));
        }
        for (key, value) in [
            ("threshold", 0.8),
            ("ratio", 0.25),
            ("attack", 0.3),
            ("release", 0.4),
            ("outgain", 0.36),
            ("softknee", 0.0),
        ] {
            put(
                format!("m.dyn.{s}.{key}"),
                if right { value / 2.0 } else { value },
            );
        }
        sides.push(json!({ "hpf": if right { 0 } else { 40 }, "lpf": 0, "bands": bands }));
    }
    let comp = |right: bool| {
        json!({ "on": true, "threshold": if right { -12 } else { -6 }, "ratio": if right { 2 } else { 4 },
                "attack": 10, "release": 100, "out": 0, "soft": false })
    };
    json!({
        "type": "mixer-detail", "master": true, "name": "MASTER", "raw": raw,
        "limits": { "m.eq.hpf.l": [0, 0.33], "m.eq.hpf.r": [0, 0.33], "m.eq.lpf.l": [0.33, 1], "m.eq.lpf.r": [0.33, 1] },
        "units": {
            "eq": { "on": true, "linked": linked, "q": 3.15, "range": 15, "sides": sides },
            "comp": { "on": true, "linked": linked, "sides": [comp(false), comp(!linked)] },
        },
    })
}

/// Панель эффекта FX `fx`, как её присылает программа (имена пресетов и числа выдуманы для
/// теста): реверберация или, если `delay`, дилей с темпом и долями такта.
pub fn fx_detail(fx: u32, delay: bool) -> Value {
    let p = format!("f.{}.", fx - 1);
    let knob = |part: &str, label: &str, text: &str, reset: f64| json!({ "part": part, "label": label, "text": text, "hint": format!("Ручка «{label}»."), "reset": reset });
    let raw = |pars: [f64; 6]| {
        let mut raw = serde_json::Map::new();
        for (i, v) in pars.iter().enumerate() {
            raw.insert(format!("{p}par{}", i + 1), json!(v));
        }
        raw.insert(format!("{p}bpm"), json!(120));
        raw
    };
    let kinds = json!([{ "kind": 0, "name": "реверб" }, { "kind": 1, "name": "дилей" }]);
    if delay {
        // долей столько же, сколько присылает программа
        let ratios: Vec<Value> = [
            "4/1", "2/1", "1/1", "3/4", "1/2", "3/8", "1/3", "1/4", "1/8", "1/16", "1/32",
        ]
        .iter()
        .map(|r| json!({ "name": r, "on": *r == "1/1" }))
        .collect();
        return json!({
            "type": "mixer-detail", "fx": fx, "kind": 1, "kindName": "дилей", "kinds": kinds,
            "preset": "Шлепок", "changed": true, "presets": ["Шлепок", "Эхо"],
            "raw": raw([0.0, 0.5, 0.3, 1.0, 0.0, 0.0]),
            "knobs": [knob("par1", "время", "доля такта", 0.0), knob("par3", "обратная связь", "30 %", 0.3),
                      knob("par4", "LPF", "22 кГц", 1.0)],
            "effect": { "kind": "echo", "seconds": 0.5, "feedback": 0.3, "lowpass": 22050 },
            "tempo": { "bpm": 120, "beat": "500 мс", "div": true, "ratio": "1/1", "time": "500 мс", "ratios": ratios },
            "note": "Дилей: повторы через время или долю такта.", "heard": true,
        });
    }
    json!({
        "type": "mixer-detail", "fx": fx, "kind": 0, "kindName": "реверб", "kinds": kinds,
        "preset": "Зал", "changed": false, "presets": ["Зал", "Комната", "Собор"],
        "raw": raw([0.6, 0.4, 0.75, 1.0, 0.0, 0.0]),
        "knobs": [knob("par1", "время", "2,20 с", 0.5), knob("par2", "верха", "40 %", 0.4),
                  knob("par3", "басы", "75 %", 0.5), knob("par4", "LPF", "18 кГц", 1.0),
                  knob("par5", "HPF", "20 Гц", 0.0), knob("par6", "предзадержка", "0,0 мс", 0.0)],
        "effect": { "kind": "hall", "decay": 2.2, "bass": 3, "highDecay": 0.6, "lowpass": 18000,
                    "highpass": 20, "predelay": 0 },
        "tempo": null, "note": "Реверб: время спада, верха и басы хвоста.", "heard": true,
    })
}

/// Панель хоруса на FX `fx`, как её присылает программа (числа выдуманы для теста).
pub fn chorus_detail(fx: u32) -> Value {
    let p = format!("f.{}.", fx - 1);
    let knob = |part: &str, label: &str, text: &str, reset: f64| json!({ "part": part, "label": label, "text": text, "hint": format!("Ручка «{label}»."), "reset": reset });
    let mut raw = serde_json::Map::new();
    for (i, v) in [0.6, 0.65, 0.8, 0.0, 0.0, 0.0].iter().enumerate() {
        raw.insert(format!("{p}par{}", i + 1), json!(v));
    }
    raw.insert(format!("{p}bpm"), json!(120));
    json!({
        "type": "mixer-detail", "fx": fx, "kind": 2, "kindName": "хорус",
        "kinds": [{ "kind": 0, "name": "реверб" }, { "kind": 1, "name": "дилей" }, { "kind": 2, "name": "хорус" }],
        "preset": "Хор", "changed": false, "presets": ["Хор", "Флэнжер"], "raw": raw,
        "knobs": [knob("par1", "детюн", "20 цент.", 0.6), knob("par2", "плотность", "65 %", 0.5),
                  knob("par3", "LPF", "9,9 кГц", 1.0)],
        "effect": { "kind": "chorus", "detune": 20, "density": 0.65, "lowpass": 5400 },
        "tempo": null, "note": "Хорус: два голоса рядом со звуком.", "heard": true,
    })
}

/// Сводка закончившегося урока, как её отдаёт программа (`/api/report/summary`): уровни по метрам и
/// пульт в конце урока. Числа выдуманы; −∞ в JSON — `null`.
pub fn report_summary() -> Value {
    json!({
        "student": "Аня", "lesson": "probe-1", "title": "Пробный урок: громкость и баланс", "mode": "practice",
        "completed": false, "changes": 14,
        "counts": { "ok": 2, "fail": 1, "warn": 1, "skipped": 1, "total": 5 },
        "stand": {
            "channels": [
                { "index": 1, "name": "Голос", "fader": -6, "mute": false, "hpf": 80, "gain": 3, "changes": 4 },
                { "index": 2, "name": "Музыка", "fader": null, "mute": true, "hpf": 0, "gain": 0, "changes": 2 },
                { "index": 3, "name": "Бас", "fader": 0, "mute": false, "hpf": 40, "gain": null, "changes": 0 },
            ],
            "fx": [{ "index": 1, "preset": "Plate", "fader": -12.5, "mute": false, "changes": 1 }],
            "master": { "fader": -3.5, "changes": 7 },
            "levels": {
                "channels": [
                    { "name": "1 Голос", "peak": -9, "avg": -18, "clips": 0, "signal": true },
                    { "name": "2 Музыка", "peak": null, "avg": null, "clips": 0, "signal": false },
                    { "name": "3 Бас", "peak": 0.4, "avg": -12, "clips": 2, "signal": true },
                ],
                "master": { "name": "мастер", "peak": -4, "avg": -34, "clips": 0, "signal": true },
            },
        },
        "checks": [],
    })
}

/// Проверка шага.
pub fn check(id: &str, step: &str, status: &str, message: &str) -> Value {
    json!({
        "id": id, "stepId": step, "type": "fader", "severity": "hard", "message": message,
        "target": "−10…−4 дБ", "status": status, "value": "−6,5 дБ", "detail": "",
    })
}

/// Ход урока: идёт второй шаг. У первого шага проверки пройдены, у второго одна не прошла (с
/// теорией), вторая ещё проверяется и мягкая.
pub fn session(status: &str, active: i64, pos: f64) -> Value {
    let mut failed = check("c3", "balance", "fail", "Музыка не громче голоса");
    failed["theory"] = json!("баланс.md");
    let mut soft = check("c4", "balance", "watching", "Бас не гудит");
    soft["severity"] = json!("soft");
    json!({
        "student": "Аня", "lessonId": "probe-1", "lessonTitle": "Пробный урок: громкость и баланс",
        "mode": "practice", "status": status, "pos": pos, "playing": false, "everPlayed": true,
        "atEnd": false, "startApplied": true, "duration": 180, "activeStep": active,
        "steps": [
            { "id": "voice", "title": "Голос над музыкой", "text": "Подними фейдер голоса так, чтобы слова \
               были понятны.\n\nМузыку пока **не трогай**.", "from": 0, "to": 40, "attempt": 1 },
            { "id": "balance", "title": "Баланс", "text": "Сведи музыку под голос: голос впереди, музыка \
               вокруг.", "from": 40, "to": 90, "attempt": 2 },
            { "id": "space", "title": "Пространство", "text": "Добавь голосу немного реверберации.",
              "from": 100, "to": 150, "attempt": 1 },
        ],
        "checks": [
            check("c1", "voice", "ok", "Голос слышен"),
            check("c2", "voice", "ok", "Нет перегруза"),
            failed,
            soft,
            check("c5", "space", "pending", "Реверберация на голосе"),
        ],
        "reportFile": "C:\\ProgramData\\MixPilot\\students\\Аня\\2026-12-03 probe-1.html",
    })
}

/// Вход через MChat, как его шлёт программа: `active` — кто вошёл (id, имя), `profiles` — кто
/// входил на этом компьютере, `link` — вход по коду.
pub fn account(active: Option<(&str, &str)>, profiles: Value, link: Value) -> Value {
    json!({
        "required": true, "enabled": true, "site": "mchat-ai.com",
        "active": active.map(|(id, name)| json!({
            "userId": id, "displayName": name, "username": "anya", "identity": "remembered"
        })),
        "profiles": profiles,
        "link": link,
        "courses": active.map(|_| json!({ "rev": 1, "checking": false, "known": true })),
    })
}

/// Вход по коду никто не просил.
pub fn idle_link() -> Value {
    json!({ "phase": "idle", "code": null, "url": null, "manualUrl": null, "expiresAt": null, "note": null })
}

/// Двое уже входили на этом компьютере: Аня (подключена) и Боря (компьютер от него отключили).
pub fn two_profiles() -> Value {
    json!([
        { "userId": "u-1", "displayName": "Аня Смирнова", "username": "anya", "linked": true,
          "lastUsedAt": "2026-12-05T10:00:00Z" },
        { "userId": "u-2", "displayName": "Боря", "username": null, "linked": false,
          "lastUsedAt": "2026-12-01T10:00:00Z" },
    ])
}

/// Журнал работы уходит в MChat; `seen` — предупреждение уже закрыли.
pub fn journal(on: bool, seen: bool) -> Value {
    json!({ "enabled": true, "on": on, "source": "default", "noticeSeen": seen, "sending": false,
            "lastSentAt": "2026-12-06T09:30:00Z", "sent": 4, "error": null })
}

/// Состояние программы дома со входом через MChat.
pub fn signed_status(active: Option<(&str, &str)>) -> Value {
    status_with(json!({
        "version": "0.10.2",
        "account": account(active, two_profiles(), idle_link()),
        "journal": journal(true, true),
        "outbox": { "enabled": true, "pending": 0, "waiting": 0, "failed": 0, "sending": false,
                    "lastSentAt": null, "error": null, "retryAt": null },
    }))
}

/// Задания из курсов, как их отдаёт программа: курс звукооператора с тремя заданиями, одного урока
/// в этой версии программы нет, и урок звукоредактора — он в MixPilot Studio.
pub fn courses_reply() -> Event {
    Event::Courses(Ok(serde_json::from_value(json!({
        "userId": "u-1", "at": 1765000000000.0_f64,
        "list": [{
            "id": "c1", "title": "Звукооператор с нуля", "url": "https://mchat-ai.com/courses/c1",
            "completed": false, "progress": { "done": 3, "total": 12, "percent": 25 },
            "practice": [
                { "lesson": "probe-1", "title": "Громкость", "course": "operator", "state": "passed",
                  "passedAt": "2026-12-05T12:00:00Z",
                  "courseLesson": { "id": "l1", "title": "Громкость и баланс", "url": "https://mchat-ai.com/l/1" } },
                { "lesson": "probe-2", "title": null, "course": "operator", "state": "open", "passedAt": null,
                  "courseLesson": { "id": "l2", "title": "Реверберация", "url": null } },
                { "lesson": "edit-1", "title": "Монтаж", "course": "editor", "state": "locked", "passedAt": null,
                  "courseLesson": { "id": "l3", "title": "Монтаж голоса", "url": null } },
                { "lesson": "old-9", "title": "Старый урок", "course": "operator", "state": "open", "passedAt": null,
                  "courseLesson": { "id": "l9", "title": "Архив", "url": null } },
            ],
        }],
    }))
    .unwrap()))
}

/// Урок на сцене, каких много среди настоящих: 13 каналов и семь шагов. Сам урок, имена каналов
/// и тексты проверок придуманы для тестов.
pub fn stage_lesson() -> Value {
    json!({
        "id": "stage-1", "title": STAGE_TITLE, "description": "", "duration": 292,
        "home": true, "video": { "position": 0, "soffs": 0, "url": "/media/stage-1/video" },
        "steps": STAGE_STEPS.iter().map(|(id, title, from, to)| json!({
            "id": id, "title": title, "text": "", "from": from, "to": to, "videoFrom": from,
        })).collect::<Vec<Value>>(),
        "markers": [],
    })
}

const STAGE_TITLE: &str = "Концерт хора: солисты и запасные микрофоны";

const STAGE_STEPS: [(&str, &str, f64, f64); 7] = [
    ("prep", "Настройка перед номером", 0.0, 82.0),
    ("intro", "Запев солистки", 82.0, 105.0),
    ("tutti", "Хор вступает", 105.0, 163.0),
    ("pause", "Тишина между частями", 163.0, 182.0),
    ("verse", "Вторая часть", 182.0, 221.0),
    ("finale", "Кода", 221.0, 276.0),
    ("end", "Поклон", 276.0, 292.0),
];

/// Проверка урока на сцене: шаг, вид, мягкая ли, итог, что проверялось, цель, что было, пояснение
/// и когда решилась.
type StageRow = (
    &'static str,
    &'static str,
    bool,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    String,
    f64,
);

/// Каналы, которые в уроке на сцене открыты: так программа перечисляет их в проверке.
pub const STAGE_OPEN: &str = "1 Оркестр L, 2 Оркестр R, 3 Барабаны, 4 Бас, 5 Гитара, 10 Хор L, 11 Хор R, \
                              12 Рояль L, 13 Рояль R, 6 Вокал 1, 7 Вокал 2";

/// Урок на сцене закончен: 25 проверок, из них 13 выполнены, 7 нет, 5 с замечанием. Пояснения — в
/// том виде, в каком их пишет программа, и у уроков на сцене они длинные: перечень каналов, что не
/// в норме сейчас и что к концу шага.
pub fn stage_session() -> Value {
    let spare = "не в норме: 8 Вокал 3 -11.6 дБ, 9 Вокал 4 -12.6 дБ";
    let no_hpf = "не в норме: 5 Гитара выкл, 10 Хор L выкл, 11 Хор R выкл, 6 Вокал 1 выкл, 7 Вокал 2 выкл, \
                  8 Вокал 3 выкл, 9 Вокал 4 выкл";
    #[rustfmt::skip]
    let rows: Vec<StageRow> = vec![
        ("prep", "param", false, "ok", "Оркестр, ритм-группа, хор, рояль и оба солиста открыты до начала",
         STAGE_OPEN, "все в норме", "в норме к концу шага".into(), 82.0),
        ("prep", "param", true, "ok", "Открытые каналы стоят в рабочей зоне фейдера (−20…+6 дБ)",
         STAGE_OPEN, "все в норме", "в норме к концу шага".into(), 82.0),
        ("prep", "param", false, "fail",
         "Запасные Вокал 3 и Вокал 4 закрыты до начала: MUTE или фейдер ниже −30 дБ",
         "группа «запас»", spare, format!("к концу шага {spare}"), 88.0),
        ("prep", "param", false, "fail", "Срез низа (HPF) от 80 Гц на гитаре, хоре и вокалах",
         "5 Гитара, 10 Хор L, 11 Хор R, 6 Вокал 1, 7 Вокал 2, 8 Вокал 3, 9 Вокал 4", no_hpf,
         format!("к концу шага {no_hpf}"), 88.0),
        ("prep", "param", false, "ok", "Мастер-фейдер стоит между −6 и +3 дБ",
         "мастер", "все в норме", "в норме к концу шага".into(), 82.0),
        ("intro", "reaction", false, "fail", "1:23 — запела солистка: Вокал 1 не ниже −10 дБ через 4 секунды",
         "6 Вокал 1", "-12.0 дБ", "не сделано за 4 с".into(), 88.0),
        ("intro", "relative", true, "warn", "Вокал 1 громче оркестра на 2–10 дБ",
         "6 Вокал 1 − группа «оркестр»", "разница +9.1 дБ", "в норме 43% времени".into(), 105.0),
        ("intro", "param", true, "warn", "Запасные микрофоны по-прежнему закрыты",
         "группа «запас»", spare, "в норме 0% времени".into(), 105.0),
        ("intro", "input", true, "warn",
         "Входы без перегруза и не слишком тихие: в среднем не ниже −36 дБFS на каждом канале",
         "все каналы урока", "6 Вокал 1: перегруз ×5; 10 Хор L: перегруз ×4", String::new(), 105.0),
        ("tutti", "reaction", false, "fail", "2:01 — вступил второй солист: Вокал 2 не ниже −10 дБ",
         "7 Вокал 2", "-14.2 дБ", "не сделано за 4 с".into(), 125.0),
        ("tutti", "relative", true, "ok", "Оба солиста на 0–10 дБ громче оркестра",
         "группа «солисты» − группа «оркестр»", "разница +3.4 дБ", "в норме 92% времени".into(), 163.0),
        ("tutti", "forbidden", false, "ok", "Пока поют, MUTE не нажимаем",
         "все каналы урока", "", "не трогали".into(), 163.0),
        ("pause", "forbidden", true, "ok", "В тишине оркестр, рояль и мастер остаются на месте",
         "1 Оркестр L, 2 Оркестр R, 12 Рояль L, 13 Рояль R, мастер", "", "не трогали".into(), 182.0),
        ("pause", "forbidden", false, "ok", "В тишине MUTE не нажимаем",
         "все каналы урока", "", "не трогали".into(), 182.0),
        ("verse", "reaction", false, "fail", "3:07 — Вокал 2 снова не ниже −10 дБ",
         "7 Вокал 2", "-14.2 дБ", "не сделано за 4 с".into(), 191.0),
        ("verse", "reaction", false, "ok", "3:13 — Вокал 1 снова не ниже −10 дБ",
         "6 Вокал 1", "-1.1 дБ", String::new(), 193.0),
        // та же проверка, что в шаге «Хор вступает»: в уроках проверки повторяются
        ("verse", "relative", true, "ok", "Оба солиста на 0–10 дБ громче оркестра",
         "группа «солисты» − группа «оркестр»", "разница +4.0 дБ", "в норме 88% времени".into(), 221.0),
        ("finale", "reaction", false, "fail", "3:55 — оба солиста не ниже −10 дБ к началу коды",
         "группа «солисты»", "-14.2 дБ, -1.1 дБ", "не сделано за 5 с".into(), 240.0),
        ("finale", "param", true, "warn", "Запасные микрофоны закрыты до конца номера",
         "группа «запас»", spare, "в норме 0% времени".into(), 276.0),
        ("finale", "forbidden", false, "ok", "В коде MUTE не нажимаем",
         STAGE_OPEN, "", "не трогали".into(), 276.0),
        ("finale", "param", false, "ok", "К последней ноте мастер между −6 и +3 дБ",
         "мастер", "все в норме", "в норме к концу шага".into(), 276.0),
        ("finale", "input", false, "ok", "На мастере нет перегруза",
         "мастер", "перегрузов нет", String::new(), 276.0),
        ("end", "reaction", false, "fail", "Номер кончился: Вокал 1 и Вокал 2 закрыты за 8 секунд",
         "группа «солисты»", "-14.2 дБ, -1.1 дБ", "не сделано за 8 с".into(), 284.0),
        ("end", "param", false, "ok", "Ведущий говорит в микрофон хора: Хор L открыт",
         "10 Хор L", "все в норме", "в норме 100% времени".into(), 292.0),
        ("end", "reaction", true, "warn", "Гитара и ритм-группа убраны после номера",
         "3 Барабаны, 4 Бас, 5 Гитара", "-3.0 дБ, -3.0 дБ, -3.0 дБ", "не сделано за 10 с".into(), 286.0),
    ];
    let checks: Vec<Value> = rows
        .into_iter()
        .enumerate()
        .map(
            |(n, (step, kind, soft, status, message, target, value, detail, decided))| {
                json!({
                    "id": format!("s{}", n + 1), "stepId": step, "type": kind,
                    "severity": if soft { "soft" } else { "hard" }, "message": message, "target": target,
                    "status": status, "value": value, "detail": detail, "decidedAt": decided,
                    "reaction": if kind == "reaction" && status == "ok" { json!(0.6) } else { Value::Null },
                    "theory": if status == "ok" { Value::Null } else { json!("теория.md") },
                })
            },
        )
        .collect();
    json!({
        "student": "Аня Смирнова", "lessonId": "stage-1", "lessonTitle": STAGE_TITLE,
        "mode": "practice", "status": "finished", "pos": 292.0, "playing": false, "everPlayed": true,
        "atEnd": true, "startApplied": true, "duration": 292, "activeStep": -1,
        "steps": STAGE_STEPS.iter().map(|(id, title, from, to)| json!({
            "id": id, "title": title, "text": "", "from": from, "to": to, "attempt": 1,
        })).collect::<Vec<Value>>(),
        "checks": checks,
        "reportFile": "C:\\ProgramData\\MixPilot\\students\\Аня Смирнова\\2026-12-17T23-47_stage-1_practice.html",
    })
}

/// Урок на сцене идёт: шаг `active`, позиция `pos`. Прошлые шаги решены, следующие ещё ждут, а у
/// нынешнего часть проверок не в норме, часть ещё идёт.
pub fn stage_running(active: usize, pos: f64) -> Value {
    let mut session = stage_session();
    session["status"] = json!("running");
    session["pos"] = json!(pos);
    session["atEnd"] = json!(false);
    session["activeStep"] = json!(active);
    session["reportFile"] = Value::Null;
    session["steps"][active]["text"] = json!(
        "Открой всех, кто звучит с первой ноты: **оркестр**, ритм-группу, хор, рояль и обоих солистов. \
         Запасные микрофоны закрой: MUTE или фейдер до низа.\n\nСрежь низ на гитаре, хоре и вокалах и \
         поставь мастер около нуля."
    );
    let id = |k: usize| STAGE_STEPS[k].0;
    let past: Vec<&str> = (0..active).map(id).collect();
    for check in session["checks"].as_array_mut().unwrap() {
        let step = check["stepId"].as_str().unwrap().to_string();
        if past.contains(&step.as_str()) {
            continue;
        }
        check["decidedAt"] = Value::Null;
        check["reaction"] = Value::Null;
        if step != id(active) {
            check["status"] = json!("pending");
            check["value"] = json!("");
            check["detail"] = json!("");
        } else if check["status"] == "ok" {
            check["status"] = json!("watching");
        }
    }
    session
}

/// Состояние программы дома, когда интерфейс Ui24R раздаётся на порту 3001 и его открыли на
/// `clients` экранах.
pub fn ui24_status(lesson: &str, clients: u32) -> Value {
    status_with(json!({
        "lesson": lesson, "session": "running", "mixerSetDb": true, "mixerDetail": true,
        "ui24": { "port": 3001, "ready": true, "clients": clients },
    }))
}

/// Окно размером `size` при масштабе `scale`, в котором урок на сцене только что закончился.
pub fn stage_finished(size: Vec2, scale: f32) -> Test {
    let mut test = window_sized(None, size, scale);
    test.hello(
        status_with(json!({ "lesson": "stage-1", "session": "finished" })),
        stage_lesson(),
        stage_session(),
    );
    test
}
