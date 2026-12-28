//! Выдуманный мир чата: «сайт» отвечает по сценарию теста, а «слух» слышит служение, которое тест
//! назвал сам. Ни интернета, ни моделей проверкам не нужно.

#[path = "../../../assistant/tests/common/mod.rs"]
pub mod service;

use super::{scratch, tone};
use mixpilot_assistant::hearing::Hearing;
use mixpilot_editor::chat::hearing::{Progress, STOPPED};
use mixpilot_editor::chat::{Act, Back, Busy, Chat, Entry, World};
use mixpilot_editor::editor::Editor;
use mixpilot_mchat::ears::Ears;
use serde_json::{json, Value};
use service::Service;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Шаг ИИ в сценарии.
pub enum Step {
    /// Сказать и ждать человека.
    Say(&'static str),
    /// Сказать и попросить программу: имя инструмента и что ему передать.
    Ask(&'static str, Vec<(&'static str, Value)>),
    /// Начать говорить и замолчать, пока не остановят.
    Hang(&'static str),
    /// Не ответить: слова для человека.
    Fail(&'static str),
}

pub struct Site {
    home: PathBuf,
    script: Mutex<VecDeque<Step>>,
    /// Что получил «сайт», по порядку.
    pub asked: Mutex<Vec<Value>>,
    ears: Mutex<Ears>,
    hears: Mutex<Hearing>,
    /// Прослушивание ждёт, пока не остановят.
    pub slow: AtomicBool,
    /// Какие записи слушали.
    pub listened: Mutex<Vec<PathBuf>>,
    pub notes: Mutex<Vec<(String, Value)>>,
    /// Слова просьб можно записывать.
    pub words: AtomicBool,
}

impl Site {
    pub fn new(home: PathBuf, hears: &Service) -> Arc<Site> {
        Arc::new(Site {
            home,
            script: Mutex::default(),
            asked: Mutex::default(),
            ears: Mutex::new(Ears {
                ready: true,
                ..Ears::default()
            }),
            hears: Mutex::new(hears.hearing()),
            slow: AtomicBool::new(false),
            listened: Mutex::default(),
            notes: Mutex::default(),
            words: AtomicBool::new(false),
        })
    }

    /// Что ИИ сделает дальше.
    pub fn will(&self, steps: impl IntoIterator<Item = Step>) {
        self.script.lock().unwrap().extend(steps);
    }

    pub fn set_ears(&self, ears: Ears) {
        *self.ears.lock().unwrap() = ears;
    }

    /// Последнее, что получил «сайт».
    pub fn last_asked(&self) -> Value {
        self.asked
            .lock()
            .unwrap()
            .last()
            .cloned()
            .expect("ИИ ещё не спрашивали")
    }

    pub fn noted(&self, code: &str) -> Vec<Value> {
        let notes = self.notes.lock().unwrap();
        notes
            .iter()
            .filter(|(own, _)| own == code)
            .map(|(_, data)| data.clone())
            .collect()
    }
}

impl World for Site {
    fn step(&self, record: &Value, stop: &Arc<AtomicBool>, on: &mut dyn FnMut(Value)) -> Result<(), String> {
        self.asked.lock().unwrap().push(record.clone());
        let step = self.script.lock().unwrap().pop_front();
        let end = |stop: &str, text: &str, calls: Vec<Value>| {
            json!({ "t": "end", "stop": stop, "text": text, "calls": calls,
                    "raw": [{ "type": "text", "text": text }], "model": "claude-test", "cents": 1.5 })
        };
        match step.expect("сценарий кончился, а ИИ спрашивают ещё") {
            Step::Say(text) => {
                for word in text.split_inclusive(' ') {
                    on(json!({ "t": "text", "d": word }));
                }
                on(end("end_turn", text, Vec::new()));
                Ok(())
            }
            Step::Ask(text, calls) => {
                let count = self.asked.lock().unwrap().len();
                let calls = calls.into_iter().enumerate().map(|(n, (name, input))| {
                    json!({ "id": format!("call-{count}-{n}"), "name": name, "input": input })
                });
                on(json!({ "t": "text", "d": text }));
                on(end("tool_use", text, calls.collect()));
                Ok(())
            }
            Step::Hang(text) => {
                on(json!({ "t": "text", "d": text }));
                while !stop.load(SeqCst) {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err("остановлено".into())
            }
            Step::Fail(why) => Err(why.into()),
        }
    }

    fn ears(&self) -> Ears {
        self.ears.lock().unwrap().clone()
    }

    fn download_ears(&self) {
        self.set_ears(Ears {
            ready: true,
            ..Ears::default()
        });
    }

    fn stop_ears(&self) {
        self.set_ears(Ears::default());
    }

    fn listen(
        &self,
        wav: &Path,
        out: &Path,
        stop: &AtomicBool,
        on: &mut dyn FnMut(Progress),
    ) -> Result<(), String> {
        self.listened.lock().unwrap().push(wav.to_path_buf());
        on(Progress::Read(0.5));
        let hearing = self.hears.lock().unwrap().clone();
        on(Progress::Heard {
            seconds: hearing.seconds / 2.0,
            words: "споём первую песню".into(),
        });
        while self.slow.load(SeqCst) {
            if stop.load(SeqCst) {
                return Err(STOPPED.into());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        hearing.save(out).map_err(|e| e.to_string())
    }

    fn home(&self) -> PathBuf {
        self.home.clone()
    }

    fn note(&self, code: &str, data: Value) {
        let mut notes = self.notes.lock().unwrap();
        notes.push((code.to_string(), without_nothing(data)));
    }

    fn keeps_words(&self) -> bool {
        self.words.load(SeqCst)
    }
}

/// Пустых полей в журнале не остаётся.
fn without_nothing(value: Value) -> Value {
    match value {
        Value::Object(fields) => {
            let fields = fields.into_iter().filter(|(_, value)| !value.is_null());
            fields.map(|(key, value)| (key, without_nothing(value))).collect()
        }
        Value::Array(list) => list.into_iter().map(without_nothing).collect(),
        value => value,
    }
}

/// Чат, «сайт» и папка, где лежит запись служения `Запись.wav`.
pub struct Talks {
    pub site: Arc<Site>,
    pub chat: Chat,
    pub dir: PathBuf,
    pub wav: PathBuf,
}

/// Запись служения лежит на ленте, чат открыт.
pub fn talks(name: &str, editor: &mut Editor) -> Talks {
    let dir = scratch(name);
    let service = service::service();
    let wav = dir.join("Запись.wav");
    tone(&wav, 48_000, 1, service.end());
    let site = Site::new(dir.join("Данные"), &service);
    assert_eq!(editor.import_files(std::slice::from_ref(&wav)), 1);
    let chat = Chat::new(site.clone(), Arc::new(|| ()));
    Talks { site, chat, dir, wav }
}

impl Talks {
    /// Сказать и дождаться, пока чат всё сделает.
    pub fn say(&mut self, editor: &mut Editor, text: &str) {
        self.act(editor, Act::Say(text.into()));
    }

    pub fn act(&mut self, editor: &mut Editor, act: Act) {
        self.chat.tick(editor);
        self.chat.act(editor, act);
        self.settle(editor);
    }

    /// Ждать, пока чат не освободится.
    pub fn settle(&mut self, editor: &mut Editor) {
        self.wait(editor, |busy| busy.is_none());
    }

    pub fn wait(&mut self, editor: &mut Editor, done: impl Fn(Option<&Busy>) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            editor.tick();
            self.chat.tick(editor);
            if done(self.chat.busy().as_ref()) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "чат занят дольше минуты: {:?}",
                self.chat.busy()
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Работать, пока не выполнится условие.
    pub fn until(&mut self, editor: &mut Editor, what: &str, done: impl Fn(&Editor) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !done(editor) {
            assert!(Instant::now() < deadline, "не дождались: {what}");
            std::thread::sleep(Duration::from_millis(2));
            editor.tick();
            self.chat.tick(editor);
        }
    }

    /// Что ИИ получил в ответ на последние просьбы.
    pub fn results(&self) -> Vec<String> {
        let record = self.site.last_asked();
        let messages = record["messages"].as_array().unwrap();
        let tail = messages
            .iter()
            .rev()
            .take_while(|message| message["role"] == "tool");
        let mut texts: Vec<String> = tail
            .map(|message| message["text"].as_str().unwrap().into())
            .collect();
        texts.reverse();
        texts
    }

    /// Строки чата словами.
    pub fn shown(&self) -> Vec<String> {
        let line = |entry: &Entry| match entry {
            Entry::Person { text } => format!("Вы: {text}"),
            Entry::Ai { text } => format!("ИИ: {text}"),
            Entry::Step { text, .. } => format!("· {text}"),
            Entry::Plan => "[план]".into(),
            Entry::Trouble { text } => format!("! {text}"),
        };
        self.chat.entries().iter().map(line).collect()
    }
}

/// План маленького служения из [`service::service`]: ведущий, песня, хор, проповедь.
pub fn plan(site: &Site) -> Value {
    let map = service::map_of(&site.hears.lock().unwrap());
    let line = |seconds| service::line_at(&map, seconds);
    json!({
        "album": "Служение 1 января 2026",
        "numbers": [
            { "kind": "Ведущий", "from_line": line(6.0), "to_line": line(24.0) },
            { "kind": "Общее пение", "title": "Тихо падает на землю", "from_line": line(30.0),
              "to_line": line(66.0) },
            { "kind": "Хор", "title": "Утро наступает", "from_line": line(97.0), "to_line": line(143.0) },
            { "kind": "Слово", "title": "О доброте", "performer": "Проповедник", "from_line": line(152.0),
              "to_line": line(208.0) },
        ],
        "removed": [
            { "what": "молитва", "from_line": line(75.0), "to_line": line(89.0) },
            { "what": "объявление", "from_line": line(214.0), "to_line": line(221.0) },
        ],
    })
}

/// Имена дорожек по порядку.
pub fn tracks_of(editor: &Editor) -> Vec<String> {
    editor
        .project()
        .tracks
        .iter()
        .map(|track| track.name.clone())
        .collect()
}

pub fn last_back(chat: &Chat) -> Back {
    let step = chat.entries().iter().rev().find_map(|entry| match entry {
        Entry::Step { back, .. } => *back,
        _ => None,
    });
    step.expect("шаг, который можно отменить")
}

/// Запись послушана, план показан.
pub fn planned(name: &str, editor: &mut Editor) -> Talks {
    let mut talks = talks(name, editor);
    let plan = plan(&talks.site);
    talks.site.will([
        Step::Ask("Слушаю запись.", vec![("listen_recording", json!({}))]),
        Step::Ask("", vec![("propose_plan", plan)]),
        Step::Say("Вот план. Делать?"),
    ]);
    talks.say(editor, "Нарежь служение");
    talks
}

/// Запись нарезана.
pub fn cut(name: &str, editor: &mut Editor) -> Talks {
    let mut talks = planned(name, editor);
    talks.act(editor, Act::Cut);
    talks
}
