//! Снимки окна.
//!
//! Этим тестам нужна видеокарта или программная отрисовка (в Linux это lavapipe из пакета
//! `mesa-vulkan-drivers`), поэтому они отключены в обычном прогоне и запускаются отдельно:
//!
//! ```text
//! cargo test -p mixpilot-editor --test render -- --ignored
//! ```
//!
//! Снимки ложатся в `target/tmp/editor/render/`: на них смотрят глазами. Сам тест проверяет
//! только то, что можно проверить без глаз: окно не пустое, панели, элементы и волна на месте.

mod common;

use common::{deaf_player, scratch, secs, tone, RATE};
use egui::{Key, Modifiers, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use mixpilot_editor::app::EditorApp;
use mixpilot_editor::dialogs::Scripted;
use mixpilot_editor::smoke::looks_right;
use mixpilot_editor_core::{Action, FadeShape};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

type Window = Harness<'static, EditorApp>;

fn window(scale: f32) -> Window {
    let mut harness = Harness::builder()
        .with_size(Vec2::new(1280.0, 760.0))
        .with_pixels_per_point(scale)
        .build_eframe(|cc| EditorApp::new(&cc.egui_ctx, deaf_player(), Box::new(Scripted::default())));
    harness.run_steps(2);
    harness
}

fn settle(harness: &mut Window) {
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

/// Куда ложатся снимки.
fn shots() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("editor")
        .join("render");
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Снять окно в файл и вернуть снимок для проверки.
fn shoot(harness: &mut Window, name: &str) -> egui::ColorImage {
    let image = harness.render().expect("окно нарисовалось");
    image.save(shots().join(name)).unwrap();
    egui::ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    )
}

/// Проект, на котором видно всё, что умеет лента: две дорожки, разрез, фейды, выделение,
/// заглушённая дорожка, маркеры и курсор.
fn busy_project(harness: &mut Window, name: &str) {
    let dir = scratch(name);
    let (voice, music) = (dir.join("голос ведущего.wav"), dir.join("музыка.wav"));
    tone(&voice, RATE, 1, 6.0);
    tone(&music, 44_100, 2, 9.0);
    let editor = &mut harness.state_mut().editor;
    assert_eq!(editor.import_files(&[voice, music]), 2);
    editor.clear_selection();
    let (top, bottom) = {
        let project = editor.project();
        (project.tracks[0].items[0].id, project.tracks[1].items[0].id)
    };
    editor.click_item(top, false);
    editor.set_cursor(secs(2.5));
    editor.split();
    let fade = |len: f64, shape| (secs(len), shape);
    let (len, shape) = fade(0.8, FadeShape::Smooth);
    editor.apply(Action::SetFadeIn {
        item: top,
        len,
        shape,
    });
    let (len, shape) = fade(2.0, FadeShape::EqualPower);
    editor.apply(Action::SetFadeOut {
        item: bottom,
        len,
        shape,
    });
    editor.apply(Action::SetItemGain {
        item: bottom,
        gain_db: -6.0,
    });
    let track = editor.project().tracks[1].id;
    editor.apply(Action::SetTrackGain { track, gain_db: -4.5 });
    editor.apply(Action::AddMarker {
        pos: secs(1.0),
        name: "начало".into(),
    });
    editor.apply(Action::AddMarker {
        pos: secs(7.5),
        name: String::new(),
    });
    editor.apply(Action::AddRegion {
        from: secs(4.0),
        to: secs(5.5),
        name: "припев".into(),
    });
    editor.set_cursor(secs(3.25));
    editor.fit_pending = true;
}

#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_empty_window() {
    let mut harness = window(1.0);
    let image = shoot(&mut harness, "01-пустой-проект.png");
    assert_eq!(image.size, [1280, 760]);
    // записи нет: нет ни элементов, ни волны
    assert!(looks_right(&image).is_err());
}

#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn a_project_on_the_tape() {
    let mut harness = window(1.0);
    busy_project(&mut harness, "render-project");
    settle(&mut harness);
    let image = shoot(&mut harness, "02-проект.png");
    looks_right(&image).unwrap();

    // заглушённая дорожка сереет
    let track = harness.state().editor.project().tracks[0].id;
    harness.state_mut().editor.set_track_mute(track, true);
    harness.run_steps(2);
    shoot(&mut harness, "03-дорожка-заглушена.png");
}

#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn a_sharp_screen_draws_the_same_window_with_twice_the_detail() {
    let mut harness = window(2.0);
    busy_project(&mut harness, "render-sharp");
    settle(&mut harness);
    let image = shoot(&mut harness, "04-экран-двойной-плотности.png");
    assert_eq!(image.size, [2560, 1520]);
    looks_right(&image).unwrap();
}

#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn zooming_in_goes_down_to_single_samples() {
    let mut harness = window(1.0);
    busy_project(&mut harness, "render-zoom");
    settle(&mut harness);
    // до десятков кадров на точку экрана: волна читается из самой записи
    for _ in 0..10 {
        harness.state_mut().editor.zoom(1.5);
    }
    harness.run_steps(2);
    shoot(&mut harness, "05-крупно.png");
    // до отдельных сэмплов: ломаная с точками
    for _ in 0..11 {
        harness.state_mut().editor.zoom(1.5);
    }
    harness.run_steps(2);
    shoot(&mut harness, "06-сэмплы.png");
}

#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_menu_and_the_unsaved_question() {
    let mut harness = window(1.0);
    busy_project(&mut harness, "render-menu");
    settle(&mut harness);
    harness.get_by_label("Правка").click();
    harness.run_steps(3);
    shoot(&mut harness, "07-меню.png");
    harness.key_press(Key::Escape);
    harness.run_steps(3);

    harness.key_press_modifiers(Modifiers::COMMAND, Key::N);
    harness.run_steps(3);
    assert!(harness.state().asking());
    shoot(&mut harness, "08-вопрос-о-несохранённом.png");
}
