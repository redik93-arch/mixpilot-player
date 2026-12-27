//! MixPilot Studio: запуск программы.
//!
//! * `mixpilot-editor [файлы]` — Studio: вход через MChat и начальный экран с уроками и проектами;
//!   названные файлы — проект или записи — откроются сразу после входа;
//! * `mixpilot-editor --go <урок>` — то же, а в списке раскрыт этот урок;
//! * `mixpilot-editor --from-setup` — так Studio открывает установщик: он ещё работает, но файлы уже
//!   на месте;
//! * `mixpilot-editor --lesson <папка>` — провести один урок без входа и начального экрана: так его
//!   открывает MixPilot;
//! * `mixpilot-editor --version` — версия;
//! * `mixpilot-editor --check-lessons <папка>` — открываются ли уроки этой папки: их проверяет сборка
//!   установщика;
//! * `mixpilot-editor --smoke` — проверка сборки: окно само проходит короткий сценарий и
//!   закрывается, итог уходит в стандартный вывод и в код завершения;
//! * `mixpilot-editor --unpack <запись> <копия>` — распаковать сжатую запись в WAV: так Studio
//!   запускает сама себя ([`mixpilot_editor::unpack`]).
//!
//! На Mac проект из Finder и урок из MixPilot приходят не ключами, а сообщением системы: их слушает
//! [`mixpilot_ui::mac`].

// У готовой сборки под Windows нет чёрного окна консоли.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use mixpilot_editor::app::EditorApp;
use mixpilot_editor::ask;
use mixpilot_editor::autosave::{self, Autosave};
use mixpilot_editor::dialogs::{Scripted, SystemDialogs};
use mixpilot_editor::editor::RECORD_FOLDER;
use mixpilot_editor::lesson::{prepare, Clock, LessonOptions, LessonRun, LessonSetup};
use mixpilot_editor::prefs;
use mixpilot_editor::smoke::{Outcome, Smoke};
use mixpilot_editor::studio::course::Course;
use mixpilot_editor::studio::settings::Settings;
use mixpilot_editor::studio::shell::StudioApp;
use mixpilot_editor::studio::single::{self, Ask};
use mixpilot_editor::unpack::{self, Unpacker};
use mixpilot_editor_audio::{Player, SystemInputs};
use mixpilot_editor_lesson::session::Regime;
use mixpilot_mchat::cloud::Cloud;
use mixpilot_mchat::journal::Journal;
use mixpilot_mchat::system;
use mixpilot_ui::mac;
use mixpilot_ui::os::{self, Os};
use serde_json::json;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

const TITLE: &str = "MixPilot Studio";
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Сколько может идти проверка сборки целиком. Обычно она занимает пару секунд.
const SMOKE_LIMIT: Duration = Duration::from_secs(180);
/// Журнал работы: в него пишет и обработчик внутренних ошибок. Есть только у Studio с её папкой
/// данных.
static JOURNAL: OnceLock<Arc<Journal>> = OnceLock::new();
const HELP: &str = "\
MixPilot Studio — монтаж записей и уроки по нему

  mixpilot-editor [файлы]     открыть Studio; проект (.mixproj) или записи откроются сразу
  mixpilot-editor --go <урок> открыть Studio и раскрыть в списке этот урок
  mixpilot-editor --version   показать версию
  mixpilot-editor --check-lessons <папка>   проверить, что уроки из этой папки открываются
  mixpilot-editor --smoke     проверить сборку: окно само пройдёт короткий сценарий и закроется

Один урок, без входа и начального экрана (так его открывает MixPilot):

  mixpilot-editor --lesson <папка урока>
      --regime learn|practice|exam   режим урока; без ключа его выбирают в окне
      --data <папка>                 папка данных MixPilot: кто вошёл через MChat, очередь итогов
      --students <папка>             куда класть работы и отчёты учеников
      --student \"Имя\"               имя ученика в пробном режиме (MIXPILOT_MOCK=1)";

/// Ключи урока; после каждого идёт значение.
const LESSON_KEYS: [&str; 5] = ["--lesson", "--regime", "--data", "--students", "--student"];

fn main() -> ExitCode {
    let started = Instant::now();
    if std::env::args_os().nth(1).is_some_and(|key| key == unpack::KEY) {
        return unpack::child(std::env::args_os().skip(2));
    }
    if Os::HERE == Os::MacOs {
        os::mac_keyboard();
    }
    let mut paths = Vec::new();
    let mut smoke = false;
    let mut from_setup = false;
    let mut course = None;
    let mut go = None;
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
            Some("--from-setup") => from_setup = true,
            Some("--check-lessons") => match args.next() {
                Some(dir) => course = Some(PathBuf::from(dir)),
                None => {
                    eprintln!("После ключа --check-lessons нужна папка с уроками\n\n{HELP}");
                    return ExitCode::from(2);
                }
            },
            Some("--go") => match args.next().and_then(|id| id.into_string().ok()) {
                Some(id) => go = Some(id),
                None => {
                    eprintln!("После ключа --go нужно имя урока\n\n{HELP}");
                    return ExitCode::from(2);
                }
            },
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
    // при проверках за компьютером никого нет: окно с сообщением некому закрыть
    let quiet = smoke || course.is_some();
    watch_for_panics(quiet);
    let result = if smoke {
        run_smoke()
    } else if let Some(dir) = course {
        Course::read(&dir).check().map(|list| println!("{list}"))
    } else if with_lesson {
        prepare(&lesson, &env, program_dir().as_deref(), VERSION).and_then(|setup| run_lesson(paths, setup))
    } else if !from_setup && single::being_installed() {
        message(
            Message::Note,
            "Сейчас идёт установка MixPilot Studio. Когда она закончится, откройте программу снова. После \
             обновления Studio откроется сама.",
        );
        Ok(())
    } else {
        run_studio(paths, go, started)
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why}");
            if !quiet {
                message(Message::Error, &why);
            }
            ExitCode::FAILURE
        }
    }
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// Папка с файлами программы: уроки и версия выпуска.
fn program_dir() -> Option<PathBuf> {
    os::program_files(&std::env::current_exe().ok()?)
}

/// Размер окна, если его уменьшить: ленте рядом с панелью урока нужно место.
const SIZE: [f32; 2] = [1500.0, 820.0];

/// `maximized` — открыть окно во весь экран: тогда панель урока не уходит за край небольшого экрана.
fn options(maximized: bool) -> eframe::NativeOptions {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(TITLE)
        .with_app_id("mixpilot-editor")
        .with_inner_size(SIZE)
        .with_min_inner_size([820.0, 420.0])
        .with_maximized(maximized)
        .with_drag_and_drop(true);
    // значок окна, панели задач и Alt+Tab — тот же, что у файла программы. На Mac его даёт сама
    // программа (`.app`), а пустой значит «не менять»
    let icon = match Os::HERE {
        Os::MacOs => Some(egui::IconData::default()),
        _ => mixpilot_editor::icon::window_icon(),
    };
    if let Some(icon) = icon {
        viewport = viewport.with_icon(Arc::new(icon));
    }
    eframe::NativeOptions {
        viewport,
        ..Default::default()
    }
}

/// Почему окно могло не открыться, словами для человека.
fn window_error(error: eframe::Error) -> String {
    let advice = match Os::HERE {
        Os::MacOs => "Перезагрузите Mac и откройте Studio ещё раз.",
        _ => {
            "Программе нужна графика DirectX 12 или Vulkan. Обновите драйвер видеокарты и откройте Studio ещё \
             раз."
        }
    };
    format!("Окно MixPilot Studio не открылось: {error}.\n\n{advice}")
}

/// Сжатые записи распаковывает отдельный процесс, а копии лежат в папке `dir`.
fn unpack_into(app: &mut EditorApp, dir: Option<PathBuf>) {
    if let Ok(program) = std::env::current_exe() {
        app.editor.set_unpacker(Unpacker::new(program, dir));
    }
}

/// Окно редактора со звуком, автосохранением и видом, которые человек выбрал в прошлый раз.
fn editor(cc: &eframe::CreationContext<'_>) -> EditorApp {
    // имя дорожки набирают в окне: без фокуса клавиатуры Windows пищала бы на каждую букву
    mixpilot_ui::keyboard::hold(cc);
    mac::menu(TITLE);
    let dialogs = Box::new(SystemDialogs::new(cc));
    let mut app = EditorApp::new(&cc.egui_ctx, Player::open_default(), dialogs);
    // воткнули наушники или карта пропала: звук переходит на ту, что выбрана в системе
    app.editor.follow_output(Player::open_default);
    // записи проекта, который ещё не сохраняли, лежат в «Музыке»
    let loose = system::music().map(|music| music.join(TITLE).join(RECORD_FOLDER));
    app.editor.use_inputs(Arc::new(SystemInputs), loose);
    app.remember_input(prefs::input_file(&env));
    app.editor
        .set_autosave(Autosave::new(autosave::default_dir(&env), autosave::EVERY));
    unpack_into(&mut app, unpack::default_dir(&env));
    // масштаб окна и размер текста урока — как в прошлый раз
    app.remember_view(prefs::default_file(&env), &cc.egui_ctx);
    // тема — та же, что у окна MixPilot
    app.use_theme_file(mixpilot_editor::theme::choice_file(&env), &cc.egui_ctx);
    app
}

/// Studio: вход, начальный экран, уроки и свои проекты.
fn run_studio(paths: Vec<PathBuf>, lesson: Option<String>, started: Instant) -> Result<(), String> {
    let settings = Settings::read(&env, program_dir().as_deref(), VERSION)?;
    let full = |path: PathBuf| std::path::absolute(&path).unwrap_or(path);
    let ask = Ask {
        paths: paths.into_iter().map(full).collect(),
        lesson,
    };
    let data = settings.data.clone();
    let no_data = |e: std::io::Error| format!("Папка данных {} не открылась: {e}.", data.display());
    let Some(place) = single::enter(&data).map_err(no_data)? else {
        // Studio уже открыта: просьбу выполнит она
        return single::ask(&data, &ask).map_err(no_data);
    };
    single::tell_installer();
    // связь начинает работать раньше окна: пока оно открывается, сайт уже отвечает
    let window: Arc<OnceLock<egui::Context>> = Arc::default();
    let seen = window.clone();
    let wake = move || {
        if let Some(ctx) = seen.get() {
            ctx.request_repaint();
        }
    };
    let cloud = Cloud::start(settings.cloud(), Arc::new(wake.clone()))
        .map(Arc::new)
        .map_err(|why| format!("MixPilot Studio не запустилась: {why}."))?;
    let _ = JOURNAL.set(cloud.journal());
    let asks = place.watch(wake);
    // проект из Finder и урок из MixPilot на Mac — такая же просьба, как у второго запуска
    let folder = data.clone();
    mac::listen(move |opened| {
        let _ = single::ask(&folder, &Ask::from(opened));
    });
    let updating = Arc::new(AtomicBool::new(false));
    let (link, leaving) = (cloud.clone(), updating.clone());
    let shown = eframe::run_native(
        "mixpilot-editor",
        options(true),
        Box::new(move |cc| {
            let _ = window.set(cc.egui_ctx.clone());
            let mut app = StudioApp::new(editor(cc), link, settings, leaving);
            app.set_started(started);
            app.first(ask);
            app.listen(asks);
            Ok(Box::new(app))
        }),
    )
    .map_err(window_error);
    if let Err(why) = &shown {
        cloud.log().say(why);
        cloud
            .journal()
            .fatal(json!({ "stage": "window", "message": why }));
    }
    // место освобождаем сразу: пока уходят последние итоги, Studio можно открыть снова
    drop(place);
    if let Some(cloud) = Arc::into_inner(cloud) {
        let update = updating.load(Ordering::SeqCst);
        cloud.close(if update { "update" } else { "window_closed" });
    }
    shown
}

/// Один урок, без входа и начального экрана.
fn run_lesson(paths: Vec<PathBuf>, setup: LessonSetup) -> Result<(), String> {
    mac::listen(|_| {});
    eframe::run_native(
        "mixpilot-editor",
        options(true),
        Box::new(move |cc| {
            let mut app = editor(cc);
            let wake = cc.egui_ctx.clone();
            app.set_lesson(LessonRun::new(
                setup,
                Clock::system(),
                Arc::new(move || wake.request_repaint()),
            ));
            // «Задать вопрос ИИ» в подсказках: вопросы уходят MixPilot на этом компьютере
            app.set_ask(ask::from_env(&env));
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
    // проверка проходит и пробный урок: окно того же размера, что у урока, но не во весь экран —
    // снимок окна тогда одинаков на любой машине
    eframe::run_native(
        "mixpilot-editor",
        options(false),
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
            unpack_into(&mut app, Some(dir.join("копии")));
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
        if let Some(journal) = JOURNAL.get() {
            let message = info.payload_as_str().unwrap_or("без описания");
            let place = info.location().map(|at| format!("{}:{}", at.file(), at.line()));
            journal.fatal(json!({ "name": "panic", "message": message, "stack": place }));
        }
        let path = std::env::temp_dir().join("mixpilot-editor-error.txt");
        let saved = std::fs::write(&path, format!("mixpilot-editor {VERSION}\n{info}\n")).is_ok();
        if !quiet {
            let place = if saved {
                format!("Описание ошибки сохранено в файле:\n{}", path.display())
            } else {
                format!("Ошибка: {info}")
            };
            let why = format!(
                "MixPilot Studio остановилась из-за внутренней ошибки. Несохранённые правки она копирует раз в \
                 минуту: откройте проект снова, и Studio предложит вернуть копию. Проект, который ни разу не \
                 сохраняли, она предложит сама при следующем запуске. Правки последней минуты могли \
                 пропасть.\n\n{place}"
            );
            message(Message::Error, &why);
        }
    }));
}

/// О чём сообщение: что-то сломалось или просто надо знать.
enum Message {
    Note,
    Error,
}

/// Окно с сообщением.
#[cfg(windows)]
fn message(kind: Message, text: &str) {
    let level = match kind {
        Message::Note => rfd::MessageLevel::Info,
        Message::Error => rfd::MessageLevel::Error,
    };
    rfd::MessageDialog::new()
        .set_level(level)
        .set_title(TITLE)
        .set_description(text)
        .show();
}

#[cfg(target_os = "macos")]
fn message(_kind: Message, text: &str) {
    mac::alert(TITLE, text);
}

/// Окна с сообщением на других системах нет. Ошибка уже ушла в стандартный вывод ошибок.
#[cfg(not(any(windows, target_os = "macos")))]
fn message(kind: Message, text: &str) {
    if let Message::Note = kind {
        println!("{text}");
    }
}
