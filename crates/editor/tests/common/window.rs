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
    let dialogs = Scripted::new(answers);
    let asked = dialogs.asked.clone();
    let mut harness = Harness::builder()
        .with_size(Vec2::new(1280.0, 760.0))
        .build_eframe(|cc| EditorApp::new(&cc.egui_ctx, deaf_player(), Box::new(dialogs)));
    harness.run_steps(2);
    (harness, asked)
}

/// Окно с одной записью на ленте длиной `seconds`.
pub fn window_with_recording(name: &str, seconds: f64, answers: Vec<PathBuf>) -> (Window, Asked) {
    let dir = scratch(name);
    let wav = dir.join("запись.wav");
    tone(&wav, RATE, 2, seconds);
    let (mut harness, asked) = window(answers);
    assert_eq!(harness.state_mut().editor.import_files(&[wav]), 1);
    settle(&mut harness);
    (harness, asked)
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
