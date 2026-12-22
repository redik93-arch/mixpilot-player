//! Редактор звука MixPilot: запуск окна.
//!
//! * `mixpilot-editor [файлы]` — открыть проект или положить записи WAV на ленту;
//! * `mixpilot-editor --lesson <папка>` — провести урок: справа открывается его панель;
//! * `mixpilot-editor --version` — версия;
//! * `mixpilot-editor --smoke` — проверка сборки: окно само проходит короткий сценарий и
//!   закрывается, итог уходит в стандартный вывод и в код завершения.

// У готовой сборки под Windows нет чёрного окна консоли.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use mixpilot_editor::app::EditorApp;
use mixpilot_editor::ask;
use mixpilot_editor::autosave::{self, Autosave};
use mixpilot_editor::dialogs::{Scripted, SystemDialogs};
use mixpilot_editor::lesson::{prepare, Clock, LessonOptions, LessonRun, LessonSetup};
use mixpilot_editor::prefs;
use mixpilot_editor::smoke::{Outcome, Smoke};
use mixpilot_editor_audio::Player;
use mixpilot_editor_lesson::session::Regime;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

const TITLE: &str = "MixPilot Studio";
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Сколько может идти проверка сборки целиком. Обычно она занимает пару секунд.
const SMOKE_LIMIT: std::time::Duration = std::time::Duration::from_secs(180);
const HELP: &str = "\
MixPilot Studio — редактор звука MixPilot

  mixpilot-editor [файлы]     открыть проект (.mixproj) или положить записи WAV на ленту
  mixpilot-editor --version   показать версию
  mixpilot-editor --smoke     проверить сборку: окно само пройдёт короткий сценарий и закроется

Урок:

  mixpilot-editor --lesson <папка урока>
      --regime learn|practice|exam   режим урока; без ключа его выбирают в окне
      --data <папка>                 папка данных MixPilot: кто вошёл через MChat, очередь итогов
      --students <папка>             куда класть работы и отчёты учеников
      --student \"Имя\"               имя ученика в пробном режиме (MIXPILOT_MOCK=1)";

/// Ключи, после которых идёт значение.
const LESSON_KEYS: [&str; 5] = ["--lesson", "--regime", "--data", "--students", "--student"];

fn main() -> ExitCode {
    let mut paths = Vec::new();
    let mut smoke = false;
    let mut lesson = LessonOptions::default();
    // ключи урока, которые назвали: без `--lesson` остальные ничего не значат
    let mut lesson_keys = Vec::new();
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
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
            Some(key) if LESSON_KEYS.contains(&key) => {
                let Some(value) = args.next() else {
                    eprintln!("После ключа {key} нужно значение\n\n{HELP}");
                    return ExitCode::from(2);
                };
                lesson_keys.push(key.to_string());
                match key {
                    "--lesson" => lesson.lesson = PathBuf::from(value),
                    "--data" => lesson.data = Some(PathBuf::from(value)),
                    "--students" => lesson.students = Some(PathBuf::from(value)),
                    "--student" => lesson.student = Some(value.to_string_lossy().into_owned()),
                    _ => match value.to_str().and_then(Regime::parse) {
                        Some(regime) => lesson.regime = Some(regime),
                        None => {
                            eprintln!("Режим урока бывает learn, practice или exam\n\n{HELP}");
                            return ExitCode::from(2);
                        }
                    },
                }
            }
            Some(key) if key.starts_with("--") => {
                eprintln!("Неизвестный ключ запуска: {key}\n\n{HELP}");
                return ExitCode::from(2);
            }
            _ => paths.push(PathBuf::from(arg)),
        }
    }
    let with_lesson = lesson_keys.iter().any(|key| key == "--lesson");
    if let (Some(key), false) = (lesson_keys.first(), with_lesson) {
        eprintln!("Ключ {key} работает только вместе с --lesson\n\n{HELP}");
        return ExitCode::from(2);
    }
    // при проверке сборки за компьютером никого нет: окно с сообщением некому закрыть
    let quiet = smoke;
    watch_for_panics(quiet);
    let result = if smoke {
        run_smoke()
    } else if with_lesson {
        let program = std::env::current_exe().ok();
        let program_dir = program.as_deref().and_then(std::path::Path::parent);
        prepare(&lesson, &|name| std::env::var(name).ok(), program_dir, VERSION)
            .and_then(|setup| run(paths, Some(setup)))
    } else {
        run(paths, None)
    };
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

/// Размер окна редактора и окна с панелью урока: ленте рядом с панелью нужно место.
const SIZE: [f32; 2] = [1280.0, 760.0];
const LESSON_SIZE: [f32; 2] = [1500.0, 820.0];

/// `maximized` — открыть окно во весь экран: так открывается урок, чтобы панель урока не ушла за
/// край небольшого экрана.
fn options(size: [f32; 2], maximized: bool) -> eframe::NativeOptions {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(TITLE)
        .with_app_id("mixpilot-editor")
        .with_inner_size(size)
        .with_min_inner_size([820.0, 420.0])
        .with_maximized(maximized)
        .with_drag_and_drop(true);
    // значок окна, панели задач и Alt+Tab — тот же, что у файла программы
    if let Some(icon) = mixpilot_editor::icon::window_icon() {
        viewport = viewport.with_icon(Arc::new(icon));
    }
    eframe::NativeOptions {
        viewport,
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

fn run(paths: Vec<PathBuf>, lesson: Option<LessonSetup>) -> Result<(), String> {
    let with_lesson = lesson.is_some();
    eframe::run_native(
        "mixpilot-editor",
        options(if with_lesson { LESSON_SIZE } else { SIZE }, with_lesson),
        Box::new(move |cc| {
            // имя дорожки набирают в окне: без фокуса клавиатуры Windows пищала бы на каждую букву
            mixpilot_ui::keyboard::hold(cc);
            let dialogs = Box::new(SystemDialogs::new(cc));
            let mut app = EditorApp::new(&cc.egui_ctx, Player::open_default(), dialogs);
            // воткнули наушники или карта пропала: звук переходит на ту, что выбрана в системе
            app.editor.follow_output(Player::open_default);
            let env = |name: &str| std::env::var(name).ok();
            app.editor
                .set_autosave(Autosave::new(autosave::default_dir(&env), autosave::EVERY));
            // масштаб окна и размер текста урока — как в прошлый раз
            app.remember_view(prefs::default_file(&env), &cc.egui_ctx);
            // тема — та же, что у окна MixPilot
            app.use_theme_file(mixpilot_editor::theme::choice_file(&env), &cc.egui_ctx);
            if let Some(setup) = lesson {
                let wake = cc.egui_ctx.clone();
                app.set_lesson(LessonRun::new(
                    setup,
                    Clock::system(),
                    Arc::new(move || wake.request_repaint()),
                ));
                // «Задать вопрос ИИ» в подсказках: вопросы уходят MixPilot на этом компьютере
                app.set_ask(ask::from_env(&env));
            }
            app.open_paths(&paths, &cc.egui_ctx);
            // запустили просто так: может быть, после сбоя остался несохранённый проект
            if paths.is_empty() && !with_lesson {
                app.offer_leftovers();
            }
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
    // проверка проходит и пробный урок: окно того же размера, что у урока, но не во весь экран —
    // снимок окна тогда одинаков на любой машине
    eframe::run_native(
        "mixpilot-editor",
        options(LESSON_SIZE, false),
        Box::new(move |cc| {
            mixpilot_ui::keyboard::hold(cc);
            let graphics = cc.wgpu_render_state.as_ref().map(|state| {
                let info = state.adapter.get_info();
                format!("{} ({:?}, {:?})", info.name, info.backend, info.device_type)
            });
            eprintln!(
                "окно открыто, графика: {}",
                graphics.as_deref().unwrap_or("не названа")
            );
            // настоящих окон выбора файла в проверке нет: их некому закрыть
            let mut app = EditorApp::new(
                &cc.egui_ctx,
                Player::open_default(),
                Box::new(Scripted::default()),
            );
            app.editor.follow_output(Player::open_default);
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
                "Редактор остановился из-за внутренней ошибки. Несохранённые правки он копирует раз в минуту: \
                 откройте проект снова, и редактор предложит вернуть копию. Проект, который ни разу не сохраняли, \
                 он предложит сам при следующем запуске. Правки последней минуты могли пропасть.\n\n{place}"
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
