//! Чат с ИИ в окне: поле, карточка плана, кнопки и место панели. ИИ в проверках играет сценарий.

mod common;

use common::site::service::{line_at, map_of, Service};
use common::site::{plan, tracks_of, Site, Step};
use common::window::{click, key, settle, type_text, Window, CTRL};
use common::{deaf_player, harness_theme, scratch, test_theme, tone};
use egui::{Key, Modifiers, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use mixpilot_editor::app::EditorApp;
use mixpilot_editor::chat::{Act, Busy, Chat, Entry};
use mixpilot_editor::dialogs::Scripted;
use mixpilot_editor::theme;
use mixpilot_mchat::ears::{Ears, Phase};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::SeqCst;
use std::sync::Arc;
use std::time::{Duration, Instant};

struct Talking {
    harness: Window,
    site: Arc<Site>,
    dir: PathBuf,
}

/// Имя проекта, которое «выбирают» в окне сохранения.
const PROJECT: &str = "Служение.mixproj";

/// Окно с записью `service` на ленте и чатом, у которого ИИ играет сценарий.
fn talking(name: &str, service: &Service, size: Vec2, scale: f32) -> Talking {
    let dir = scratch(name);
    let project = dir.join(PROJECT);
    let wav = dir.join("Служение 17 мая.wav");
    tone(&wav, 8000, 1, service.end());
    let site = Site::new(dir.join("Данные"), service);
    let world = site.clone();
    let mut harness = Harness::builder()
        .with_size(size)
        .with_pixels_per_point(scale)
        .with_theme(harness_theme())
        .build_eframe(|cc| {
            let dialogs = Scripted::new(vec![project]);
            let mut app = EditorApp::new(&cc.egui_ctx, deaf_player(), Box::new(dialogs));
            app.set_theme(test_theme(), &cc.egui_ctx);
            let wake = cc.egui_ctx.clone();
            app.set_chat(Some(Chat::new(world, Arc::new(move || wake.request_repaint()))));
            app
        });
    assert_eq!(harness.state_mut().editor.import_files(&[wav]), 1);
    settle(&mut harness);
    Talking { harness, site, dir }
}

impl Talking {
    fn small(name: &str) -> Talking {
        talking(
            name,
            &common::site::service::service(),
            Vec2::new(1280.0, 760.0),
            1.0,
        )
    }

    fn wait(&mut self, done: impl Fn(Option<Busy>) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !done(self.harness.state().chat().unwrap().busy()) {
            assert!(Instant::now() < deadline, "чат занят дольше минуты");
            std::thread::sleep(Duration::from_millis(2));
            self.harness.run_steps(1);
        }
        self.harness.run_steps(3);
    }

    /// Дождаться, пока чат всё сделает.
    fn rest(&mut self) {
        self.wait(|busy| busy.is_none());
        settle(&mut self.harness);
    }

    fn will_plan(&self, plan: Value) {
        self.site.will([
            Step::Ask("Слушаю запись.", vec![("listen_recording", json!({}))]),
            Step::Ask("", vec![("propose_plan", plan)]),
            Step::Say("Нашёл всё, кроме имени проповедника. Кто говорит слово «О доброте»?"),
        ]);
    }

    fn chat(&self) -> &Chat {
        self.harness.state().chat().unwrap()
    }
}

#[test]
fn a_wish_is_typed_and_the_plan_is_cut_with_a_button() {
    let mut talking = Talking::small("chat-window");
    talking.will_plan(plan(&talking.site));
    // Shift+Enter — новая строка, Enter — отправить
    talking.harness.get_by_label("Напишите, что сделать").click();
    talking.harness.run_steps(2);
    type_text(&mut talking.harness, "Нарежь служение");
    key(&mut talking.harness, Modifiers::SHIFT, Key::Enter);
    type_text(&mut talking.harness, "молитвы убери");
    assert!(talking.chat().entries().is_empty());
    key(&mut talking.harness, Modifiers::NONE, Key::Enter);
    talking.rest();
    let first = talking.chat().entries()[0].clone();
    assert_eq!(
        first,
        Entry::Person {
            text: "Нарежь служение\nмолитвы убери".into()
        }
    );

    // щелчок по строке плана играет номер и показывает его дорожку
    assert!(talking
        .harness
        .query_by_label("Номер 1: Ведущий, 00:24")
        .is_some());
    let row = "Номер 3: Хор Утро наступает, 00:54";
    click(&mut talking.harness, row);
    let id = talking.chat().card().unwrap().rows[2].id;
    assert_eq!(talking.chat().playing(), Some(id));
    assert!(talking.harness.state().editor.playing());
    // пока он играет, его участок подписан на линейке
    assert!(talking.harness.query_by_label("Играет 03 Хор").is_some());
    click(&mut talking.harness, "Остановить");
    assert!(!talking.harness.state().editor.playing());
    assert!(talking.harness.query_by_label("Играет 03 Хор").is_none());

    click(&mut talking.harness, "Да, делай");
    talking.rest();
    assert_eq!(tracks_of(&talking.harness.state().editor).len(), 5);
    assert!(talking.harness.query_by_label("Да, делай").is_none());
    assert!(talking.harness.query_by_label("Сделать mp3").is_some());
    // «Отменить» есть и наверху окна: у чата она справа
    let undo = talking
        .harness
        .get_all_by_label("Отменить")
        .max_by(|a, b| a.rect().left().total_cmp(&b.rect().left()));
    undo.unwrap().click();
    talking.harness.run_steps(3);
    assert_eq!(tracks_of(&talking.harness.state().editor).len(), 1);
}

#[test]
fn files_are_made_and_their_folder_opens() {
    let mut talking = Talking::small("chat-window-files");
    let opened: std::rc::Rc<std::cell::RefCell<Vec<PathBuf>>> = Default::default();
    let seen = opened.clone();
    talking
        .harness
        .state_mut()
        .set_opener(Box::new(move |path: &Path| seen.borrow_mut().push(path.into())));
    let mut short = plan(&talking.site);
    short["numbers"].as_array_mut().unwrap().truncate(1);
    talking.will_plan(short);
    talking.harness.state_mut().chat_act(Act::Say("Нарежь".into()));
    talking.rest();
    click(&mut talking.harness, "Да, делай");
    // картинка, которую бросили в окно, — обложка, а не запись
    let cover = talking.dir.join("обложка.png");
    image::RgbImage::from_pixel(64, 64, image::Rgb([20, 120, 200]))
        .save(&cover)
        .unwrap();
    talking
        .harness
        .input_mut()
        .dropped_files
        .push(Arc::new(Dropped(cover.clone())));
    talking.harness.run_steps(3);
    assert_eq!(talking.chat().cover(), Some(cover.as_path()));
    assert!(talking.harness.query_by_label("Обложка: обложка.png").is_some());

    click(&mut talking.harness, "Сделать mp3");
    talking.rest();
    click(&mut talking.harness, "Открыть папку");
    assert_eq!(
        opened.borrow().as_slice(),
        [talking.dir.join("Служение 1 января 2026")]
    );
}

#[test]
fn ears_ask_before_they_download() {
    let mut talking = Talking::small("chat-window-ears");
    talking.site.set_ears(Ears {
        need: 243_000_000,
        ..Ears::default()
    });
    talking.will_plan(plan(&talking.site));
    click(&mut talking.harness, "Нарежь служение на номера");
    talking.wait(|busy| matches!(busy, Some(Busy::Ears(_))));
    let text =
        "Чтобы слушать записи, Studio скачает слух: 243 МБ, один раз. Дальше он работает без интернета, а \
                записи остаются на этом компьютере.";
    assert!(talking.harness.query_by_label(text).is_some());
    click(&mut talking.harness, "Скачать");
    talking.rest();
    assert_eq!(talking.chat().card().unwrap().rows.len(), 4);
}

#[test]
fn the_panel_comes_and_goes() {
    let mut talking = Talking::small("chat-window-panel");
    let shown = |talking: &Talking| talking.harness.query_by_label("Напишите, что сделать").is_some();
    assert!(shown(&talking));
    key(&mut talking.harness, CTRL, Key::L);
    assert!(!shown(&talking));
    click(&mut talking.harness, "Чат");
    assert!(shown(&talking));
    // открытый кнопкой чат сразу ждёт слов
    type_text(&mut talking.harness, "Привет");
    talking.site.will([Step::Say("Здравствуйте!")]);
    key(&mut talking.harness, Modifiers::NONE, Key::Enter);
    talking.rest();
    assert!(talking.harness.query_by_label("Здравствуйте!").is_some());
    click(&mut talking.harness, "Убрать чат");
    assert!(!shown(&talking));

    // кому чат не открыт, тот о нём и не узнает
    talking.harness.state_mut().set_chat(None);
    talking.harness.run_steps(2);
    assert!(talking.harness.query_by_label("Чат").is_none());
    key(&mut talking.harness, CTRL, Key::L);
    assert!(!shown(&talking));
}

#[test]
fn the_last_words_stay_in_view() {
    let mut talking = Talking::small("chat-window-scroll");
    talking.will_plan(plan(&talking.site));
    talking.harness.state_mut().chat_act(Act::Say("Нарежь".into()));
    talking.rest();
    // последнее сказанное стоит над кнопками, а не под ними
    let in_view = |talking: &Talking| {
        let last = talking.harness.get_by_label_contains("Кто говорит слово").rect();
        let foot = talking.harness.get_by_label("Да, делай").rect();
        assert!(
            last.top() > 60.0 && last.bottom() <= foot.top(),
            "{last:?} и кнопки {foot:?}"
        );
    };
    in_view(&talking);
    talking.harness.set_size(Vec2::new(1280.0, 520.0));
    settle(&mut talking.harness);
    in_view(&talking);

    // из проекта без файла вышли и согласились его сохранить: разговор сохранился вместе с ним и,
    // когда проект открыли снова, показан с конца
    key(&mut talking.harness, CTRL, Key::N);
    click(&mut talking.harness, "Сохранить");
    settle(&mut talking.harness);
    assert!(talking.chat().entries().is_empty());
    let project = talking.dir.join(PROJECT);
    assert!(talking.harness.state_mut().editor.open_project(&project));
    settle(&mut talking.harness);
    in_view(&talking);

    // человек читает начало, но на новую просьбу разговор показывает конец
    let above = Vec2::new(0.0, 2000.0);
    let middle = egui::pos2(1100.0, 200.0);
    talking.harness.hover_at(middle);
    talking.harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: above,
        modifiers: Modifiers::NONE,
        source: egui::MouseWheelSource::Unknown,
        phase: egui::TouchPhase::Move,
    });
    settle(&mut talking.harness);
    let first = talking.harness.get_by_label("Слушаю запись.").rect();
    assert!(first.top() > 60.0, "видно начало: {first:?}");
    talking
        .site
        .will([Step::Say("Хорошо. Кто говорит слово «О терпении»?")]);
    talking
        .harness
        .state_mut()
        .chat_act(Act::Say("Проповедник".into()));
    talking.rest();
    let last = talking.harness.get_by_label_contains("О терпении").rect();
    let foot = talking.harness.get_by_label("Да, делай").rect();
    assert!(last.top() > 60.0 && last.bottom() <= foot.top(), "{last:?}");
}

/// Файл, который бросили в окно.
#[derive(Debug)]
struct Dropped(PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

// ---- снимки ----

/// Служение подлиннее: на нём видно, как смотрится настоящий план.
fn long_service() -> (Service, Value) {
    let many = |words: &str, times: usize| vec![words; times].join(" ");
    let talk = "Сегодня поговорим о доброте. Доброе слово дорого стоит. Вот и всё, что я хотел сказать.";
    let mut service = Service::new().quiet(6.0);
    let numbers = [
        (
            "Ведущий",
            "",
            "",
            40.0,
            "Добрый день, дорогие друзья. Рады видеть вас сегодня на нашем собрании.",
        ),
        (
            "Общее пение",
            "Тихо падает на землю первый белый снег",
            "",
            210.0,
            "Тихо падает на землю первый белый снег",
        ),
        (
            "Стих",
            "Осенний сад",
            "Гостья",
            95.0,
            "Осенний сад стоит в тумане и ждёт зимы",
        ),
        (
            "Хор",
            "Утро наступает, солнце над рекой встаёт",
            "",
            245.0,
            "Утро наступает солнце над рекой встаёт",
        ),
        ("Слово", "О доброте", "", 978.0, talk),
        (
            "Детская страничка",
            "Про ёжика",
            "",
            260.0,
            "Жил на опушке ёжик и собирал на зиму листья",
        ),
        (
            "Пение",
            "Дорога домой",
            "Дуэт",
            200.0,
            "Дорога домой светла и легка",
        ),
        ("Слово", "О терпении", "Гость", 1320.0, talk),
        (
            "Общее пение",
            "Вечерний свет",
            "",
            180.0,
            "Вечерний свет над полем догорает",
        ),
    ];
    let mut said = Vec::new();
    for (n, (kind, title, performer, seconds, words)) in numbers.into_iter().enumerate() {
        let from = service.end();
        let words = many(words, (seconds / 14.0) as usize + 1);
        let sung = kind.contains("пение") || kind == "Пение" || kind == "Хор";
        service = if sung {
            service.singing(seconds, &words)
        } else {
            service.speech(seconds, 1 + n % 5, &words)
        };
        said.push((kind, title, performer, from + 1.0, service.end() - 1.0));
        service = service.quiet(5.0);
        if n % 3 == 1 {
            service = service
                .speech(55.0, 0, "Давайте помолимся. Благодарим за этот день. Аминь.")
                .quiet(4.0);
        }
    }
    let map = map_of(&service.hearing());
    let line = |seconds: f64| line_at(&map, seconds);
    let numbers: Vec<Value> = said
        .iter()
        .map(|(kind, title, performer, from, to)| {
            json!({ "kind": kind, "title": title, "performer": performer, "from_line": line(*from), "to_line": line(*to) })
        })
        .collect();
    let removed: Vec<Value> = map
        .lines()
        .iter()
        .enumerate()
        .filter(|(_, own)| map.text(own).contains("помолимся"))
        .map(|(n, _)| json!({ "what": "молитва", "from_line": n + 1, "to_line": n + 1 }))
        .collect();
    (
        service,
        json!({ "album": "Служение 17 мая 2026", "numbers": numbers, "removed": removed }),
    )
}

fn shoot(talking: &mut Talking, name: &str) {
    let light = test_theme() == theme::Choice::Light;
    let folder = if light { "chat-light" } else { "chat" };
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("editor").join(folder);
    std::fs::create_dir_all(&dir).unwrap();
    talking
        .harness
        .render()
        .expect("окно нарисовалось")
        .save(dir.join(name))
        .unwrap();
}

/// Снимки ложатся в `target/tmp/editor/chat/`: на них смотрят глазами. Как их запускать — в
/// `render.rs`.
#[test]
#[ignore = "нужна отрисовка"]
fn shots() {
    let (service, plan) = long_service();
    // обычный ноутбук: 1920×1080 при масштабе 150 %
    let mut talking = talking("chat-shots", &service, Vec2::new(1280.0, 649.0), 1.5);
    shoot(&mut talking, "1-начало.png");

    talking.site.set_ears(Ears {
        need: 243_000_000,
        ..Ears::default()
    });
    talking.will_plan(plan);
    talking
        .harness
        .state_mut()
        .chat_act(Act::Say("Нарежь служение, молитвы убери".into()));
    talking.wait(|busy| matches!(busy, Some(Busy::Ears(_))));
    shoot(&mut talking, "2-слух.png");
    talking.site.set_ears(Ears {
        need: 243_000_000,
        done: 97_000_000,
        speed: 5_200_000,
        phase: Phase::Downloading,
        ..Ears::default()
    });
    talking.harness.run_steps(3);
    shoot(&mut talking, "3-скачивание.png");
    talking.site.slow.store(true, SeqCst);
    talking.site.set_ears(Ears {
        ready: true,
        ..Ears::default()
    });
    talking.wait(|busy| matches!(busy, Some(Busy::Listening(hears)) if hears.done > 0.0));
    shoot(&mut talking, "4-слушает.png");
    talking.site.slow.store(false, SeqCst);
    talking.rest();
    shoot(&mut talking, "5-план.png");
    let id = talking.chat().card().unwrap().rows[2].id;
    talking.harness.state_mut().chat_act(Act::Show(id));
    talking.harness.run_steps(4);
    shoot(&mut talking, "5-слушают.png");
    talking.harness.state_mut().chat_act(Act::Edges);
    talking.harness.run_steps(4);
    shoot(&mut talking, "5-края.png");
    talking.harness.state_mut().chat_act(Act::Quiet);
    talking.harness.state_mut().chat_act(Act::Cut);
    talking.rest();
    shoot(&mut talking, "6-нарезано.png");
    let id = talking.chat().card().unwrap().rows[4].id;
    talking.harness.state_mut().chat_act(Act::Show(id));
    talking.harness.run_steps(4);
    shoot(&mut talking, "7-номер.png");
    talking.site.will([Step::Fail(
        "Нет интернета. Подключитесь к интернету и попробуйте ещё раз.",
    )]);
    talking.harness.state_mut().chat_act(Act::Quiet);
    talking.harness.state_mut().chat_act(Act::Say(
        "Седьмой и восьмой склей, а проповедь в восьмом о другом".into(),
    ));
    talking.rest();
    shoot(&mut talking, "8-нет-связи.png");
}
