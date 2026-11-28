//! Окно редактора в тестах. Настоящего окна нет: кадры считаются в памяти, а щелчки и клавиши
//! приходят в них так же, как пришли бы от мыши и клавиатуры. Видеокарта этому не нужна.

use super::{deaf_player, scratch, tone, RATE};
use egui::{Key, Modifiers, PointerButton, Pos2, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use mixpilot_editor::app::EditorApp;
use mixpilot_editor::dialogs::Scripted;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub type Window = Harness<'static, EditorApp>;
pub type Asked = Rc<RefCell<Vec<String>>>;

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
    let mut builder = Harness::builder().with_size(Vec2::new(1280.0, 760.0));
    if let Some(secs) = frame_secs {
        builder = builder.with_step_dt(secs);
    }
    let mut harness =
        builder.build_eframe(|cc| EditorApp::new(&cc.egui_ctx, deaf_player(), Box::new(dialogs)));
    harness.run_steps(2);
    (harness, asked)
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

pub fn click(harness: &mut Window, label: &str) {
    harness.get_by_label(label).click();
    harness.run_steps(3);
}

pub fn key(harness: &mut Window, modifiers: Modifiers, key: Key) {
    harness.key_press_modifiers(modifiers, key);
    harness.run_steps(2);
}

/// Нажать и отпустить левую кнопку мыши в точке окна.
pub fn press(harness: &mut Window, pos: Pos2, modifiers: Modifiers) {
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

/// Одно событие и кадр, в котором окно его увидело.
pub fn send(harness: &mut Window, event: egui::Event) {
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

pub fn down(harness: &mut Window, pos: Pos2, modifiers: Modifiers) {
    send(harness, egui::Event::PointerMoved(pos));
    send(harness, egui::Event::ModifiersChanged(modifiers));
    send(harness, button(pos, true, modifiers));
}

pub fn move_to(harness: &mut Window, pos: Pos2) {
    send(harness, egui::Event::PointerMoved(pos));
}

pub fn up(harness: &mut Window, pos: Pos2) {
    send(harness, button(pos, false, Modifiers::NONE));
    send(harness, egui::Event::ModifiersChanged(Modifiers::NONE));
    harness.step();
}

/// Двойной щелчок левой кнопкой в точке окна: два нажатия подряд, каждое событие в своём кадре.
/// Двойным он выходит только в окне с настоящим временем между кадрами (`live_window`).
pub fn double_click(harness: &mut Window, pos: Pos2) {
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
pub fn stroke(harness: &mut Window, modifiers: Modifiers, key: Key, text: &str) {
    hold(harness, modifiers, key, text, 0);
    release(harness, key);
}

/// Нажать клавишу и держать её: за нажатием приходит `repeats` повторов, как их шлёт клавиатура,
/// пока клавишу не отпустили. Отпускает её `release`.
pub fn hold(harness: &mut Window, modifiers: Modifiers, key: Key, text: &str, repeats: usize) {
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
pub fn release(harness: &mut Window, key: Key) {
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
pub fn type_text(harness: &mut Window, text: &str) {
    send(harness, egui::Event::Text(text.to_string()));
    harness.step();
}

/// Нажать в `from`, провести указатель в `to` и отпустить.
pub fn drag(harness: &mut Window, from: Pos2, to: Pos2, modifiers: Modifiers) {
    down(harness, from, modifiers);
    move_to(harness, from + (to - from) * 0.5);
    move_to(harness, to);
    up(harness, to);
}

pub fn items(harness: &Window) -> usize {
    harness.state().editor.project().item_count()
}
