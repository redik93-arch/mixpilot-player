//! Окно ученика MixPilot: запуск.
//!
//! * `mixpilot-student` — окно для программы MixPilot на этом компьютере, порт 3000 или тот, что
//!   задан переменной `MIXPILOT_PORT`;
//! * `mixpilot-student --port <номер>` — другой порт;
//! * `mixpilot-student --version` — версия.
//!
//! Обычно окно открывает MixPilot при запуске (с ключом `--port`). Окно, запущенное само по себе
//! (ярлыком окна на панели задач), запускает MixPilot, если за несколько секунд не нашло его.
//!
//! На Mac наоборот: программа MixPilot (`MixPilot.app`) — это окно, а остальное лежит внутри неё, и
//! запускает его окно.

// У готовой сборки под Windows нет чёрного окна консоли.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use mixpilot_student::app::StudentApp;
use mixpilot_student::http::Address;
use mixpilot_student::link::Remote;
use mixpilot_student::prefs;
use mixpilot_ui::mac;
use mixpilot_ui::os::{self, Os};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode};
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
    if Os::HERE == Os::MacOs {
        os::mac_keyboard();
    }
    let env = |name: &str| std::env::var(name).ok();
    let mut port = env("MIXPILOT_PORT")
        .and_then(|p| p.trim().parse::<u16>().ok())
        .or_else(|| prefs::program_port(&env))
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
    // на Mac значок даёт сама программа (`.app`), а пустой значит «не менять»
    let icon = match Os::HERE {
        Os::MacOs => Some(egui::IconData::default()),
        _ => mixpilot_student::icon::window_icon(),
    };
    if let Some(icon) = icon {
        viewport = viewport.with_icon(Arc::new(icon));
    }
    // MixPilot сам открывает окно с ключом --port; без ключа окно запущено само по себе
    let launcher = if port_given { None } else { launcher() };
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    mac::listen(|_| {});
    let result = eframe::run_native(
        "mixpilot-student",
        options,
        Box::new(move |cc| {
            // без фокуса клавиатуры Windows пищала бы на каждую букву имени или поиска
            mixpilot_ui::keyboard::hold(cc);
            mac::menu(TITLE);
            let wake = cc.egui_ctx.clone();
            let server = Remote::connect(Address::local(port), Arc::new(move || wake.request_repaint()));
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
                let start = move || start_program(&launcher);
                match Os::HERE {
                    // после обновления ещё может работать сервер прежней версии: запуск его заменит
                    Os::MacOs => app.start_now(start),
                    _ => app.set_starter(ALONE_AFTER, Box::new(start)),
                }
            }
            Ok(Box::new(app))
        }),
    );
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let advice = match Os::HERE {
                Os::MacOs => "Перезагрузите Mac и запустите MixPilot ещё раз.",
                _ => {
                    "Окну нужна графика DirectX 12 или Vulkan: обновите драйвер видеокарты и запустите \
                     MixPilot ещё раз."
                }
            };
            let why = format!("Окно MixPilot не открылось: {error}. {advice}");
            eprintln!("{why}");
            mac::alert(TITLE, &why);
            ExitCode::FAILURE
        }
    }
}

/// Чем запустить остальной MixPilot, если окно открыли раньше него.
///
/// * Windows: `MixPilot.exe` — запуск без окна консоли. В установленном MixPilot окно лежит в
///   `tools\student`, а `MixPilot.exe` — в папке программы, на две папки выше.
/// * Mac: программа с сервером и запуском, `tools/server/mixpilot-server` внутри `MixPilot.app`.
fn launcher() -> Option<PathBuf> {
    let files = os::program_files(&std::env::current_exe().ok()?)?;
    let launcher = match Os::HERE {
        Os::Windows => files.parent()?.parent()?.join("MixPilot.exe"),
        Os::MacOs => files.join("tools/server/mixpilot-server"),
        Os::Unix => return None,
    };
    launcher.is_file().then_some(launcher)
}

/// Запустить MixPilot без второго окна: это окно уже открыто и подключится само.
fn start_program(launcher: &Path) -> bool {
    let mut command = Command::new(launcher);
    if let Some(folder) = launcher.parent() {
        command.current_dir(folder);
    }
    if Os::HERE != Os::MacOs {
        // если MixPilot не запустится, MixPilot.exe скажет об этом сам
        return command.arg("--no-browser").spawn().is_ok();
    }
    command.args(["launch", "--no-browser"]);
    start_and_watch(command)
}

/// Запустить программу и дождаться в своём потоке, чем это кончится. Не получилось — сказать почему:
/// больше об этом сказать некому.
fn start_and_watch(mut command: Command) -> bool {
    use std::process::Stdio;
    // своя группа процессов: MixPilot доделывает дела и после того, как окно закрылось
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let watch = move || {
        let why = match command.spawn().and_then(Child::wait_with_output) {
            Ok(done) if done.status.success() => return,
            Ok(done) => reason(&String::from_utf8_lossy(&done.stderr)).to_string(),
            Err(error) => error.to_string(),
        };
        mac::alert(TITLE, &format!("MixPilot не запустился.\n\n{why}"));
    };
    std::thread::Builder::new()
        .name("start-mixpilot".into())
        .spawn(watch)
        .is_ok()
}

/// Из всего, что программа сказала при запуске, — сама ошибка: она в конце, после слова «ОШИБКА».
fn reason(said: &str) -> &str {
    let said = said.trim();
    let error = said.rsplit_once("ОШИБКА: ").map_or(said, |(_, error)| error);
    if error.is_empty() {
        "Перезагрузите Mac и откройте программу ещё раз."
    } else {
        error
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_start_is_told_by_its_error() {
        assert_eq!(
            reason("сервер: запускаю\n\nОШИБКА: порт 3000 занят\n\nПодробности — в логе\n"),
            "порт 3000 занят\n\nПодробности — в логе"
        );
        assert_eq!(reason("нет прав\n"), "нет прав");
        assert!(reason(" \n").starts_with("Перезагрузите"));
    }
}
