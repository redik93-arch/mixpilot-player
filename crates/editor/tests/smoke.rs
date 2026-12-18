//! Проверка сборки (`mixpilot-editor --smoke`) без настоящего окна: тот же сценарий, что пойдёт
//! на Windows после сборки, только кадры считаются в памяти и снимок окна не проверяется.

use egui::Vec2;
use egui_kittest::Harness;
use mixpilot_editor::app::EditorApp;
use mixpilot_editor::dialogs::Scripted;
use mixpilot_editor::smoke::{Outcome, Smoke};
use mixpilot_editor_audio::Player;
use std::path::Path;
use std::time::{Duration, Instant};

#[test]
fn the_build_check_passes_from_start_to_finish() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("editor")
        .join("smoke");
    let _ = std::fs::remove_dir_all(&dir);
    let outcome = Outcome::default();
    let seen = outcome.clone();
    let folder = dir.clone();
    let mut harness = Harness::builder()
        .with_size(Vec2::new(1280.0, 760.0))
        .build_eframe(|cc| {
            // звук идёт в настоящий выход этой системы: в Windows это звуковая карта, а где её
            // нет — «карта без звука», которая забирает звук в том же темпе
            let app = EditorApp::new(
                &cc.egui_ctx,
                Player::open_default(),
                Box::new(Scripted::default()),
            );
            Smoke::new(app, folder, false, None, seen)
        });

    let deadline = Instant::now() + Duration::from_secs(120);
    while !harness.state().finished() {
        assert!(Instant::now() < deadline, "проверка не закончилась за две минуты");
        harness.step();
        std::thread::sleep(Duration::from_millis(5));
    }

    let report = outcome
        .lock()
        .unwrap()
        .take()
        .expect("итог проверки записан")
        .expect("проверка пройдена");
    assert!(report.starts_with("Проверка пройдена"), "{report}");
    assert!(report.contains("\nЗвук: "), "{report}");
    assert!(
        report.contains("\nУрок: пробный урок пройден от первого экрана до отчёта, проверок выполнено 5 из 8, тест 1 из 1"),
        "{report}"
    );
    assert!(report.contains("\nКадров: "), "{report}");
    assert!(!dir.exists(), "пробные файлы убраны за собой");
    assert!(harness.state().app.editor.project().is_empty());
    assert!(harness.state().app.lesson().is_none(), "урок убран с панели");
}
