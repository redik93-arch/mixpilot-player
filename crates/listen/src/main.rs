//! `mixpilot-listen`: послушать запись и записать услышанное в файл.
//!
//! ```text
//! mixpilot-listen --models <папка> --out <файл> [--threads N] <запись.wav>
//! mixpilot-listen --version
//! ```
//!
//! Ход идёт в стандартный вывод строками JSON: `levels` — прочитана доля записи, `heard` — сколько
//! секунд послушано и последние слова, `done` — файл готов, `error` — не вышло и почему. Программу
//! запускает Studio и держит открытым её стандартный ввод: закрылся он — Studio больше нет или она
//! передумала, и слушать дальше незачем.

use mixpilot_assistant::hearing::Word;
use mixpilot_listen::ears::Ears;
use mixpilot_listen::models::Models;
use mixpilot_listen::run::{listen, Progress};
use mixpilot_listen::sound::Sound;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{absolute, Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

const USAGE: &str = "запуск: mixpilot-listen --models <папка> --out <файл> [--threads N] <запись.wav>";
/// Сколько последних знаков речи показывать, пока запись слушают.
const SHOWN: usize = 160;

struct Args {
    models: PathBuf,
    out: PathBuf,
    record: PathBuf,
    threads: usize,
    /// Не следить за стандартным вводом: так программу запускают из командной строки.
    alone: bool,
}

fn parse(args: impl Iterator<Item = String>) -> Result<Args, String> {
    let (mut models, mut out, mut record, mut threads, mut alone) = (None, None, None, None, false);
    let mut args = args;
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("после {arg} нет значения. {USAGE}"));
        match arg.as_str() {
            "--models" => models = Some(PathBuf::from(value()?)),
            "--out" => out = Some(PathBuf::from(value()?)),
            "--threads" => {
                let text = value()?;
                threads = Some(text.parse::<usize>().map_err(|_| format!("потоков «{text}»?"))?);
            }
            "--alone" => alone = true,
            other if other.starts_with("--") => return Err(format!("незнакомый ключ {other}. {USAGE}")),
            _ => record = Some(PathBuf::from(arg)),
        }
    }
    match (models, out, record) {
        (Some(models), Some(out), Some(record)) => Ok(Args {
            models,
            out,
            record,
            threads: threads.unwrap_or_else(default_threads),
            alone,
        }),
        _ => Err(USAGE.into()),
    }
}

/// Часть ядер остаётся звуку и окну Studio.
fn default_threads() -> usize {
    let cores = std::thread::available_parallelism().map_or(2, usize::from);
    (cores * 3 / 4).clamp(1, 12)
}

fn say(line: &Value) {
    let mut out = std::io::stdout().lock();
    // Studio закрылась — сказать некому; об этом же скажет стандартный ввод
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

/// Последние слова одной строкой.
fn last_words(words: &[Word]) -> String {
    let mut text = String::new();
    for word in words.iter().rev() {
        if text.chars().count() + word.text.chars().count() > SHOWN {
            break;
        }
        text = format!("{} {text}", word.text);
    }
    text.trim_end().to_string()
}

fn work(args: &Args) -> Result<(), String> {
    let started = Instant::now();
    let whole = |path: &Path| absolute(path).map_err(|e| format!("{}: {e}", path.display()));
    let (record, out) = (whole(&args.record)?, whole(&args.out)?);
    let sound = Sound::open(&record).map_err(|e| format!("запись не открылась: {e}"))?;
    let total = sound.seconds();
    // Библиотека моделей в Windows открывает файлы только по латинским именам, а в пути к папке может
    // стоять имя человека: из самой папки модели видны по одним своим именам
    std::env::set_current_dir(&args.models)
        .map_err(|e| format!("папка моделей {} не открылась: {e}", args.models.display()))?;
    let ears = Ears::open(&Models::new(Path::new("")))?;
    let mut told = -1.0;
    let hearing = listen(&sound, &ears, args.threads, |progress| match progress {
        Progress::Levels(done) => {
            if done - told >= 0.02 || done >= 1.0 {
                told = done;
                say(&json!({ "t": "levels", "done": done }));
            }
        }
        Progress::Heard { seconds, words } => {
            say(&json!({ "t": "heard", "seconds": seconds, "of": total, "words": last_words(&words) }));
        }
    })
    .map_err(|e| format!("запись не читается: {e}"))?;
    hearing
        .save(&out)
        .map_err(|e| format!("услышанное не записалось в {}: {e}", out.display()))?;
    say(&json!({
        "t": "done",
        "seconds": total,
        "words": hearing.words.len(),
        "took": started.elapsed().as_secs_f64(),
    }));
    Ok(())
}

fn main() -> ExitCode {
    if std::env::args().nth(1).is_some_and(|arg| arg == "--version") {
        // версии называет сама библиотека моделей: программа с ней собралась и запускается
        println!(
            "mixpilot-listen {} (sherpa-onnx {}, ONNX Runtime {})",
            env!("CARGO_PKG_VERSION"),
            sherpa_onnx::version(),
            sherpa_onnx::onnxruntime_version()
        );
        return ExitCode::SUCCESS;
    }
    let args = match parse(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(why) => {
            eprintln!("{why}");
            return ExitCode::from(2);
        }
    };
    if !args.alone {
        // тот, кто запустил программу, закрылся или передумал
        std::thread::spawn(|| {
            let mut rest = [0u8; 64];
            while matches!(std::io::stdin().read(&mut rest), Ok(n) if n > 0) {}
            std::process::exit(3);
        });
    }
    match work(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            say(&json!({ "t": "error", "message": why }));
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}
