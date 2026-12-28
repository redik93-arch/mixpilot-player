//! Всё вместе: программа запускается, человек входит, итог урока уходит, журнал и обращение тоже.

#[path = "common/site.rs"]
mod site;

use mixpilot_mchat::cloud::{Cloud, Config, Timing};
use mixpilot_mchat::courses::{CatalogLesson, Credited};
use mixpilot_mchat::issue::{Report, Sent};
use mixpilot_mchat::outbox::Status;
use mixpilot_mchat::signin::Link;
use mixpilot_mchat::update::{Build, Phase};
use mixpilot_mchat::{agent, ask, files, media, outbox, signin};
use serde_json::{json, Map, Value};
use site::{clean, scratch, wait_for, Answer, Asked, Site};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const USER: &str = "7f0c5a52-9c1e-4e6b-8a53-2b7f7f0a1c22";
const RESULT: &str = "1f0c5a52-9c1e-4e6b-8a53-2b7f7f0a1c33";

fn token() -> String {
    format!("mxp_{}", "a".repeat(43))
}

/// Сайт, на котором всё получается.
fn mchat(asked: &Asked) -> Answer {
    let name = asked.path.trim_start_matches("/api/mixpilot/v1/");
    match (asked.method.as_str(), name) {
        ("POST", "link/start") => Answer::json(
            200,
            json!({
                "deviceCode": "d".repeat(43),
                "userCode": "12345678",
                "verificationUrl": "https://mchat.test/link/12345678",
                "manualUrl": "https://mchat.test/link",
                "expiresInSec": 600,
                "pollIntervalSec": 1,
            }),
        ),
        ("POST", "link/poll") => Answer::json(
            200,
            json!({
                "status": "approved",
                "token": token(),
                "deviceId": "device-1",
                "user": { "id": USER, "displayName": "Анна Петрова", "username": "anna" },
            }),
        ),
        ("GET", "me") => Answer::json(
            200,
            json!({
                "user": { "id": USER, "displayName": "Анна Петрова", "username": "anna" },
                "courses": [{
                    "id": "c1", "title": "Звук с нуля", "progress": { "done": 1, "total": 4 },
                    "practice": [{
                        "lesson": "edit-trim-01",
                        "courseLesson": { "id": "l1", "title": "Обрезка" },
                        "state": "open",
                    }],
                }],
                "catalogWanted": true,
                "catalogScope": "course",
            }),
        ),
        ("PUT", name) if name.starts_with("results/") => Answer::json(
            200,
            json!({ "result": { "status": "created" }, "credited": { "lessons": 1, "courses": 0 } }),
        ),
        ("PUT", name) if name.starts_with("issues/") => {
            Answer::json(201, json!({ "issue": { "number": 17, "status": "created" } }))
        }
        ("POST", "ask") => Answer::json(200, json!({ "answer": "Компрессор", "offTopic": false })),
        ("GET", "/downloads/latest.json") => Answer::json(
            200,
            json!({ "version": "0.2.1", "url": "a.exe", "sha256": "0".repeat(64), "size": 3 }),
        ),
        ("GET", "/media/media.json") => Answer::json(200, json!({ "files": [] })),
        _ => Answer::json(200, json!({ "accepted": 0 })),
    }
}

fn config(data: &Path, site: &str) -> Config {
    let quick = Duration::from_millis(50);
    Config {
        data: data.to_path_buf(),
        build: Build {
            version: "0.2.0".into(),
            trial: false,
        },
        site: Some(site.into()),
        updates: Some(format!("{site}/downloads/latest.json")),
        storage: Some(format!("{site}/media/")),
        recordings: data.join("Материалы"),
        recordings_also: Vec::new(),
        ears: Vec::new(),
        students: data.join("students"),
        folders: Vec::new(),
        send_journal: None,
        timing: Timing {
            outbox: outbox::Timing {
                scan: quick,
                pauses: vec![quick * 4],
                delays: vec![quick],
            },
            sign_in: signin::Timing {
                poll_wait_s: 0,
                retry: quick,
                verify_every: Duration::from_secs(600),
            },
            media: media::Timing::default(),
            journal_first: Duration::from_millis(200),
            journal_every: Duration::from_millis(200),
            journal_soon: quick,
            journal_rest: quick,
            beat: Duration::from_millis(50),
            flush: Duration::from_secs(3),
        },
    }
}

fn start(data: &Path, site: &str) -> Cloud {
    Cloud::start(config(data, site), Arc::new(|| {})).unwrap()
}

/// Итог урока, как его кладёт в очередь сам урок.
fn put_result(data: &Path) {
    files::write_json(
        &data.join(format!("outbox/{RESULT}.json")),
        &json!({
            "v": 1, "id": RESULT, "kind": "result", "createdAt": files::iso(files::now_ms()),
            "userId": USER, "method": "PUT", "path": format!("/api/mixpilot/v1/results/{RESULT}"),
            "body": { "lesson": { "id": "edit-trim-01" } },
        }),
    )
    .unwrap();
}

fn journal(data: &Path) -> String {
    let dir = data.join("logs/events");
    files::names(&dir)
        .iter()
        .filter(|name| name.ends_with(".jsonl"))
        .map(|name| std::fs::read_to_string(dir.join(name)).unwrap())
        .collect()
}

fn sign_in(cloud: &Cloud) {
    cloud.sign_in();
    wait_for("человек вошёл", || cloud.current().is_some());
}

#[test]
fn a_person_signs_in_and_the_result_reaches_the_course() {
    let site = Site::new(mchat);
    let data = scratch("cloud");
    let cloud = start(&data, &site.url);
    cloud.set_catalog(vec![CatalogLesson {
        id: "edit-trim-01".into(),
        title: "Обрезать края".into(),
        module: None,
    }]);
    assert!(cloud.current().is_none());
    assert_eq!(cloud.courses(), None);
    sign_in(&cloud);
    let current = cloud.current().unwrap();
    assert_eq!(current.display_name, "Анна Петрова");
    assert!(current.fresh);
    wait_for("курсы пришли", || cloud.courses().is_some());
    assert_eq!(cloud.courses().unwrap()[0].tasks[0].lesson, "edit-trim-01");
    assert_eq!(site.asked("link/start")[0].json()["app"], "mixpilot-editor");
    wait_for("каталог ушёл", || !site.asked("catalog").is_empty());
    assert_eq!(
        site.asked("catalog")[0].json()["lessons"][0]["id"],
        "edit-trim-01"
    );

    let me = site.asked("me").len();
    put_result(&data);
    cloud.kick();
    wait_for("итог ушёл", || {
        matches!(cloud.delivery(RESULT), Some(Status::Sent { .. }))
    });
    assert_eq!(site.asked(RESULT)[0].token(), token());
    wait_for("курсы спросили заново", || {
        site.asked("me").len() > me
    });
    assert_eq!(
        cloud.credited(RESULT),
        Some(Credited {
            lessons: 1,
            courses: 0
        })
    );
    // каталог уходит один раз за запуск
    assert_eq!(site.asked("catalog").len(), 1);

    // вопрос ИИ: от имени человека, ответ — в том же потоке
    let ask = cloud.asker();
    let answer = std::thread::spawn(move || ask(&json!({ "schema": "mixpilot.ask" })))
        .join()
        .unwrap();
    assert_eq!(
        answer,
        ask::Answer::Text {
            text: "Компрессор".into(),
            off_topic: false
        }
    );
    assert_eq!(site.asked("ask")[0].token(), token());

    wait_for("журнал ушёл", || !site.asked("events").is_empty());
    wait_for("обновление найдено", || cloud.update().available);
    assert_eq!(cloud.update().phase, Phase::Idle);
    cloud.close("window_closed");
    let written = journal(&data);
    for code in ["app.start", "app.exit", "update.available"] {
        assert!(written.contains(code), "{code}: {written}");
    }
    assert!(written.contains(USER), "номер человека в журнале есть");
    assert!(!written.contains("Анна"), "{written}");

    // следующий запуск: человек на компьютере один, он уже выбран
    let again = start(&data, &site.url);
    let current = again.current().unwrap();
    assert_eq!((current.user_id.as_str(), current.fresh), (USER, false));
    wait_for("курсы пришли", || again.courses().is_some());
    again.sign_out();
    assert!(again.current().is_none());
    assert_eq!(again.known().len(), 1);
    assert!(again.select(USER));
    again.forget(USER);
    wait_for("человек убран", || again.known().is_empty());
    assert!(!site.asked("unlink").is_empty());
    assert!(!journal(&data).contains("app.no_exit_record"));
    drop(again);
    clean(data);
}

#[test]
fn what_is_ready_leaves_at_the_exit() {
    let site = Site::new(mchat);
    let data = scratch("cloud-exit");
    let cloud = start(&data, &site.url);
    sign_in(&cloud);
    put_result(&data);
    cloud.close("window_closed");
    assert_eq!(site.asked(RESULT).len(), 1);
    assert!(data.join(format!("outbox/sent/{RESULT}.json")).exists());
    clean(data);
}

#[test]
fn what_the_person_goes_to_look_at_leaves_without_waiting_for_the_next_time() {
    let batches = Arc::new(Mutex::new(Vec::new()));
    let taken = batches.clone();
    let site = Site::new(move |asked: &Asked| {
        if asked.path.ends_with("/events") {
            let body = asked.json();
            let codes = body["events"].as_array().unwrap().iter();
            let codes: Vec<String> = codes
                .map(|event| event["code"].as_str().unwrap().into())
                .collect();
            taken.lock().unwrap().push((Instant::now(), codes));
        }
        mchat(asked)
    });
    let data = scratch("cloud-soon");
    let rest = Duration::from_millis(700);
    let mut config = config(&data, &site.url);
    // очередного раза здесь не дождаться, а своих событий у программы нет
    config.timing.journal_every = Duration::from_secs(600);
    config.timing.journal_rest = rest;
    config.updates = None;
    let cloud = Cloud::start(config, Arc::new(|| {})).unwrap();
    let sent = |count: usize| batches.lock().unwrap().len() >= count;
    wait_for("журнал ушёл в первый раз", || sent(1));

    // обычное событие ждёт очередного раза
    let journal = cloud.journal();
    journal.event("project.opened", json!({ "tracks": 14 }));
    std::thread::sleep(rest);
    assert!(!sent(2));

    // правку человек сразу идёт смотреть: уходит она и всё, что записано рядом
    journal.event("chat.corrected", json!({ "cut": "5bd90103", "touched": 1 }));
    journal.event("chat.files", json!({ "files": 14 }));
    cloud.journal_soon();
    wait_for("правка ушла", || sent(2));

    // просят часто, а уходит не чаще положенного
    journal.event("chat.corrected", json!({ "cut": "5bd90103", "touched": 2 }));
    cloud.journal_soon();
    wait_for("вторая правка ушла", || sent(3));
    let batches = batches.lock().unwrap();
    assert_eq!(batches[1].1, ["project.opened", "chat.corrected", "chat.files"]);
    assert_eq!(batches[2].1, ["chat.corrected"]);
    let between = batches[2].0 - batches[1].0;
    assert!(between >= rest, "{between:?}");
    cloud.close("window_closed");
    clean(data);
}

#[test]
fn the_chat_is_open_to_those_whom_the_site_names() {
    // открыт ли чат и можно ли записывать, что в нём пишут
    let with_chat = |open: Option<bool>, words: Option<bool>| {
        move |asked: &Asked| match (asked.path.ends_with("/me"), asked.path.ends_with("/agent")) {
            (true, _) => {
                let mut me: Value = serde_json::from_slice(&mchat(asked).body).unwrap();
                for (key, said) in [("agent", open), ("agentWords", words)] {
                    if let Some(said) = said {
                        me[key] = json!(said);
                    }
                }
                Answer::json(200, me)
            }
            (_, true) => Answer::stream(
                Duration::from_millis(5),
                &[
                    json!({ "t": "text", "d": "Да" }),
                    json!({ "t": "end", "stop": "done" }),
                ],
            ),
            _ => mchat(asked),
        }
    };
    let site = Site::new(with_chat(Some(true), Some(true)));
    let data = scratch("cloud-chat");
    let cloud = start(&data, &site.url);
    let talk = cloud.agent();
    let never = Arc::new(AtomicBool::new(false));
    // не вошли: запрос никуда не уходит
    assert!(!cloud.chat_open() && !cloud.words_kept());
    assert_eq!(
        talk(&json!({}), &never, &mut |_| ()),
        Err(agent::SAYS_SIGN_IN.into())
    );
    sign_in(&cloud);
    wait_for("чат открыт", || cloud.chat_open());
    assert!(cloud.words_kept());

    // разговор идёт в потоке того, кто спросил, от имени человека
    let (mut heard, record) = (Vec::new(), json!({ "schema": "mixpilot.agent" }));
    assert_eq!(talk(&record, &never, &mut |event| heard.push(event)), Ok(()));
    assert_eq!((heard.len(), heard[0]["d"].as_str()), (2, Some("Да")));
    assert_eq!(site.asked("/agent").len(), 1);
    assert_eq!(site.asked("/agent")[0].token(), token());
    cloud.close("window_closed");
    assert_eq!(
        talk(&record, &never, &mut |_| ()),
        Err(agent::SAYS_NO_ANSWER.into()),
        "программа закрыта"
    );

    // без интернета и со старым сайтом чат на месте, закрыли — его нет
    site.set_down(true);
    let cloud = start(&data, &site.url);
    assert!(cloud.chat_open() && cloud.words_kept());
    drop(cloud);
    site.set_down(false);
    // разрешение записывать слова действует, пока сайт его повторяет
    for (said, words, seen) in [
        (None, None, (true, true)),
        (Some(true), None, (true, false)),
        (Some(false), Some(true), (false, false)),
    ] {
        site.answer(with_chat(said, words));
        let before = site.asked("me").len();
        let cloud = start(&data, &site.url);
        wait_for("сайт ответил о человеке", || {
            site.asked("me").len() > before && cloud.courses().is_some()
        });
        assert_eq!(
            (cloud.chat_open(), cloud.words_kept()),
            seen,
            "{said:?} {words:?}"
        );
        cloud.close("window_closed");
    }
    clean(data);
}

#[test]
fn a_problem_is_reported_even_without_a_sign_in() {
    let site = Site::new(mchat);
    let data = scratch("cloud-issue");
    let cloud = start(&data, &site.url);
    assert!(!cloud.issue_parts().is_empty(), "журнал уже есть");
    let report = Report {
        text: "Не слышно записи".into(),
        contact: String::new(),
        journal: true,
        log: false,
    };
    let mut about = Map::new();
    about.insert("audio".into(), json!({ "rate": 48_000 }));
    let id = cloud.report(&report, about).unwrap();
    wait_for("обращение принято", || {
        cloud.issue_sent(&id) == Sent::Sent { number: Some(17) }
    });
    let asked = site.asked(&format!("issues/{id}"));
    let body = asked[0].json();
    assert_eq!(asked[0].token(), "");
    assert_eq!(body["context"]["audio"]["rate"], 48_000);
    assert_eq!(body["context"]["signIn"]["chosen"], Value::Bool(false));
    assert_eq!(body["context"]["files"], json!(["journal.jsonl"]));
    let attached = site.asked(&format!("issues/{id}/files"));
    assert_eq!(attached[0].query, "name=journal.jsonl");
    let folder: PathBuf = cloud.save_issue(&id, &data.join("стол")).unwrap();
    assert!(folder.join("обращение.txt").exists());
    drop(cloud);
    clean(data);
}

#[test]
fn a_revoked_or_a_closed_person_is_noticed() {
    let site = Site::new(mchat);
    let data = scratch("cloud-revoked");
    let cloud = start(&data, &site.url);
    sign_in(&cloud);
    wait_for("курсы пришли", || cloud.courses().is_some());
    cloud.close("window_closed");

    // раздел «Обучение» закрыли: человек остаётся, но об этом сказано
    site.answer(|asked| match asked.path.ends_with("/me") {
        true => Answer::json(403, json!({ "error": "Раздел закрыт" })),
        false => mchat(asked),
    });
    let cloud = start(&data, &site.url);
    wait_for("раздел закрыт", || cloud.section_closed());
    assert!(cloud.current().is_some());
    cloud.close("window_closed");

    // компьютер отключили от аккаунта: нужен новый вход
    site.answer(|asked| match asked.path.ends_with("/me") {
        true => Answer::json(401, json!({ "error": "Токен не действует" })),
        false => mchat(asked),
    });
    let cloud = start(&data, &site.url);
    wait_for("человека больше нет", || {
        cloud.current().is_none()
    });
    let known = cloud.known();
    assert_eq!((known.len(), known[0].linked), (1, false));
    assert!(!cloud.select(USER));
    // отказ от входа виден на экране и в журнале
    site.answer(|asked| match asked.path.ends_with("link/poll") {
        true => Answer::json(200, json!({ "status": "denied" })),
        false => mchat(asked),
    });
    cloud.sign_in();
    wait_for("вход отклонён", || cloud.link() == Link::Denied);
    wait_for("отказ в журнале", || {
        journal(&data).contains("signin.failed")
    });
    cloud.clear_link();
    assert_eq!(cloud.link(), Link::Idle);
    drop(cloud);
    clean(data);
}

#[test]
fn without_the_internet_the_program_works_and_closes_at_once() {
    let site = Site::new(mchat);
    let data = scratch("cloud-offline");
    let cloud = start(&data, &site.url);
    sign_in(&cloud);
    cloud.close("window_closed");
    site.set_down(true);
    let cloud = start(&data, &site.url);
    assert!(cloud.current().is_some(), "выбирать себя можно и без сети");
    put_result(&data);
    cloud.kick();
    wait_for("очередь на паузе", || {
        !cloud.queue().offline.is_empty()
    });
    let before = std::time::Instant::now();
    cloud.close("window_closed");
    assert!(
        before.elapsed() < Duration::from_secs(4),
        "{:?}",
        before.elapsed()
    );
    // итог остался и уйдёт в следующий раз
    assert!(data.join(format!("outbox/{RESULT}.json")).exists());
    site.set_down(false);
    let cloud = start(&data, &site.url);
    wait_for("итог ушёл", || {
        matches!(cloud.delivery(RESULT), Some(Status::Sent { .. }))
    });
    drop(cloud);
    clean(data);
}
