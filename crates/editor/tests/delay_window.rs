//! Окно «Задержка записи»: откуда оно открывается, что в нём видно и что от него остаётся. Звук со
//! входа подаёт сам тест: настоящий микрофон здесь никто не слушает.

mod common;

use common::mic::Mic;
use common::room::carry;
use common::window::{add_recording, click, down, key, type_text, up, window_playing, Window, CTRL};
use common::{cardless, plugged, scratch, Card, RATE};
use egui::{pos2, Key, Modifiers, Vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_editor::app::EditorApp;
use mixpilot_editor::editor::InputState;
use mixpilot_editor::prefs;
use mixpilot_editor_audio::{clock, InputError};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const SPEAKERS: &str = "Колонки (USB)";
const FIELD: &str = "Поправка задержки записи";

/// Окно, которое играет в колонки и пишет с микрофона ноутбука.
fn studio(name: &str) -> (Window, Arc<Mic>, Card, PathBuf) {
    let dir = scratch(name);
    let (player, card, _) = plugged(SPEAKERS);
    let mut harness = window_playing(player, Vec2::new(1280.0, 760.0), 1.0);
    let mic = Mic::new(RATE, 2);
    let editor = &mut harness.state_mut().editor;
    editor.use_inputs(mic.clone(), Some(dir.join("Музыка")));
    editor.input_retry = Duration::from_millis(5);
    (harness, mic, card, dir)
}

/// Рисовать кадр за кадром, пока не станет так, как ждёт тест.
fn until(harness: &mut Window, what: &str, done: impl Fn(&EditorApp) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done(harness.state()) {
        assert!(Instant::now() < deadline, "за 20 секунд не дождались: {what}");
        std::thread::sleep(Duration::from_millis(1));
        harness.step();
    }
    harness.run_steps(2);
}

fn opened(app: &EditorApp) -> bool {
    matches!(app.editor.input_state(), InputState::Open { .. })
}

fn open_from_the_menu(harness: &mut Window, item: &str) {
    click(harness, "Транспорт");
    click(harness, item);
    assert!(harness.state().editor.delay_open());
    until(harness, "вход открывается", opened);
}

fn value(harness: &Window, name: &str) -> String {
    harness.get_by_label(name).value().unwrap_or_default()
}

fn shown(harness: &Window, text: &str) -> bool {
    // одни и те же слова бывают и в окне, и в строке состояния под ним
    harness.query_all_by_label_contains(text).next().is_some()
}

fn enabled(harness: &Window, name: &str) -> bool {
    !harness.get_by_label(name).accesskit_node().is_disabled()
}

#[test]
fn the_delay_is_measured_from_the_menu_and_remembered() {
    let (mut harness, mic, mut card, dir) = studio("delay-window-measure");
    let file = dir.join("input.json");
    harness.state_mut().remember_input(Some(file.clone()));
    add_recording(&mut harness, "delay-window-music", 2.0);

    open_from_the_menu(&mut harness, "Задержка записи…");
    assert!(shown(&harness, "Колонки (USB), 48 кГц"));
    assert_eq!(value(&harness, "Вход для измерения"), "Микрофон ноутбука");
    assert!(shown(&harness, "эти выход и вход ещё не измеряли"));
    assert!(!enabled(&harness, "Убрать"));
    // окно поверх всего: ни музыка, ни запись под ним не начинаются
    key(&mut harness, Modifiers::NONE, Key::Space);
    key(&mut harness, CTRL, Key::R);
    let editor = &harness.state().editor;
    assert!(!editor.playing() && !editor.recording() && !editor.record_waits());

    click(&mut harness, "Измерить");
    assert!(harness.state().editor.measuring_delay());
    assert!(shown(&harness, "Слушаю щелчки…"));
    assert!(harness.query_by_label("Измерить").is_none());
    // микрофон держат в руке: щелчок мимо окна измерение не бросает
    harness.hover_at(pos2(20.0, 740.0));
    harness.run_steps(2);
    down(&mut harness, pos2(20.0, 740.0), Modifiers::NONE);
    up(&mut harness, pos2(20.0, 740.0));
    assert!(harness.state().editor.measuring_delay());

    carry(&mut card, &mic, 42.0, 0.5);
    until(&mut harness, "щелчки разобраны", |app| {
        !app.editor.measuring_delay()
    });
    assert!(shown(&harness, "Записанное приходило на 42,0 мс позже музыки"));
    assert!(harness.query_by_label("Измерить ещё раз").is_some());
    assert!(shown(&harness, "для этих выхода и входа"));
    let known = harness.state().editor.delay_correction().unwrap();
    assert!((known - 42.0).abs() < 0.02, "{known}");
    let kept = prefs::load_input(&file);
    assert_eq!(kept.delays, harness.state().editor.delay_corrections());
    assert_eq!(kept.choice, None);

    click(&mut harness, "Закрыть");
    assert!(!harness.state().editor.delay_open());
    assert_eq!(harness.state().editor.input_state(), InputState::Closed);

    // в следующий раз программа помнит её
    let (mut next, _, _, _) = studio("delay-window-next");
    next.state_mut().remember_input(Some(file.clone()));
    next.run_steps(2);
    open_from_the_menu(&mut next, "Задержка записи…");
    assert_eq!(next.state().editor.delay_correction(), Some(known));
    assert_eq!(value(&next, FIELD), "42,0 мс");
    click(&mut next, "Убрать");
    assert_eq!(next.state().editor.delay_correction(), None);
    assert!(shown(&next, "ещё не измеряли"));
    assert!(prefs::load_input(&file).delays.is_empty());
    key(&mut next, Modifiers::NONE, Key::Escape);
    assert!(!next.state().editor.delay_open());
}

#[test]
fn the_number_is_typed_and_the_track_strip_shows_it() {
    let (mut harness, _mic, _card, _) = studio("delay-window-typed");
    let track = harness.state_mut().editor.add_track(true).unwrap();
    harness.state_mut().editor.arm(track);
    until(&mut harness, "вход открывается", opened);

    // окно открывается и из списка входов под дорожкой
    click(&mut harness, "Вход записи дорожки 1");
    click(&mut harness, "Задержка записи…");
    assert!(harness.state().editor.delay_open());

    click(&mut harness, FIELD);
    type_text(&mut harness, "12,5");
    harness.run_steps(2);
    assert_eq!(
        harness.state().editor.delay_correction(),
        None,
        "пока набирают, поправка прежняя"
    );
    key(&mut harness, Modifiers::NONE, Key::Enter);
    assert_eq!(harness.state().editor.delay_correction(), Some(12.5));
    assert!(harness.state().editor.delay_open(), "Enter окно не закрывает");
    click(&mut harness, "Закрыть");
    assert!(opened(harness.state()), "вход по-прежнему ждёт дорожка");
    click(&mut harness, "Вход записи дорожки 1");
    assert!(harness.query_by_label("Задержка записи: 12,5 мс…").is_some());
}

#[test]
fn trouble_is_said_in_the_window() {
    let (mut harness, mic, mut card, _) = studio("delay-window-trouble");
    mic.refuse(Some(InputError::Busy));
    click(&mut harness, "Транспорт");
    click(&mut harness, "Задержка записи…");
    until(&mut harness, "вход занят", |app| {
        matches!(app.editor.input_state(), InputState::Failed(_))
    });
    assert!(shown(&harness, "анят другой программой"));
    assert!(!enabled(&harness, "Измерить"));
    // вход освободили: программа открывает его сама
    mic.refuse(None);
    until(&mut harness, "вход открывается", opened);
    assert!(enabled(&harness, "Измерить"));
    mic.say(&vec![0.25; 960], clock::now());

    click(&mut harness, "Измерить");
    carry(&mut card, &mic, 42.0, 0.0);
    until(&mut harness, "щелчки разобраны", |app| {
        !app.editor.measuring_delay()
    });
    assert!(shown(&harness, "Щелчков не слышно."));
    click(&mut harness, "Измерить ещё раз");
    click(&mut harness, "Остановить");
    assert!(!harness.state().editor.measuring_delay());
    assert!(harness.query_by_label("Измерить").is_some());
    click(&mut harness, "Закрыть");

    // звук не идёт в карту: мерить нечем
    let mut silent = window_playing(cardless("карту вынули"), Vec2::new(1280.0, 760.0), 1.0);
    let mic = Mic::new(RATE, 1);
    silent.state_mut().editor.use_inputs(mic, None);
    open_from_the_menu(&mut silent, "Задержка записи…");
    assert!(shown(&silent, "Звук не идёт в карту"));
    assert!(!enabled(&silent, "Измерить"));
}

#[test]
fn the_window_fits_the_smallest_screen() {
    let (player, _, _) = plugged(SPEAKERS);
    let mut harness = window_playing(player, Vec2::new(820.0, 420.0), 1.0);
    harness.state_mut().editor.use_inputs(Mic::new(RATE, 2), None);
    open_from_the_menu(&mut harness, "Задержка записи…");
    for name in ["Закрыть", "Задержка записи"] {
        let rect = harness.get_all_by_label(name).last().unwrap().rect();
        assert!(rect.top() >= 0.0 && rect.bottom() <= 420.0, "{name}: {rect:?}");
    }
}
