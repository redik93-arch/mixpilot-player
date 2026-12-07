//! Окно ученика MixPilot: запуск.
//!
//! * `mixpilot-student` — окно для программы MixPilot на этом компьютере, порт 3000 или тот, что
//!   задан переменной `MIXPILOT_PORT`;
//! * `mixpilot-student --port <номер>` — другой порт;
//! * `mixpilot-student --version` — версия.

// У готовой сборки под Windows нет чёрного окна консоли.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use mixpilot_student::app::StudentApp;
use mixpilot_student::http::Address;
use mixpilot_student::link::Remote;
use mixpilot_student::prefs;
use std::process::ExitCode;
use std::sync::Arc;

const TITLE: &str = "MixPilot";
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Порт программы MixPilot, если его не назвали.
const DEFAULT_PORT: u16 = 3000;
const HELP: &str = "\
Окно ученика MixPilot

  mixpilot-student                 окно для программы MixPilot на этом компьютере
  mixpilot-student --port <номер>  программа слушает другой порт (иначе MIXPILOT_PORT или 3000)
  mixpilot-student --version       показать версию";

fn main() -> ExitCode {
    let mut port = std::env::var("MIXPILOT_PORT")
        .ok()
        .and_then(|p| p.trim().parse::<u16>().ok())
        .unwrap_or(DEFAULT_PORT);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--version" | "-V" => {
                println!("mixpilot-student {VERSION}");
                return ExitCode::SUCCESS;
            }
            "--help" | "-h" | "/?" => {
                println!("{HELP}");
                return ExitCode::SUCCESS;
            }
            "--port" => match args.next().and_then(|p| p.parse::<u16>().ok()) {
                Some(value) => port = value,
                None => {
                    eprintln!("После ключа --port нужен номер порта\n\n{HELP}");
                    return ExitCode::from(2);
                }
            },
            other => {
                eprintln!("Неизвестный ключ запуска: {other}\n\n{HELP}");
                return ExitCode::from(2);
            }
        }
    }
    // окно сразу на весь экран, как страница ученика с 0.10.2; размер — для «Свернуть в окно»
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(TITLE)
            .with_app_id("mixpilot-student")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([760.0, 480.0])
            .with_maximized(true),
        ..Default::default()
    };
    let result = eframe::run_native(
        "mixpilot-student",
        options,
        Box::new(move |cc| {
            let wake = cc.egui_ctx.clone();
            let server = Remote::connect(Address::local(port), Arc::new(move || wake.request_repaint()));
            let env = |name: &str| std::env::var(name).ok();
            Ok(Box::new(StudentApp::new(
                &cc.egui_ctx,
                Box::new(server),
                prefs::default_file(&env),
            )))
        }),
    );
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!(
                "Окно MixPilot не открылось: {error}. Окну нужна графика DirectX 12 или Vulkan: обновите \
                 драйвер видеокарты и запустите MixPilot ещё раз."
            );
            ExitCode::FAILURE
        }
    }
}
