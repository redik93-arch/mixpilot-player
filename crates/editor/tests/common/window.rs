//! Окно редактора в тестах. Настоящего окна нет: кадры считаются в памяти, а щелчки и клавиши
//! приходят в них так же, как пришли бы от мыши и клавиатуры. Видеокарта этому не нужна.

use super::{deaf_player, harness_theme, scratch, test_theme, tone, Card, RATE};
use egui::{Key, Modifiers, PointerButton, Pos2, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use mixpilot_editor::app::EditorApp;
use mixpilot_editor::dialogs::{Folders, Scripted};
use mixpilot_editor::lesson::{prepare, Clock, LessonOptions, LessonRun, MOCK_ENV};
use mixpilot_editor::probe;
use mixpilot_editor_audio::Player;
use mixpilot_editor_lesson::session::Regime;
use mixpilot_editor_lesson::stamp::Civil;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub type Window = Harness<'static, EditorApp>;
pub type Asked = Rc<RefCell<Vec<String>>>;

// Щелчки и клавиши одинаковы в любом окне — и у редактора, и у Studio вокруг него, — поэтому
// помощники ниже берут `Harness` с любым содержимым.

pub const CTRL: Modifiers = Modifiers::COMMAND;

/// Окно редактора и список того, что оно спросило у окон выбора файла. `answers` — что в этих
/// окнах «выбрали», по порядку; когда ответы кончились, в окне «нажали „Отмена“».
pub fn window(answers: Vec<PathBuf>) -> (Window, Asked) {
    build(answers, None)
}

/// Такое же окно, но кадры в нём идут 60 раз в секунду, как на настоящем экране (в обычном
/// окне тестов между кадрами проходит четверть секунды). Нужно там, где важно время между
/// событиями: два щелчка подряд становятся двойным, только если между ними меньше трети секунды.
pub fn live_window(answers: Vec<PathBuf>) -> (Window, Asked) {
    build(answers, Some(1.0 / 60.0))
}

fn build(answers: Vec<PathBuf>, frame_secs: Option<f32>) -> (Window, Asked) {
    let dialogs = Scripted::new(answers);
    let asked = dialogs.asked.clone();
    let mut builder = Harness::builder()
        .with_size(Vec2::new(1280.0, 760.0))
        .with_theme(harness_theme());
    if let Some(secs) = frame_secs {
        builder = builder.with_step_dt(secs);
    }
    let mut harness = builder.build_eframe(|cc| {
        let mut app = EditorApp::new(&cc.egui_ctx, deaf_player(), Box::new(dialogs));
        app.set_theme(test_theme(), &cc.egui_ctx);
        app
    });
    harness.run_steps(2);
    (harness, asked)
}

/// Окно редактора, звук из которого забирает карта теста: индикаторы уровня в нём живут, пока
/// тест «играет» звук картой. `scale` — плотность точек экрана.
pub fn window_with_card(scale: f32) -> (Window, Card) {
    let (player, callback) = Player::new(RATE);
    let harness = window_playing(player, Vec2::new(1280.0, 760.0), scale);
    (harness, Card { callback, peak: 0.0 })
}

/// Окно редактора размером `size` точек, звук которого играет `player`.
pub fn window_playing(player: Player, size: Vec2, scale: f32) -> Window {
    let mut harness = Harness::builder()
        .with_size(size)
        .with_pixels_per_point(scale)
        .with_theme(harness_theme())
        .build_eframe(|cc| {
            let mut app = EditorApp::new(&cc.egui_ctx, player, Box::new(Scripted::default()));
            app.set_theme(test_theme(), &cc.egui_ctx);
            app
        });
    harness.run_steps(2);
    harness
}

/// Начало занятий в тестах: 28 ноября 2026 года, 12:05:00 по Гринвичу; на часах ученика 19:05.
pub const LESSON_START_MS: i64 = 1_795_867_500_000;

/// Окно с пробным уроком.
pub struct LessonWindow {
    pub harness: Window,
    /// Папка теста: в ней урок (`lessons`) и работы учеников (`students`).
    pub dir: PathBuf,
    pub lesson_dir: PathBuf,
    /// Часы занятия: идут, только когда их двигает тест.
    pub now: Rc<Cell<i64>>,
    /// Что окно просило открыть в системе: отчёт, папку ученика.
    pub opened: Rc<RefCell<Vec<PathBuf>>>,
    /// В каких папках открылись бы окна выбора файла.
    pub folders: Rc<RefCell<Folders>>,
}

/// Окно редактора с пробным уроком в пробном режиме. `regime` — режим, названный при запуске;
/// без него режим выбирают на первом экране. `data` — папка данных MixPilot, если она нужна.
pub fn lesson_window(name: &str, regime: Option<Regime>, size: Vec2, scale: f32) -> LessonWindow {
    let dir = scratch(name);
    let lesson_dir = probe::write(&dir.join("lessons")).unwrap();
    lesson_window_in(&dir, &lesson_dir, regime, None, size, scale)
}

pub fn lesson_window_in(
    dir: &Path,
    lesson_dir: &Path,
    regime: Option<Regime>,
    data: Option<PathBuf>,
    size: Vec2,
    scale: f32,
) -> LessonWindow {
    let options = LessonOptions {
        lesson: lesson_dir.to_path_buf(),
        students: Some(dir.join("students")),
        regime,
        student: Some("Иван Петров".into()),
        data,
    };
    let mock = |name: &str| (name == MOCK_ENV).then(|| "1".to_string());
    let setup = prepare(&options, &mock, None, "0.0.0-test").unwrap();
    let now = Rc::new(Cell::new(LESSON_START_MS));
    let (universal, local) = (now.clone(), now.clone());
    let clock = Clock {
        now_ms: Box::new(move || universal.get()),
        local: Box::new(move || Civil::from_unix_ms(local.get() + 7 * 3_600_000)),
    };
    let opened: Rc<RefCell<Vec<PathBuf>>> = Rc::default();
    let seen = opened.clone();
    let dialogs = Scripted::default();
    let folders = dialogs.folders.clone();
    let mut harness = Harness::builder()
        .with_size(size)
        .with_pixels_per_point(scale)
        .with_theme(harness_theme())
        .build_eframe(|cc| {
            let mut app = EditorApp::new(&cc.egui_ctx, deaf_player(), Box::new(dialogs));
            app.set_theme(test_theme(), &cc.egui_ctx);
            let wake = cc.egui_ctx.clone();
            app.set_lesson(LessonRun::new(
                setup,
                clock,
                Arc::new(move || wake.request_repaint()),
            ));
            app.set_opener(Box::new(move |path| seen.borrow_mut().push(path.to_path_buf())));
            app
        });
    harness.run_steps(2);
    LessonWindow {
        harness,
        dir: dir.to_path_buf(),
        lesson_dir: lesson_dir.to_path_buf(),
        now,
        opened,
        folders,
    }
}

/// Дать окну дорисоваться и дождаться всего, чего ждёт урок: готового файла и измерений.
pub fn settle_lesson(harness: &mut Window) {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        harness.run_steps(2);
        let app = harness.state();
        let lesson = app.lesson().expect("в окне идёт урок");
        if !app.editor.busy() && !lesson.busy() && lesson.awaiting().is_none() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "урок не дождался готового файла за минуту"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    harness.run_steps(2);
}

/// Окно с одной записью на ленте длиной `seconds`.
pub fn window_with_recording(name: &str, seconds: f64, answers: Vec<PathBuf>) -> (Window, Asked) {
    let (mut harness, asked) = window(answers);
    add_recording(&mut harness, name, seconds);
    (harness, asked)
}

/// Положить на ленту запись длиной `seconds`; `name` — папка теста, где она будет лежать.
pub fn add_recording(harness: &mut Window, name: &str, seconds: f64) {
    let dir = scratch(name);
    let wav = dir.join("запись.wav");
    tone(&wav, RATE, 2, seconds);
    assert_eq!(harness.state_mut().editor.import_files(&[wav]), 1);
    settle(harness);
}

/// Дать окну дорисоваться: пока строится волна, оно перерисовывается само.
pub fn settle(harness: &mut Window) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        harness.run_steps(2);
        if !harness.state().editor.busy() {
            break;
        }
        assert!(Instant::now() < deadline, "окно не успокоилось за 30 секунд");
        std::thread::sleep(Duration::from_millis(2));
    }
    harness.run_steps(2);
}

/// Щёлкнуть по кнопке с надписью `label`. Кнопку, которую панель урока прокрутила из виду,
/// сначала прокручивают к себе, как сделал бы человек: прокрутка доходит до места на третьем кадре.
pub fn click<S>(harness: &mut Harness<'_, S>, label: &str) {
    harness.get_by_label(label).scroll_to_me();
    harness.run_steps(3);
    harness.get_by_label(label).click();
    harness.run_steps(3);
}

pub fn key<S>(harness: &mut Harness<'_, S>, modifiers: Modifiers, key: Key) {
    harness.key_press_modifiers(modifiers, key);
    harness.run_steps(2);
}

/// Нажать и отпустить левую кнопку мыши в точке окна.
pub fn press<S>(harness: &mut Harness<'_, S>, pos: Pos2, modifiers: Modifiers) {
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers,
    };
    harness.event(egui::Event::PointerMoved(pos));
    harness.event(egui::Event::ModifiersChanged(modifiers));
    harness.event(button(true));
    harness.event(button(false));
    harness.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    harness.run_steps(2);
}

/// Нажать и отпустить правую кнопку мыши в точке окна.
pub fn right_click<S>(harness: &mut Harness<'_, S>, pos: Pos2) {
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: PointerButton::Secondary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    harness.event(egui::Event::PointerMoved(pos));
    harness.event(button(true));
    harness.event(button(false));
    harness.run_steps(3);
}

/// Одно событие и кадр, в котором окно его увидело.
pub fn send<S>(harness: &mut Harness<'_, S>, event: egui::Event) {
    harness.event(event);
    harness.step();
}

pub fn button(pos: Pos2, pressed: bool, modifiers: Modifiers) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers,
    }
}

pub fn down<S>(harness: &mut Harness<'_, S>, pos: Pos2, modifiers: Modifiers) {
    send(harness, egui::Event::PointerMoved(pos));
    send(harness, egui::Event::ModifiersChanged(modifiers));
    send(harness, button(pos, true, modifiers));
}

pub fn move_to<S>(harness: &mut Harness<'_, S>, pos: Pos2) {
    send(harness, egui::Event::PointerMoved(pos));
}

pub fn up<S>(harness: &mut Harness<'_, S>, pos: Pos2) {
    send(harness, button(pos, false, Modifiers::NONE));
    send(harness, egui::Event::ModifiersChanged(Modifiers::NONE));
    harness.step();
}

/// Двойной щелчок левой кнопкой в точке окна: два нажатия подряд, каждое событие в своём кадре.
/// Двойным он выходит только в окне с настоящим временем между кадрами (`live_window`).
pub fn double_click<S>(harness: &mut Harness<'_, S>, pos: Pos2) {
    // полсекунды покоя: иначе недавний щелчок сложился бы с этими двумя в тройной
    harness.run_steps(30);
    send(harness, egui::Event::PointerMoved(pos));
    for _ in 0..2 {
        send(harness, button(pos, true, Modifiers::NONE));
        send(harness, button(pos, false, Modifiers::NONE));
    }
    harness.run_steps(2);
}

/// Клавиша с буквой, как их присылает настоящая клавиатура: нажатие и буква приходят в одном
/// кадре. У клавиши без буквы (Delete, Home) `text` пустой.
pub fn stroke<S>(harness: &mut Harness<'_, S>, modifiers: Modifiers, key: Key, text: &str) {
    hold(harness, modifiers, key, text, 0);
    release(harness, key);
}

/// Нажать клавишу и держать её: за нажатием приходит `repeats` повторов, как их шлёт клавиатура,
/// пока клавишу не отпустили. Отпускает её `release`.
pub fn hold<S>(harness: &mut Harness<'_, S>, modifiers: Modifiers, key: Key, text: &str, repeats: usize) {
    send(harness, egui::Event::ModifiersChanged(modifiers));
    for _ in 0..=repeats {
        harness.input_mut().events.push(egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            // повтор это или первое нажатие, egui решает сам: по тому, отпускали ли клавишу
            repeat: false,
            modifiers,
        });
        if !text.is_empty() {
            harness
                .input_mut()
                .events
                .push(egui::Event::Text(text.to_string()));
        }
        harness.step();
    }
}

/// Отпустить клавишу, которую держали.
pub fn release<S>(harness: &mut Harness<'_, S>, key: Key) {
    send(
        harness,
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: Modifiers::NONE,
        },
    );
    send(harness, egui::Event::ModifiersChanged(Modifiers::NONE));
    harness.step();
}

/// Набрать текст с клавиатуры: он попадает туда, где сейчас стоит ввод.
pub fn type_text<S>(harness: &mut Harness<'_, S>, text: &str) {
    send(harness, egui::Event::Text(text.to_string()));
    harness.step();
}

/// Нажать в `from`, провести указатель в `to` и отпустить.
pub fn drag<S>(harness: &mut Harness<'_, S>, from: Pos2, to: Pos2, modifiers: Modifiers) {
    down(harness, from, modifiers);
    move_to(harness, from + (to - from) * 0.5);
    move_to(harness, to);
    up(harness, to);
}

pub fn items(harness: &Window) -> usize {
    harness.state().editor.project().item_count()
}
