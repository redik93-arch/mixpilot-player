//! Окно самостоятельной Studio в тестах: подставной сайт MChat, три выдуманных урока и папка данных.
//! Настоящих здесь нет только сайта, окна и звуковой карты. Вход, очередь итогов, журнал, записи и
//! обновление работают так же, как у человека.
#![allow(dead_code)]

#[path = "../../../mchat/tests/common/site.rs"]
pub mod site;

use crate::common::window::{click, Asked as Dialogs};
use crate::common::{deaf_player, harness_theme, scratch, test_theme};
use egui::Vec2;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use mixpilot_editor::app::EditorApp;
use mixpilot_editor::autosave::{self, Autosave};
use mixpilot_editor::dialogs::Scripted;
use mixpilot_editor::probe;
use mixpilot_editor::studio::settings::Settings;
use mixpilot_editor::studio::shell::{Screen, StudioApp};
use mixpilot_editor::studio::single::Ask;
use mixpilot_mchat::cloud::{Cloud, Timing};
use mixpilot_mchat::{files, media, outbox, signin};
use mixpilot_ui::os::Os;
use serde_json::{json, Value};
use site::{Answer, Asked, Site};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Версия, которая будто бы стоит на компьютере.
pub const VERSION: &str = "0.2.0";
/// Урок, запись которого лежит в хранилище, и сама запись.
pub const FAR_ID: &str = "probe-far-01";
pub const RECORDING: &str = "Материалы/Проба/raw.wav";
/// «Установщик» новой версии.
pub const SETUP: &[u8] = b"setup of the new version";

/// Человек с аккаунтом MChat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Person {
    pub id: &'static str,
    pub name: &'static str,
    pub nick: &'static str,
    /// Из этой буквы состоит его токен.
    letter: &'static str,
}

pub const ANNA: Person = Person {
    id: "7f0c5a52-9c1e-4e6b-8a53-2b7f7f0a1c22",
    name: "Анна Петрова",
    nick: "anna",
    letter: "a",
};
pub const BORIS: Person = Person {
    id: "8a1d6b63-0d2f-4f7c-9b64-3c808f1b2d33",
    name: "Борис Орлов",
    nick: "boris",
    letter: "b",
};

impl Person {
    pub fn token(self) -> String {
        format!("mxp_{}", self.letter.repeat(43))
    }

    fn user(self) -> Value {
        json!({ "id": self.id, "displayName": self.name, "username": self.nick })
    }
}

/// Что сейчас знает сайт. Меняет это тест.
#[derive(Default)]
pub struct Knows {
    /// Кто подтвердил код на своём телефоне.
    pub confirmed: Option<Person>,
    /// Чьи компьютеры отключили от аккаунта.
    pub revoked: BTreeSet<&'static str>,
    /// Кому закрыт раздел «Обучение».
    pub closed: BTreeSet<&'static str>,
    /// Открыт ли чат с ИИ и записывать ли, что в нём пишут. `None` — сайт про чат не знает.
    pub chat: Option<(bool, bool)>,
    /// Какие уроки сданы в курсе.
    pub passed: BTreeSet<String>,
    /// Какая версия выложена. `None` — та же, что стоит.
    pub release: Option<&'static str>,
    /// Записи в хранилище.
    pub recordings: Vec<(String, Vec<u8>)>,
}

/// Сайт и папка одного теста. Окно можно закрыть и открыть заново: папка данных останется.
pub struct World {
    pub site: Site,
    pub dir: PathBuf,
    knows: Arc<Mutex<Knows>>,
}

fn decoded(path: &str) -> String {
    let mut out = Vec::new();
    let mut bytes = path.bytes();
    while let Some(byte) = bytes.next() {
        if byte != b'%' {
            out.push(byte);
            continue;
        }
        let code: String = bytes.by_ref().take(2).map(char::from).collect();
        out.push(u8::from_str_radix(&code, 16).unwrap());
    }
    String::from_utf8(out).unwrap()
}

/// Ответ сайта, который знает `knows`.
fn answer(asked: &Asked, knows: &mut Knows) -> Answer {
    let name = asked.path.trim_start_matches("/api/mixpilot/v1/");
    let person = [ANNA, BORIS]
        .into_iter()
        .find(|person| person.token() == asked.token());
    match (asked.method.as_str(), name) {
        ("POST", "link/start") => Answer::json(
            200,
            json!({
                "deviceCode": "d".repeat(43),
                "userCode": "12345678",
                "verifyUrl": "https://mchat.test/link/12345678",
                "manualUrl": "https://mchat.test/link",
                "expiresIn": 600,
            }),
        ),
        ("POST", "link/poll") => match knows.confirmed.take() {
            None => Answer::json(200, json!({ "status": "pending" })),
            Some(person) => {
                knows.revoked.remove(person.id);
                Answer::json(
                    200,
                    json!({
                        "status": "approved",
                        "token": person.token(),
                        "deviceId": "device-1",
                        "user": person.user(),
                    }),
                )
            }
        },
        ("GET", "me") => match person {
            Some(person) if knows.revoked.contains(person.id) => {
                Answer::json(401, json!({ "error": "Токен не действует" }))
            }
            Some(person) if knows.closed.contains(person.id) => {
                Answer::json(403, json!({ "error": "Раздел закрыт" }))
            }
            Some(person) => {
                let done = knows.passed.contains(probe::TOUR_ID);
                Answer::json(
                    200,
                    json!({
                        "agent": knows.chat.map(|(open, _)| open),
                        "agentWords": knows.chat.map(|(_, words)| words),
                        "user": person.user(),
                        "courses": [{
                            "id": "c1", "title": "Звук с нуля", "url": "https://mchat.test/courses/c1",
                            "progress": { "done": 1 + usize::from(done), "total": 4 },
                            "practice": [{
                                "lesson": probe::TOUR_ID,
                                "courseLesson": { "id": "l1", "title": "Окно редактора" },
                                "state": if done { "passed" } else { "open" },
                            }, {
                                "lesson": probe::ID,
                                "courseLesson": { "id": "l2", "title": "Обрезка" },
                                "state": "locked",
                            }],
                        }],
                        "catalogWanted": true,
                        "catalogScope": "course",
                    }),
                )
            }
            None => Answer::json(401, json!({ "error": "Нет токена" })),
        },
        ("PUT", name) if name.starts_with("results/") => {
            let body = asked.json();
            let lesson = body["lesson"]["id"].as_str().unwrap_or_default().to_string();
            // сайт засчитывает урок по тому же правилу, что и настоящий
            let passed = body["finished"] == json!(true) && body["counts"]["fail"] == json!(0);
            let new = passed && lesson == probe::TOUR_ID && knows.passed.insert(lesson);
            Answer::json(
                200,
                json!({
                    "result": { "status": "created" },
                    "credited": { "lessons": usize::from(new), "courses": 0 },
                }),
            )
        }
        ("PUT", name) if name.starts_with("issues/") => {
            Answer::json(201, json!({ "issue": { "number": 17, "status": "created" } }))
        }
        ("GET", "/downloads/latest.json") => Answer::json(
            200,
            json!({
                "version": knows.release.unwrap_or(VERSION),
                "url": "setup.exe",
                "sha256": files::sha256_of(SETUP),
                "size": SETUP.len(),
                "notes": "- Уроки открываются быстрее",
                "page": "./",
            }),
        ),
        ("GET", "/downloads/setup.exe") => Answer::bytes(SETUP.to_vec()),
        ("GET", "/media/media.json") => {
            let list: Vec<Value> = knows
                .recordings
                .iter()
                .map(|(path, bytes)| {
                    json!({ "path": path, "size": bytes.len(), "sha256": files::sha256_of(bytes) })
                })
                .collect();
            Answer::json(200, json!({ "files": list }))
        }
        ("GET", path) if path.starts_with("/media/") => {
            let path = decoded(path.trim_start_matches("/media/"));
            match knows.recordings.iter().find(|(known, _)| *known == path) {
                Some((_, bytes)) => Answer::bytes(bytes.clone()),
                None => Answer::status(404),
            }
        }
        _ => Answer::json(200, json!({ "accepted": 0 })),
    }
}

impl World {
    /// Сайт, на котором всё получается, и три урока: подсказками (9.1), панелью (9.2) и с записью
    /// из хранилища (9.3).
    pub fn new(name: &str) -> World {
        let dir = scratch(&format!("studio-{name}"));
        let lessons = dir.join("lessons");
        probe::write_tour(&lessons).unwrap();
        probe::write(&lessons).unwrap();
        far_lesson(&lessons);
        let wav = dir.join("raw.wav");
        probe::write_tone(&wav, 1).unwrap();
        let recording = std::fs::read(&wav).unwrap();
        std::fs::remove_file(wav).unwrap();
        let knows = Arc::new(Mutex::new(Knows {
            recordings: vec![(RECORDING.into(), recording)],
            ..Knows::default()
        }));
        let told = knows.clone();
        World {
            site: Site::new(move |asked| answer(asked, &mut told.lock().unwrap())),
            dir,
            knows,
        }
    }

    pub fn data(&self) -> PathBuf {
        self.dir.join("data")
    }

    /// Папка данных MixPilot: здесь её искала бы Studio в этой системе.
    pub fn mixpilot(&self) -> PathBuf {
        let programs = match Os::HERE {
            Os::MacOs => self.dir.join("Library").join("Application Support"),
            _ => self.dir.join("ProgramData"),
        };
        programs.join("MixPilot")
    }

    /// Папка копий несохранённых проектов.
    pub fn copies(&self) -> PathBuf {
        self.dir.join("copies")
    }

    /// Сказать сайту новое.
    pub fn tell(&self, change: impl FnOnce(&mut Knows)) {
        change(&mut self.knows.lock().unwrap());
    }

    pub fn settings(&self) -> Settings {
        let env = |name: &str| {
            Some(match name {
                "MIXPILOT_STUDIO_DATA" => self.data().display().to_string(),
                "MIXPILOT_STUDIO_LESSONS" => self.dir.join("lessons").display().to_string(),
                "MIXPILOT_STUDIO_MCHAT_URL" => self.site.url.clone(),
                "MIXPILOT_STUDIO_UPDATE_URL" => format!("{}/downloads/latest.json", self.site.url),
                "MIXPILOT_STUDIO_MEDIA_URL" => format!("{}/media/", self.site.url),
                "ProgramData" => self.dir.join("ProgramData").display().to_string(),
                "HOME" => self.dir.display().to_string(),
                _ => return None,
            })
        };
        Settings::read(&env, None, VERSION).unwrap()
    }

    /// Окно Studio. `answers` — что «выбрали» в окнах выбора файла, по порядку.
    pub fn open(&self, answers: Vec<PathBuf>) -> StudioWindow {
        self.open_sized(answers, Vec2::new(1280.0, 760.0), 1.0)
    }

    pub fn open_sized(&self, answers: Vec<PathBuf>, size: Vec2, scale: f32) -> StudioWindow {
        self.build(self.settings(), answers, size, scale)
    }

    /// Окно Studio с другими настройками.
    pub fn build(&self, settings: Settings, answers: Vec<PathBuf>, size: Vec2, scale: f32) -> StudioWindow {
        let mut config = settings.cloud();
        config.timing = quick();
        let cloud = Arc::new(Cloud::start(config, Arc::new(|| {})).unwrap());
        let dialogs = Scripted::new(answers);
        let asked = dialogs.asked.clone();
        let updating = Arc::new(AtomicBool::new(false));
        let opened: Rc<RefCell<Vec<PathBuf>>> = Rc::default();
        let installed: Rc<RefCell<Vec<PathBuf>>> = Rc::default();
        let (asks, heard) = channel();
        let copies = self.copies();
        let (seen, started, leaving) = (opened.clone(), installed.clone(), updating.clone());
        let mut harness = Harness::builder()
            .with_size(size)
            .with_pixels_per_point(scale)
            .with_theme(harness_theme())
            .build_eframe(move |cc| {
                let mut editor = EditorApp::new(&cc.egui_ctx, deaf_player(), Box::new(dialogs));
                editor.set_theme(test_theme(), &cc.egui_ctx);
                editor
                    .editor
                    .set_autosave(Autosave::new(Some(copies), autosave::EVERY));
                let mut app = StudioApp::new(editor, cloud, settings, leaving);
                app.set_opener(Box::new(move |path| seen.borrow_mut().push(path.to_path_buf())));
                app.set_installer(Box::new(move |setup, _log| {
                    started.borrow_mut().push(setup.to_path_buf());
                    Ok(())
                }));
                app.listen(heard);
                app
            });
        harness.run_steps(2);
        StudioWindow {
            harness,
            opened,
            asked,
            updating,
            installed,
            asks,
        }
    }

    /// Войти за `person` с экрана входа: получить код и подтвердить его.
    pub fn sign_in(&self, window: &mut StudioWindow, person: Person) {
        self.sign_in_to(window, person, Screen::Home);
    }

    /// То же, когда после входа откроется экран `then`.
    pub fn sign_in_to(&self, window: &mut StudioWindow, person: Person, then: Screen) {
        let harness = &mut window.harness;
        let button = [
            "Войти через MChat",
            "Меня нет в списке — войти через MChat",
            "Получить новый код",
        ]
        .into_iter()
        .find(|label| harness.query_by_label(label).is_some())
        .expect("на экране входа есть кнопка входа");
        click(harness, button);
        wait(harness, "код на экране", |harness| {
            shown(harness, "Код входа 1234-5678")
        });
        self.tell(|knows| knows.confirmed = Some(person));
        wait(harness, "экран после входа", |harness| {
            harness.state().screen() == then
        });
    }

    /// Открыть окно и войти.
    pub fn home(&self, person: Person) -> StudioWindow {
        self.home_with(person, Vec::new())
    }

    pub fn home_with(&self, person: Person, answers: Vec<PathBuf>) -> StudioWindow {
        let mut window = self.open(answers);
        self.sign_in(&mut window, person);
        window
    }

    /// Журнал работы, как он записан на диск.
    pub fn journal(&self) -> String {
        let dir = self.data().join("logs").join("events");
        files::names(&dir)
            .iter()
            .filter(|name| name.ends_with(".jsonl"))
            .map(|name| std::fs::read_to_string(dir.join(name)).unwrap())
            .collect()
    }
}

/// Паузы связи, короткие, чтобы тест не ждал.
fn quick() -> Timing {
    let quick = Duration::from_millis(50);
    Timing {
        outbox: outbox::Timing {
            scan: quick,
            pauses: vec![quick * 4],
            delays: vec![quick],
        },
        sign_in: signin::Timing {
            poll_wait_s: 0,
            retry: quick,
            // на начальном экране сайт спрашивают заново каждый раз
            verify_every: Duration::ZERO,
        },
        media: media::Timing::default(),
        journal_first: Duration::from_millis(200),
        // очередного раза ни один тест не дождётся
        journal_every: Duration::from_secs(600),
        journal_soon: quick,
        journal_rest: quick,
        beat: quick,
        flush: Duration::from_secs(3),
    }
}

/// Урок, запись которого лежит в хранилище.
fn far_lesson(lessons: &Path) {
    let dir = lessons.join(FAR_ID);
    std::fs::create_dir_all(&dir).unwrap();
    let text = format!(
        "version: 2\nkind: editor\nid: {FAR_ID}\ntitle: Урок с большой записью\n\
         description: Запись к этому уроку скачивается отдельно.\nmodule: Записи\norder: 9.3\n\
         material: ../../{RECORDING}\ntemplate: template.mixproj\nsteps:\n  - id: listen\n    \
         title: Послушай\n    text: Нажми пробел.\n"
    );
    std::fs::write(dir.join("lesson.yaml"), text).unwrap();
}

pub type Studio = Harness<'static, StudioApp>;

pub struct StudioWindow {
    pub harness: Studio,
    /// Что окно просило открыть в системе: отчёт, страницу сайта.
    pub opened: Rc<RefCell<Vec<PathBuf>>>,
    /// Какие окна выбора файла открывались.
    pub asked: Dialogs,
    /// Программа закрывается ради обновления.
    pub updating: Arc<AtomicBool>,
    /// Какие установщики запускались.
    pub installed: Rc<RefCell<Vec<PathBuf>>>,
    asks: Sender<Ask>,
}

impl StudioWindow {
    /// Программу запустили ещё раз с файлами `paths` или уроком `lesson`.
    pub fn second_start(&mut self, paths: Vec<PathBuf>, lesson: Option<&str>) {
        let ask = Ask {
            paths,
            lesson: lesson.map(str::to_string),
        };
        self.asks.send(ask).unwrap();
        self.harness.run_steps(3);
    }
}

pub fn shown(harness: &Studio, label: &str) -> bool {
    harness.query_all_by_label(label).next().is_some()
}

/// Есть ли на экране текст, в котором встречается `part`.
pub fn says(harness: &Studio, part: &str) -> bool {
    harness.query_all_by_label_contains(part).next().is_some()
}

/// Всё, что написано на экране: для сообщения о том, чего не дождались.
pub fn words(harness: &Studio) -> String {
    let nodes = harness.root().children_recursive();
    // у подписей текст лежит в значении, у кнопок — в названии
    let labels = nodes.filter_map(|node| {
        let node = node.accesskit_node();
        node.label().or_else(|| node.value())
    });
    labels
        .filter(|label| !label.trim().is_empty())
        .collect::<Vec<_>>()
        .join(" | ")
}

/// Рисовать окно, пока не выполнится условие: сайт отвечает в своём потоке.
#[track_caller]
pub fn wait(harness: &mut Studio, what: &str, ready: impl Fn(&Studio) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        harness.run_steps(1);
        if ready(harness) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "не дождались: {what}\nна экране: {}",
            words(harness)
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    harness.run_steps(2);
}

/// Дать редактору достроить волну и урок.
pub fn settle(harness: &mut Studio) {
    wait(harness, "редактор освободился", |harness| {
        let app = &harness.state().app;
        !app.editor.busy() && app.lesson().is_none_or(|run| !run.busy())
    });
}
