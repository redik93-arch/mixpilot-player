//! Очередь отправки: подставной сайт, настоящие файлы и запросы.

#[path = "common/site.rs"]
mod site;

use mixpilot_mchat::account::Store;
use mixpilot_mchat::api::{self, Api};
use mixpilot_mchat::log::Log;
use mixpilot_mchat::outbox::{self, Attachment, Item, Outbox, Status, Timing};
use mixpilot_mchat::Event;
use serde_json::{json, Value};
use site::{scratch, Answer, Asked, Site};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};

fn token(letter: char) -> String {
    format!("mxp_{}", letter.to_string().repeat(43))
}

struct Setup {
    dir: PathBuf,
    outbox: Arc<Outbox>,
    store: Arc<Mutex<Store>>,
    events: UnboundedReceiver<Event>,
}

fn setup(site: &str, name: &str) -> Setup {
    let dir = scratch(name);
    let log = Arc::new(Log::nowhere());
    let api = Arc::new(Api::new(
        api::client(),
        Some(site.to_string()),
        "3f2a6c1e-8f0b-4d57-9a3e-0c1d2e3f4a5b",
        "0.2.0",
    ));
    let store = Arc::new(Mutex::new(Store::open(&dir, log.clone())));
    let (events, received) = unbounded_channel();
    let quick = Duration::from_millis(60);
    let outbox = Outbox::new(
        dir.join("outbox"),
        std::slice::from_ref(&dir),
        api,
        store.clone(),
        log,
        Timing {
            scan: Duration::from_millis(30),
            pauses: vec![quick, quick * 2],
            delays: vec![quick],
        },
        Arc::new(|| {}),
        events,
    );
    tokio::spawn(outbox.clone().run());
    Setup {
        dir,
        outbox,
        store,
        events: received,
    }
}

impl Setup {
    fn sign_in(&self, user: &str, token: &str) {
        self.store
            .lock()
            .unwrap()
            .link(&json!({ "id": user, "displayName": user }), None, token)
            .unwrap();
    }

    fn status(&self, id: &str) -> Option<Status> {
        outbox::status(self.outbox.dir(), id)
    }

    async fn until(&self, what: &str, ready: impl Fn(&Setup) -> bool) {
        for _ in 0..1000 {
            if ready(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("не дождались: {what}; очередь {:?}", self.outbox.queue());
    }
}

fn result(user: &str) -> Item {
    let mut item = Item::new(
        "result",
        reqwest::Method::PUT,
        "/api/mixpilot/v1/results/r-1".into(),
        json!({ "lesson": "edit-trim-01" }),
    );
    item.user_id = Some(user.to_string());
    item
}

fn attach(item: &mut Item, name: &str, path: &Path) {
    item.files.push(Attachment {
        name: name.into(),
        path: path.to_path_buf(),
        content_type: "text/plain; charset=utf-8".into(),
    });
}

#[tokio::test]
async fn an_item_goes_with_its_attachments() {
    let site = Site::new(|asked: &Asked| {
        if asked.path.ends_with("/files") {
            Answer::json(200, json!({}))
        } else {
            Answer::json(
                201,
                json!({ "result": { "seq": 1 }, "credited": { "lessons": 1, "courses": 0 } }),
            )
        }
    });
    let mut setup = setup(&site.url, "outbox-files");
    setup.sign_in("u-1", &token('a'));
    let log = setup.dir.join("лог 1.txt");
    std::fs::write(&log, "строка").unwrap();
    let mut item = result("u-1");
    attach(&mut item, "лог 1.txt", &log);
    attach(&mut item, "нет.txt", &setup.dir.join("нет.txt"));
    attach(&mut item, "чужой.txt", &std::env::temp_dir().join("чужой.txt"));
    setup.outbox.enqueue(&item).unwrap();
    setup
        .until("доставки", |setup| {
            matches!(setup.status(&item.id), Some(Status::Sent { .. }))
        })
        .await;

    let bodies = site.asked("results/r-1");
    assert_eq!(bodies.len(), 1);
    assert_eq!(bodies[0].method, "PUT");
    assert_eq!(bodies[0].token(), token('a'));
    assert_eq!(bodies[0].header("idempotency-key"), item.id);
    assert_eq!(bodies[0].json(), json!({ "lesson": "edit-trim-01" }));
    let files = site.asked("results/r-1/files");
    assert_eq!(files.len(), 1, "чего нет и что лежит снаружи, не уходит");
    assert_eq!(files[0].query, "name=%D0%BB%D0%BE%D0%B3%201.txt");
    assert_eq!(files[0].body, "строка".as_bytes());
    assert_eq!(files[0].header("content-type"), "text/plain; charset=utf-8");

    match setup.events.recv().await.unwrap() {
        Event::Settled { item: sent, outcome } => {
            assert_eq!(sent.id, item.id);
            assert!(outcome.sent);
            assert_eq!(outcome.response["credited"]["lessons"], 1);
            let names: Vec<&str> = outcome.skipped.iter().map(|(name, _)| name.as_str()).collect();
            assert_eq!(names, ["нет.txt", "чужой.txt"]);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(setup.outbox.queue().pending, 0);
    assert!(setup.outbox.queue().last_sent_at.is_some());
    std::fs::remove_dir_all(&setup.dir).unwrap();
}

#[tokio::test]
async fn an_item_waits_for_its_person() {
    let site = Site::new(|asked: &Asked| {
        if asked.token() == token('a') {
            Answer::json(401, json!({ "error": "токен не действует" }))
        } else {
            Answer::json(200, json!({}))
        }
    });
    let mut setup = setup(&site.url, "outbox-person");
    // человек ещё не вошёл: элемент ждёт и на сайт не уходит
    let item = result("u-1");
    setup.outbox.enqueue(&item).unwrap();
    setup
        .until("ожидания входа", |setup| {
            setup.outbox.queue().waiting == 1
        })
        .await;
    assert_eq!(site.count(), 0);
    // вошёл, но сайт токен не принял: ждём нового, чужой элемент уходит
    setup.sign_in("u-1", &token('a'));
    setup.sign_in("u-2", &token('b'));
    let other = result("u-2");
    setup.outbox.enqueue(&other).unwrap();
    setup
        .until("чужого элемента", |setup| {
            matches!(setup.status(&other.id), Some(Status::Sent { .. }))
        })
        .await;
    let refused = loop {
        match setup.events.recv().await.unwrap() {
            Event::Refused { user_id } => break user_id,
            _ => continue,
        }
    };
    assert_eq!(refused, "u-1");
    assert!(matches!(setup.status(&item.id), Some(Status::Pending { .. })));
    let asked = site.count();
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(site.count(), asked, "с тем же токеном больше не стучимся");
    // вошёл заново
    setup.sign_in("u-1", &token('c'));
    setup.outbox.retry_now();
    setup
        .until("доставки", |setup| {
            matches!(setup.status(&item.id), Some(Status::Sent { .. }))
        })
        .await;
    std::fs::remove_dir_all(&setup.dir).unwrap();
}

#[tokio::test]
async fn refused_and_broken_items_are_put_aside() {
    let site = Site::new(|_: &Asked| Answer::json(400, json!({ "error": "тело не подходит" })));
    let setup = setup(&site.url, "outbox-refused");
    setup.sign_in("u-1", &token('a'));
    let item = result("u-1");
    setup.outbox.enqueue(&item).unwrap();
    // негодный файл сайт не увидит
    let broken = setup.outbox.dir().join("broken-0001.json");
    std::fs::write(&broken, json!({ "v": 1, "id": "broken-0001" }).to_string()).unwrap();
    setup
        .until("отказа", |setup| {
            setup.status(&item.id)
                == Some(Status::Failed {
                    error: "HTTP 400: тело не подходит".into(),
                })
                && matches!(setup.status("broken-0001"), Some(Status::Failed { .. }))
        })
        .await;
    assert_eq!(site.count(), 1);
    assert!(!broken.exists());
    // тот же элемент можно положить снова
    site.answer(|_: &Asked| Answer::json(200, json!({})));
    setup.outbox.enqueue(&item).unwrap();
    setup
        .until("доставки", |setup| {
            matches!(setup.status(&item.id), Some(Status::Sent { .. }))
        })
        .await;
    let failed = setup
        .outbox
        .dir()
        .join("failed")
        .join(format!("{}.json", item.id));
    assert!(!failed.exists());
    std::fs::remove_dir_all(&setup.dir).unwrap();
}

#[tokio::test]
async fn the_queue_waits_for_the_connection() {
    let tries = Arc::new(AtomicUsize::new(0));
    let seen = tries.clone();
    // сначала сайт не принимает, потом ломается на этом элементе, потом принимает
    let site = Site::new(move |_: &Asked| match seen.fetch_add(1, Ordering::SeqCst) {
        0 => Answer::status(503),
        1 => Answer::status(500),
        _ => Answer::json(200, Value::Null),
    });
    let setup = setup(&site.url, "outbox-offline");
    setup.sign_in("u-1", &token('a'));
    site.set_down(true);
    let item = result("u-1");
    setup.outbox.enqueue(&item).unwrap();
    setup
        .until("паузы", |setup| !setup.outbox.queue().offline.is_empty())
        .await;
    assert_eq!(setup.outbox.queue().pending, 1);
    site.set_down(false);
    setup
        .until("доставки", |setup| {
            matches!(setup.status(&item.id), Some(Status::Sent { .. }))
        })
        .await;
    assert_eq!(tries.load(Ordering::SeqCst), 3);
    assert_eq!(setup.outbox.queue().offline, "");
    std::fs::remove_dir_all(&setup.dir).unwrap();
}

#[tokio::test]
async fn a_restart_does_not_send_twice() {
    // тело принято, на вложении связь пропала, программу закрыли
    let site = Site::new(|asked: &Asked| {
        if asked.path.ends_with("/files") {
            Answer::status(503)
        } else {
            Answer::json(200, json!({ "issue": { "number": 7 } }))
        }
    });
    let first = setup(&site.url, "outbox-restart");
    first.sign_in("u-1", &token('a'));
    let log = first.dir.join("a.txt");
    std::fs::write(&log, "a").unwrap();
    let mut item = result("u-1");
    attach(&mut item, "a.txt", &log);
    first.outbox.enqueue(&item).unwrap();
    first
        .until("тела", |setup| {
            matches!(setup.status(&item.id),
                Some(Status::Pending { response }) if response["issue"]["number"] == 7)
        })
        .await;
    let raw = std::fs::read(first.outbox.dir().join(format!("{}.json", item.id))).unwrap();
    let progress = std::fs::read(first.outbox.dir().join(format!("{}.progress", item.id))).unwrap();

    // новый запуск начинает с вложения
    let site = Site::new(|_: &Asked| Answer::json(200, json!({})));
    let second = setup(&site.url, "outbox-restart-2");
    second.sign_in("u-1", &token('a'));
    std::fs::create_dir_all(second.outbox.dir()).unwrap();
    // вложение лежит в папке первого запуска, она второму чужая: элемент дойдёт без него
    std::fs::write(
        second.outbox.dir().join(format!("{}.progress", item.id)),
        progress,
    )
    .unwrap();
    std::fs::write(second.outbox.dir().join(format!("{}.json", item.id)), raw).unwrap();
    second
        .until("доставки", |setup| {
            matches!(setup.status(&item.id),
                Some(Status::Sent { response, .. }) if response["issue"]["number"] == 7)
        })
        .await;
    assert_eq!(site.asked("results/r-1").len(), 0, "тело второй раз не уходит");
    std::fs::remove_dir_all(&first.dir).unwrap();
    std::fs::remove_dir_all(&second.dir).unwrap();
}
