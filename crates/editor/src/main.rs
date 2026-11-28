//! Редактор звука MixPilot: запуск окна.
//!
//! * `mixpilot-editor [файлы]` — открыть проект или положить записи WAV на ленту;
//! * `mixpilot-editor --version` — версия;
//! * `mixpilot-editor --smoke` — проверка сборки: окно само проходит короткий сценарий и
//!   закрывается, итог уходит в стандартный вывод и в код завершения.

// У готовой сборки под Windows нет чёрного окна консоли.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use mixpilot_editor::app::EditorApp;
use mixpilot_editor::dialogs::{Scripted, SystemDialogs};
use mixpilot_editor::smoke::{Outcome, Smoke};
use mixpilot_editor_audio::Player;
use std::path::PathBuf;
use std::process::ExitCode;

const TITLE: &str = "Редактор MixPilot";
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Сколько может идти проверка сборки целиком. Обычно она занимает пару секунд.
const SMOKE_LIMIT: std::time::Duration = std::time::Duration::from_secs(180);
const HELP: &str = "\
Редактор звука MixPilot

  mixpilot-editor [файлы]     открыть проект (.mixproj) или положить записи WAV на ленту
  mixpilot-editor --version   показать версию
  mixpilot-editor --smoke     проверить сборку: окно само пройдёт короткий сценарий и закроется";

fn main() -> ExitCode {
    let mut paths = Vec::new();
    let mut smoke = false;
    for arg in std::env::args_os().skip(1) {
        match arg.to_str() {
            Some("--version" | "-V") => {
                println!("mixpilot-editor {VERSION}");
                return ExitCode::SUCCESS;
            }
            Some("--help" | "-h" | "/?") => {
                println!("{HELP}");
                return ExitCode::SUCCESS;
            }
            Some("--smoke") => smoke = true,
            Some(key) if key.starts_with("--") => {
                eprintln!("Неизвестный ключ запуска: {key}\n\n{HELP}");
                return ExitCode::from(2);
            }
            _ => paths.push(PathBuf::from(arg)),
        }
    }
    // при проверке сборки за компьютером никого нет: окно с сообщением некому закрыть
    let quiet = smoke;
    watch_for_panics(quiet);
    let result = if smoke { run_smoke() } else { run(paths) };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why}");
            if !quiet {
                message(&why);
            }
            ExitCode::FAILURE
        }
    }
}

fn options() -> eframe::NativeOptions {
    eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(TITLE)
            .with_app_id("mixpilot-editor")
            .with_inner_size([1280.0, 760.0])
            .with_min_inner_size([820.0, 420.0])
            .with_drag_and_drop(true),
        ..Default::default()
    }
}

/// Почему окно могло не открыться, словами для человека.
fn window_error(error: eframe::Error) -> String {
    format!(
        "Окно редактора не открылось: {error}.\n\nРедактору нужна графика DirectX 12 или Vulkan. Обновите \
         драйвер видеокарты и запустите редактор ещё раз."
    )
}

fn run(paths: Vec<PathBuf>) -> Result<(), String> {
    eframe::run_native(
        "mixpilot-editor",
        options(),
        Box::new(move |cc| {
            let dialogs = Box::new(SystemDialogs::new(cc));
            let mut app = EditorApp::new(&cc.egui_ctx, Player::open_default(), dialogs);
            app.open_paths(&paths, &cc.egui_ctx);
            Ok(Box::new(app))
        }),
    )
    .map_err(window_error)
}

fn run_smoke() -> Result<(), String> {
    // если окно так и не начало рисоваться, проверка не должна ждать вечно
    std::thread::spawn(|| {
        std::thread::sleep(SMOKE_LIMIT);
        eprintln!(
            "Проверка не пройдена: не закончилась за {} с",
            SMOKE_LIMIT.as_secs()
        );
        std::process::exit(3);
    });
    let outcome = Outcome::default();
    let seen = outcome.clone();
    let dir = std::env::temp_dir().join(format!("mixpilot-editor-smoke-{}", std::process::id()));
    // ход проверки идёт в стандартный вывод ошибок: если она застрянет, видно, на чём
    eprintln!("mixpilot-editor {VERSION}: проверка сборки, открываю окно");
    eframe::run_native(
        "mixpilot-editor",
        options(),
        Box::new(move |cc| {
            let graphics = cc.wgpu_render_state.as_ref().map(|state| {
                let info = state.adapter.get_info();
                format!("{} ({:?}, {:?})", info.name, info.backend, info.device_type)
            });
            eprintln!(
                "окно открыто, графика: {}",
                graphics.as_deref().unwrap_or("не названа")
            );
            // настоящих окон выбора файла в проверке нет: их некому закрыть
            let app = EditorApp::new(
                &cc.egui_ctx,
                Player::open_default(),
                Box::new(Scripted::default()),
            );
            Ok(Box::new(Smoke::new(app, dir, true, graphics, seen)))
        }),
    )
    .map_err(window_error)?;
    let result = outcome
        .lock()
        .map_err(|_| "проверка оборвалась".to_string())?
        .take();
    match result {
        Some(Ok(report)) => {
            println!("{report}");
            Ok(())
        }
        Some(Err(why)) => Err(format!("Проверка не пройдена: {why}")),
        None => Err("Проверка не пройдена: окно закрылось раньше, чем она закончилась".into()),
    }
}

/// Внутренняя ошибка не должна выглядеть как окно, которое молча пропало: описание ошибки
/// сохраняется в файл, а человеку говорится, где он лежит.
fn watch_for_panics(quiet: bool) {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        let path = std::env::temp_dir().join("mixpilot-editor-error.txt");
        let saved = std::fs::write(&path, format!("mixpilot-editor {VERSION}\n{info}\n")).is_ok();
        if !quiet {
            let place = if saved {
                format!("Описание ошибки сохранено в файле:\n{}", path.display())
            } else {
                format!("Ошибка: {info}")
            };
            message(&format!(
                "Редактор остановился из-за внутренней ошибки. Несохранённые правки проекта потеряны.\n\n{place}"
            ));
        }
    }));
}

/// Окно с сообщением об ошибке. Вне Windows сообщение уже ушло в стандартный вывод ошибок.
#[cfg(windows)]
fn message(text: &str) {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title(TITLE)
        .set_description(text)
        .show();
}

#[cfg(not(windows))]
fn message(_text: &str) {}
