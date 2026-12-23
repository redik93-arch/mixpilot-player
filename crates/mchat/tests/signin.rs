//! Вход через MChat по коду: подставной сайт, настоящие запросы.

#[path = "common/site.rs"]
mod site;

use mixpilot_mchat::account::Store;
use mixpilot_mchat::api::{self, Api};
use mixpilot_mchat::log::Log;
use mixpilot_mchat::signin::{Link, SignIn, Timing, Verify};
use mixpilot_mchat::{Event, Events};
use serde_json::{json, Value};
use site::{scratch, Answer, Asked, Site};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};

const TOKEN: &str = "mxp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn started() -> Answer {
    Answer::json(
        200,
        json!({
            "deviceCode": "d".repeat(43), "userCode": "12345678", "userCodeText": "1234-5678",
            "verifyUrl": "https://mchat-ai.com/link/12345678", "manualUrl": "https://mchat-ai.com/link",
            "expiresIn": 600, "interval": 1,
        }),
    )
}

fn approved() -> Answer {
    Answer::json(
        200,
        json!({
            "status": "approved", "token": TOKEN,
            "user": { "id": "u-1", "displayName": "Анна Петрова", "username": "anna" },
            "device": { "id": "d-1", "name": "Стенд" },
        }),
    )
}

struct Setup {
    sign_in: Arc<SignIn>,
    store: Arc<Mutex<Store>>,
    events: UnboundedReceiver<Event>,
}

fn setup(site: &str, dir: &Path) -> Setup {
    let log = Arc::new(Log::nowhere());
    let api = Arc::new(Api::new(
        api::client(),
        Some(site.to_string()),
        "3f2a6c1e-8f0b-4d57-9a3e-0c1d2e3f4a5b",
        "0.2.0",
    ));
    let store = Arc::new(Mutex::new(Store::open(dir, log.clone())));
    let (events, received): (Events, _) = unbounded_channel();
    let timing = Timing {
        poll_wait_s: 0,
        retry: Duration::from_millis(20),
        verify_every: Duration::from_secs(600),
    };
    let sign_in = SignIn::new(
        api,
        store.clone(),
        log,
        "Стенд\u{1}2",
        timing,
        Arc::new(|| {}),
        events,
    );
    Setup {
        sign_in,
        store,
        events: received,
    }
}

#[tokio::test]
async fn a_person_signs_in_with_a_code() {
    let dir = scratch("signin");
    let polls = Arc::new(AtomicUsize::new(0));
    let seen = polls.clone();
    let site = Site::new(
        move |asked: &Asked| match asked.path.rsplit_once("/v1/").unwrap().1 {
            "link/start" => started(),
            "link/poll" if seen.fetch_add(1, Ordering::SeqCst) < 2 => {
                Answer::json(200, json!({ "status": "pending" }))
            }
            "link/poll" => approved(),
            "me" => Answer::json(
                200,
                json!({ "user": { "id": "u-1", "displayName": "Анна П.", "username": "anna" }, "courses": [] }),
            ),
            other => panic!("{other}"),
        },
    );
    let mut setup = setup(&site.url, &dir);
    let going = tokio::spawn(setup.sign_in.clone().start());
    // код на экране, пока сайт ждёт решения
    for _ in 0..200 {
        if matches!(setup.sign_in.link(), Link::Waiting { .. }) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    match setup.sign_in.link() {
        Link::Waiting {
            code,
            url,
            manual_url,
            ..
        } => {
            assert_eq!(code, "1234-5678");
            assert_eq!(url, "https://mchat-ai.com/link/12345678");
            assert_eq!(manual_url, "https://mchat-ai.com/link");
        }
        other => panic!("{other:?}"),
    }
    going.await.unwrap();
    assert_eq!(setup.sign_in.link(), Link::Idle);

    let asked = site.asked("link/start");
    assert_eq!(asked.len(), 1);
    let body = asked[0].json();
    assert_eq!(body["app"], "mixpilot-editor");
    assert_eq!(body["deviceName"], "Стенд 2");
    assert_eq!(body["installId"], "3f2a6c1e-8f0b-4d57-9a3e-0c1d2e3f4a5b");
    assert_eq!(
        asked[0].header("x-mixpilot-install"),
        "3f2a6c1e-8f0b-4d57-9a3e-0c1d2e3f4a5b"
    );
    assert_eq!(asked[0].token(), "");

    // человек запомнен, имя обновлено по ответу «кто я», о нём сказано остальной программе
    let current = setup.store.lock().unwrap().current().unwrap();
    assert_eq!(
        (current.display_name.as_str(), current.folder.as_str()),
        ("Анна П.", "Анна Петрова")
    );
    assert!(current.fresh);
    assert_eq!(site.asked("me")[0].token(), TOKEN);
    match setup.events.try_recv().unwrap() {
        Event::Me { user_id, data } => {
            assert_eq!(user_id, "u-1");
            assert_eq!(data["courses"], json!([]));
        }
        other => panic!("{other:?}"),
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn refusals_and_failures_are_told_apart() {
    let dir = scratch("signin-no");
    let status = |status: &str| Answer::json(200, json!({ "status": status }));
    for (answer, expected) in [
        (status("denied"), Link::Denied),
        (status("closed"), Link::Closed),
        (status("expired"), Link::Expired),
        (
            Answer::json(400, json!({ "error": "что-то не так" })),
            Link::Failed("MChat отказал (HTTP 400: что-то не так).".into()),
        ),
    ] {
        let site = Site::new(move |asked: &Asked| {
            if asked.path.ends_with("link/start") {
                started()
            } else {
                answer.clone()
            }
        });
        let setup = setup(&site.url, &dir);
        setup.sign_in.clone().start().await;
        assert_eq!(setup.sign_in.link(), expected);
        // новая попытка начинается с чистого экрана
        setup.sign_in.clear();
        assert_eq!(setup.sign_in.link(), Link::Idle);
        assert!(setup.store.lock().unwrap().known().is_empty());
    }
    // сайта нет вовсе
    let setup = setup("http://127.0.0.1:1", &dir);
    setup.sign_in.clone().start().await;
    match setup.sign_in.link() {
        Link::Failed(why) => assert!(why.starts_with("Нет связи с MChat"), "{why}"),
        other => panic!("{other:?}"),
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn a_lost_connection_does_not_lose_the_code() {
    let dir = scratch("signin-offline");
    let site = Site::new(|asked: &Asked| {
        if asked.path.ends_with("link/start") {
            started()
        } else {
            Answer::json(200, json!({ "status": "pending" }))
        }
    });
    let setup = setup(&site.url, &dir);
    let going = tokio::spawn(setup.sign_in.clone().start());
    let offline = |sign_in: &SignIn| match sign_in.link() {
        Link::Waiting { offline, .. } => Some(offline),
        _ => None,
    };
    let sign_in = setup.sign_in.clone();
    let until = |wanted: bool| {
        let sign_in = sign_in.clone();
        async move {
            for _ in 0..500 {
                if offline(&sign_in) == Some(wanted) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            panic!("не дождались offline={wanted}: {:?}", sign_in.link());
        }
    };
    until(false).await;
    site.set_down(true);
    until(true).await;
    site.set_down(false);
    until(false).await;
    // человек передумал, но на сайте уже нажали «Подключить»: выданный токен гасится
    site.answer(|asked: &Asked| {
        if asked.path.ends_with("link/poll") {
            std::thread::sleep(Duration::from_millis(150));
            approved()
        } else {
            Answer::status(200)
        }
    });
    let polls = site.asked("link/poll").len();
    for _ in 0..200 {
        if site.asked("link/poll").len() > polls {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    setup.sign_in.cancel();
    assert_eq!(setup.sign_in.link(), Link::Idle);
    going.await.unwrap();
    let unlinked = site.asked("unlink");
    assert_eq!(unlinked.len(), 1);
    assert_eq!(unlinked[0].token(), TOKEN);
    assert!(setup.store.lock().unwrap().known().is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn a_token_is_checked_and_forgotten() {
    let dir = scratch("signin-verify");
    let site = Site::new(|_: &Asked| Answer::status(401));
    let setup = setup(&site.url, &dir);
    let person = json!({ "id": "u-1", "displayName": "Анна" });
    let link = || {
        setup
            .store
            .lock()
            .unwrap()
            .link(&person, Some("d-1"), TOKEN)
            .unwrap()
    };

    // сайт отозвал токен: человек остаётся в списке, но без входа
    link();
    assert_eq!(setup.sign_in.verify("u-1").await, Verify::Revoked);
    let known = setup.store.lock().unwrap().known();
    assert_eq!((known.len(), known[0].linked), (1, false));

    // нет связи — ничего не меняем; раздел закрыт — тоже
    link();
    site.set_down(true);
    assert_eq!(setup.sign_in.verify("u-1").await, Verify::Unknown);
    site.set_down(false);
    site.answer(|_: &Asked| Answer::json(403, json!({ "error": "закрыто" })));
    assert_eq!(setup.sign_in.verify("u-1").await, Verify::Closed);
    assert!(setup.store.lock().unwrap().known()[0].linked);

    // проверка не чаще срока
    let before = site.asked("me").len();
    setup.sign_in.verify_if_stale("u-1").await;
    assert_eq!(site.asked("me").len(), before);

    // забыть: компьютер отключается и на сайте
    site.answer(|_: &Asked| Answer::json(200, Value::Null));
    assert!(setup.sign_in.forget("u-1").await);
    assert_eq!(site.asked("unlink").len(), 1);
    assert!(setup.store.lock().unwrap().known().is_empty());
    // без связи токен всё равно убран отсюда
    link();
    site.set_down(true);
    assert!(!setup.sign_in.forget("u-1").await);
    assert_eq!(setup.store.lock().unwrap().token("u-1"), None);
    std::fs::remove_dir_all(dir).unwrap();
}
