//! Чат с ИИ на своих записях, без окна: какой план предложит ИИ, где встанут края номеров, сколько это
//! идёт и стоит. Так сравнивают модели и правила на записях, у которых уже есть монтаж.
//!
//! ```text
//! cargo run --release -p mixpilot-editor --example chat_check -- <папка итогов> [--hear] <запись>…
//! ```
//!
//! Записи только читаются, всё остальное ложится в папку итогов: услышанное, проект с нарезкой и
//! `<запись>.json` с номерами, разговором и ценой. Второй раз ту же запись не слушают. С ключом `--hear`
//! запись только слушается, без ИИ и без входа.
//!
//! Вход в MChat и модели слуха — те же, что у Studio на этом компьютере; моделей нет — они скачаются. Чат
//! должен быть включён тому, кто вошёл. Остальное называют переменные окружения:
//!
//! * `MIXPILOT_LISTEN` — программа, которая слушает (`mixpilot-listen`);
//! * `CHAT_SAY` — что сказать ИИ, по реплике на строку;
//! * `CHAT_MODEL` и `CHAT_EFFORT` — чем отвечать, если сайт даёт выбрать;
//! * `CHAT_RULES` — файл с поправками к правилам: они уходят вместе с просьбой, и пробовать их можно, не
//!   меняя сайт.

use mixpilot_assistant::map::clock;
use mixpilot_editor::chat::hearing::{self, Helper, News, Progress, Shelf, Wanted};
use mixpilot_editor::chat::{Act, Busy, Chat, Entry, World};
use mixpilot_editor::editor::Editor;
use mixpilot_editor::studio::settings::Settings;
use mixpilot_editor_audio::Player;
use mixpilot_mchat::account::Store;
use mixpilot_mchat::api::{self, Api};
use mixpilot_mchat::ears::{self, Ears, EarsSync, Phase};
use mixpilot_mchat::journal::Journal;
use mixpilot_mchat::log::Log;
use mixpilot_mchat::media::Timing;
use mixpilot_mchat::scrub::Scrubber;
use mixpilot_mchat::{agent, install};
use serde_json::{json, Value};
use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use tokio::runtime::Runtime;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const RATE: u32 = 48_000;
/// Что говорит человек, если не сказано иначе.
const SAY: &str = "Нарежь служение на номера. Вопросов не задавай, решай сам.";

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let mut args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let only_hear = args.iter().any(|arg| arg == Path::new("--hear"));
    args.retain(|arg| arg != Path::new("--hear"));
    let [out, records @ ..] = args.as_slice() else {
        return Err("нужны папка итогов и записи".into());
    };
    std::fs::create_dir_all(out)?;
    let out = std::path::absolute(out)?;
    let site = Arc::new(Site::open(&out)?);
    site.get_ears()?;
    let mut says: Vec<String> = env("CHAT_SAY")
        .unwrap_or(SAY.into())
        .lines()
        .map(String::from)
        .collect();
    if let Some(file) = env("CHAT_RULES") {
        let rules = std::fs::read_to_string(&file).map_err(|e| format!("{file}: {e}"))?;
        says[0] = format!("{}\n\nПоправки к правилам:\n{}", says[0], rules.trim());
    }
    for record in records {
        let name = record.file_stem().unwrap_or_default().to_string_lossy();
        println!("== {name}");
        if only_hear {
            hear(&site, &out, record)?;
            continue;
        }
        let result = check(&site, &out, &name, record, &says)?;
        std::fs::write(
            out.join(format!("{name}.json")),
            serde_json::to_string_pretty(&result)?,
        )?;
    }
    Ok(())
}

/// Редактор, в котором запись уже лежит на ленте. Сжатая сначала распаковывается.
fn open(record: &Path) -> Result<Editor, Box<dyn Error>> {
    let mut editor = Editor::new(Player::new(RATE).0);
    editor.import_files(&[record.to_path_buf()]);
    while editor.importing() {
        editor.tick();
        std::thread::sleep(Duration::from_millis(20));
    }
    if editor.project().sources.is_empty() {
        return Err(format!("{} не открылась", record.display()).into());
    }
    Ok(editor)
}

/// Только послушать запись.
fn hear(site: &Site, out: &Path, record: &Path) -> Result<(), Box<dyn Error>> {
    let editor = open(record)?;
    let wanted = editor.project().sources.iter().filter_map(|source| {
        Some(Wanted {
            source: source.id,
            path: source.path.clone().into(),
            sound: editor.file_of(source.id)?.path().to_path_buf(),
            seconds: source.frames as f64 / f64::from(source.sample_rate.max(1)),
        })
    });
    let wanted: Vec<Wanted> = wanted.collect();
    let shelf = Shelf {
        folders: vec![out.join(hearing::FOLDER)],
    };
    let mut result = Err("запись не открылась".to_string());
    if !wanted.is_empty() {
        hearing::hear(site, &shelf, &wanted, &AtomicBool::new(false), &mut |news| {
            if let News::End(end) = news {
                result = end;
            }
        });
    }
    for known in result? {
        let heard = &known.hearing;
        println!("  {}, слов {}", clock(heard.seconds), heard.words.len());
    }
    Ok(())
}

/// Одна запись: разговор до плана и нарезка по нему.
fn check(
    site: &Arc<Site>,
    out: &Path,
    name: &str,
    record: &Path,
    says: &[String],
) -> Result<Value, Box<dyn Error>> {
    let mut editor = open(record)?;
    // у проекта с файлом всё ложится рядом с ним, а не рядом с записью
    if !editor.save_as(&out.join(format!("{name}.mixproj"))) {
        return Err("проект не сохранился".into());
    }
    let started = Instant::now();
    let mut chat = Chat::new(site.clone(), Arc::new(|| {}));
    // чат узнаёт, что за проект открыт
    chat.tick(&mut editor);
    for say in says {
        chat.act(&mut editor, Act::Say(say.clone()));
        while let Some(busy) = chat.busy() {
            if matches!(busy, Busy::Ears(_)) {
                return Err("модели слуха пропали с диска".into());
            }
            chat.tick(&mut editor);
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    let talked = started.elapsed().as_secs_f64();
    if chat.card().is_some_and(|card| !card.cut) {
        chat.act(&mut editor, Act::Cut);
    }
    editor.save();

    for entry in chat.entries() {
        match entry {
            Entry::Person { text } => println!("Вы: {text}"),
            Entry::Ai { text } => println!("ИИ: {text}"),
            Entry::Step { text, .. } => println!("· {text}"),
            Entry::Trouble { text } => println!("! {text}"),
            Entry::Plan => {}
        }
    }
    let mut numbers = Vec::new();
    if let Some(card) = chat.card() {
        // номера стоят на своих дорожках, по порядку, и на своих местах записи
        for (row, track) in card.rows.iter().zip(&editor.project().tracks) {
            let from = track.items.iter().map(|item| item.pos.as_secs_f64());
            let to = track.items.iter().map(|item| item.end().as_secs_f64());
            let (from, to) = (from.fold(f64::MAX, f64::min), to.fold(0.0, f64::max));
            println!("  {}–{}  {} {}", clock(from), clock(to), row.kind, row.title);
            numbers.push(json!({
                "kind": row.kind, "title": row.title, "performer": row.performer, "from": from, "to": to,
            }));
        }
        println!("  убрано: {}", card.rest);
    }
    let steps = std::mem::take(&mut *site.steps());
    println!(
        "номеров {}, шагов {}, {talked:.0} с, {:.1} цента",
        numbers.len(),
        steps.len(),
        chat.cents()
    );
    Ok(json!({
        "recording": name,
        "seconds": talked,
        "cents": chat.cents(),
        "steps": steps,
        "numbers": numbers,
        "talk": chat.entries(),
    }))
}

/// Сайт от имени человека, который вошёл в Studio на этом компьютере, и слух.
struct Site {
    api: Api,
    token: Option<String>,
    log: Log,
    runtime: Runtime,
    helper: Helper,
    ears: Arc<EarsSync>,
    out: PathBuf,
    /// Шаги разговора: сколько шёл каждый, что спросил ИИ и чего это стоило.
    steps: Mutex<Vec<Value>>,
}

impl Site {
    fn open(out: &Path) -> Result<Site, Box<dyn Error>> {
        let settings = Settings::read(&env, None, VERSION)?;
        let account = Store::open(&settings.data, Arc::new(Log::nowhere()));
        let person = account.current();
        let id = install::ensure(&settings.data)?;
        // журнал у проверки свой: в журнал Studio, который уходит в MChat, она не попадает
        let journal = Journal::open(out.join("logs"), VERSION, Scrubber::new(&[], None, None));
        Ok(Site {
            api: Api::new(api::client(), settings.site.clone(), &id, VERSION),
            token: person.and_then(|person| account.token(&person.user_id)),
            log: Log::nowhere(),
            runtime: tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?,
            helper: Helper::here(&env),
            ears: EarsSync::new(
                api::client(),
                &settings.data,
                ears::parts(),
                Arc::new(Log::nowhere()),
                Arc::new(journal),
                Timing::default(),
                Arc::new(|| {}),
            ),
            out: out.to_path_buf(),
            steps: Mutex::default(),
        })
    }

    /// Скачать модели слуха, если их ещё нет.
    fn get_ears(&self) -> Result<(), String> {
        let started = Instant::now();
        self.download_ears();
        while !self.ears().ready {
            std::thread::sleep(Duration::from_millis(500));
            let ears = self.ears();
            if ears.phase == Phase::Idle && !ears.ready {
                return Err(format!("слух не скачался: {}", ears.error));
            }
        }
        println!("слух на месте, {:.0} с", started.elapsed().as_secs_f64());
        Ok(())
    }

    fn steps(&self) -> std::sync::MutexGuard<'_, Vec<Value>> {
        self.steps.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl World for Site {
    fn step(&self, record: &Value, stop: &Arc<AtomicBool>, on: &mut dyn FnMut(Value)) -> Result<(), String> {
        let mut record = record.clone();
        for (key, name) in [("model", "CHAT_MODEL"), ("effort", "CHAT_EFFORT")] {
            if let Some(value) = env(name) {
                record[key] = json!(value);
            }
        }
        let started = Instant::now();
        let mut events = Vec::new();
        let mut keep = |event| events.push(event);
        let token = self.token.clone();
        let step = agent::step(&self.api, token, &record, stop, &self.log, &mut keep);
        let result = self.runtime.block_on(step);
        for event in events {
            if event["t"] == "end" {
                let calls = event["calls"].as_array().into_iter().flatten();
                let step = json!({
                    "seconds": started.elapsed().as_secs_f64(),
                    "calls": calls.map(|call| call["name"].clone()).collect::<Vec<_>>(),
                    "model": event["model"], "usage": event["usage"], "cents": event["cents"],
                });
                println!("  шаг: {step}");
                self.steps().push(step);
            }
            on(event);
        }
        result
    }

    fn ears(&self) -> Ears {
        self.ears.view()
    }

    fn download_ears(&self) {
        let _inside = self.runtime.enter();
        self.ears.start();
    }

    fn stop_ears(&self) {
        self.ears.stop();
    }

    fn listen(
        &self,
        wav: &Path,
        out: &Path,
        stop: &AtomicBool,
        on: &mut dyn FnMut(Progress),
    ) -> Result<(), String> {
        let started = Instant::now();
        let result = self.helper.listen(self.ears.dir(), wav, out, stop, on);
        println!("  послушано за {:.0} с", started.elapsed().as_secs_f64());
        result
    }

    fn home(&self) -> PathBuf {
        self.out.clone()
    }

    fn note(&self, _: &str, _: Value) {}
}
