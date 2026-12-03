//! Общие заготовки тестов окна ученика: программа MixPilot, роль которой играет сам тест, и
//! сообщения, какие она присылает. Урок в них пробный, придуманный для тестов.
#![allow(dead_code)]

use egui::{Pos2, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use mixpilot_student::app::StudentApp;
use mixpilot_student::link::{Event, Request, Server, VideoOpener};
use mixpilot_student::model::ServerMessage;
use mixpilot_video::{Frame, Source};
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

/// Окно размером с экран ноутбука. `prefs` — где окно помнит имя ученика.
pub fn window(prefs: Option<PathBuf>) -> Test {
    window_sized(prefs, Vec2::new(1280.0, 800.0), 1.0)
}

pub fn window_sized(prefs: Option<PathBuf>, size: Vec2, scale: f32) -> Test {
    let wire: Rc<RefCell<Wire>> = Rc::default();
    let opened: Rc<RefCell<Vec<String>>> = Rc::default();
    let (to_app, seen) = (wire.clone(), opened.clone());
    let mut window = Harness::builder()
        .with_size(size)
        .with_pixels_per_point(scale)
        .build_eframe(move |cc| {
            let mut app = StudentApp::new(&cc.egui_ctx, Box::new(Fake(to_app)), prefs);
            app.set_opener(Box::new(move |url| seen.borrow_mut().push(url.to_string())));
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
            "mirror": null, "project": null, "pos": 0, "play": false,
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

    pub fn click(&mut self, label: &str) {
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

/// Состояние программы дома: пульт виртуальный, звук считает своя программа.
pub fn home_status() -> Value {
    json!({
        "mock": false, "mode": "home", "modes": ["stand", "home", "editor"], "home": true,
        "editor": false, "mixer": true, "player": true, "playing": false, "pos": 0,
        "homeSound": "native", "editorApp": "reaper",
        "audio": { "ready": true, "device": "Динамики (Realtek)", "version": "0.1.0-beta.3", "problem": null },
        "lesson": null, "session": null, "version": "0.9.0", "port": 3000,
    })
}

/// То же состояние с изменениями.
pub fn status_with(changes: Value) -> Value {
    let mut status = home_status();
    for (key, value) in changes.as_object().unwrap() {
        status[key] = value.clone();
    }
    status
}

/// Список уроков, как его отдаёт программа: два урока звукооператора, урок с ошибкой и урок
/// курса «Звукоредактор», которого окно не показывает.
pub fn lessons() -> Value {
    json!([
        { "id": "probe-1", "title": "Пробный урок: громкость и баланс", "dir": "probe-1", "kind": "operator" },
        { "id": "probe-2", "title": "Пробный урок: реверберация", "dir": "probe-2", "kind": "operator" },
        { "id": "broken", "title": "Урок с ошибкой", "dir": "broken", "kind": "operator",
          "error": "шаг 2, проверка 1: нет поля target" },
        { "id": "edit-1", "title": "Монтаж", "dir": "edit-1", "kind": "editor" },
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
              "hpf": 80, "pan": 0.5, "gain": 0, "gainKind": "reaper", "source": "usb.1", "meter": -20,
              "post": -18, "pre": -14, "peak": -9, "clip": false, "quiet": false, "gr": 0 },
            { "index": 2, "name": "Музыка", "mixerName": "Mus", "fader": -200, "mute": true, "gain": 0,
              "gainKind": "reaper", "source": "usb.2", "meter": -200, "pre": -30, "peak": -24, "clip": false },
            { "index": 3, "name": "Бас", "mixerName": "Bass", "fader": 0, "mute": false, "gain": null,
              "gainKind": null, "source": "usb.3", "meter": -8, "pre": -2, "peak": -0.5, "clip": true },
        ],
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
