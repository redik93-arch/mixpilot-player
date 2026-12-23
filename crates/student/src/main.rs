//! Окно ученика MixPilot: запуск.
//!
//! * `mixpilot-student` — окно для программы MixPilot на этом компьютере, порт 3000 или тот, что
//!   задан переменной `MIXPILOT_PORT`;
//! * `mixpilot-student --port <номер>` — другой порт;
//! * `mixpilot-student --version` — версия.
//!
//! Обычно окно открывает MixPilot при запуске (с ключом `--port`). Окно, запущенное само по себе
//! (ярлыком окна на панели задач), запускает MixPilot, если за несколько секунд не нашло его.

// У готовой сборки под Windows нет чёрного окна консоли.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use mixpilot_student::app::StudentApp;
use mixpilot_student::http::Address;
use mixpilot_student::link::Remote;
use mixpilot_student::prefs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

const TITLE: &str = "MixPilot";
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Порт программы MixPilot, если его не назвали.
const DEFAULT_PORT: u16 = 3000;
/// Окно открыли без MixPilot: столько оно ждёт связи, прежде чем запустить программу само.
const ALONE_AFTER: Duration = Duration::from_secs(3);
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
    let mut port_given = false;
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
                Some(value) => {
                    port = value;
                    port_given = true;
                }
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
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(TITLE)
        .with_app_id("mixpilot-student")
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([760.0, 480.0])
        .with_maximized(true);
    if let Some(icon) = mixpilot_student::icon::window_icon() {
        viewport = viewport.with_icon(Arc::new(icon));
    }
    // MixPilot сам открывает окно с ключом --port; без ключа окно запущено само по себе
    let launcher = if port_given { None } else { launcher() };
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let result = eframe::run_native(
        "mixpilot-student",
        options,
        Box::new(move |cc| {
            // без фокуса клавиатуры Windows пищала бы на каждую букву имени или поиска
            mixpilot_ui::keyboard::hold(cc);
            let wake = cc.egui_ctx.clone();
            let server = Remote::connect(Address::local(port), Arc::new(move || wake.request_repaint()));
            let env = |name: &str| std::env::var(name).ok();
            let mut app = StudentApp::new(&cc.egui_ctx, Box::new(server), prefs::default_file(&env));
            app.use_theme_file(mixpilot_ui::theme::choice_file(&env));
            // интерфейс Ui24R на экране урока — страница внутри этого же окна
            if let Some(host) = mixpilot_webview::Host::of(cc) {
                app.set_mixer_pages(
                    prefs::web_folder(&env),
                    Box::new(move |setup, wake| Box::new(mixpilot_webview::Page::open(host, setup, wake))),
                );
            }
            if let Some(launcher) = launcher {
                app.set_starter(ALONE_AFTER, Box::new(move || start_program(&launcher)));
            }
            Ok(Box::new(app))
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

/// MixPilot.exe — запуск MixPilot без окна консоли. В установленном MixPilot окно лежит в
/// `tools\student`, а MixPilot.exe — в папке программы, на две папки выше.
fn launcher() -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let launcher = exe.parent()?.parent()?.parent()?.join("MixPilot.exe");
    launcher.is_file().then_some(launcher)
}

/// Запустить MixPilot без второго окна: это окно уже открыто и подключится само.
fn start_program(launcher: &Path) -> bool {
    let mut command = std::process::Command::new(launcher);
    command.arg("--no-browser");
    if let Some(root) = launcher.parent() {
        command.current_dir(root);
    }
    command.spawn().is_ok()
}
