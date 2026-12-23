//! Отправка журнала: подставной сайт, настоящие файлы.

#[path = "common/site.rs"]
mod site;

use mixpilot_mchat::api::{self, Api};
use mixpilot_mchat::journal::Journal;
use mixpilot_mchat::log::Log;
use mixpilot_mchat::scrub::Scrubber;
use mixpilot_mchat::upload::Upload;
use serde_json::{json, Value};
use site::{scratch, Answer, Asked, Site};
use std::path::Path;
use std::sync::Arc;

fn journal(dir: &Path) -> Journal {
    Journal::open(dir.join("events"), "0.2.0", Scrubber::new(&[], None, None))
}

fn upload(site: &str, dir: &Path, journal: &Journal, configured: Option<bool>) -> Upload {
    let api = Arc::new(Api::new(
        api::client(),
        Some(site.to_string()),
        "3f2a6c1e-8f0b-4d57-9a3e-0c1d2e3f4a5b",
        "0.2.0",
    ));
    Upload::new(
        journal,
        dir.join("journal-send.json"),
        configured,
        api,
        Arc::new(Log::nowhere()),
        "Windows 11 Pro (10.0.26100)".into(),
        Arc::new(|| {}),
    )
}

fn codes(asked: &Asked) -> Vec<String> {
    asked.json()["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|event| event["code"].as_str().unwrap().to_string())
        .collect()
}

fn accepts(_: &Asked) -> Answer {
    Answer::json(200, json!({ "accepted": 1, "rejected": 0 }))
}

#[tokio::test]
async fn events_leave_once_and_only_when_accepted() {
    let dir = scratch("journal-send");
    let site = Site::new(|_: &Asked| Answer::status(503));
    let journal = journal(&dir);
    let first = upload(&site.url, &dir, &journal, None);
    assert!(first.view().on);
    assert!(!first.view().notice_seen);
    journal.event("app.start", json!({ "cpus": 8 }));
    first.pass().await;
    assert_ne!(first.view().trouble, "");
    assert_eq!(first.view().last_sent_at, None);

    // сайт вернулся: уходит то же самое, и только один раз
    site.answer(accepts);
    first.pass().await;
    first.pass().await;
    let asked = site.asked("events");
    assert_eq!(asked.len(), 2);
    assert_eq!(codes(&asked[1]), ["app.start"]);
    let body = asked[1].json();
    assert_eq!(body["schema"], "mixpilot.events");
    assert_eq!(
        body["app"],
        json!({ "name": "mixpilot-editor", "version": "0.2.0" })
    );
    assert_eq!(body["mode"], "editor");
    assert_eq!(body["os"], "Windows 11 Pro (10.0.26100)");
    assert_eq!(body["events"][0]["src"], "editor");
    assert_eq!(asked[1].token(), "", "входа для журнала не нужно");
    assert_eq!(first.view().trouble, "");
    assert!(first.view().last_sent_at.is_some());

    // следующий запуск начинает с того же места
    let second = upload(&site.url, &dir, &journal, None);
    journal.event("lesson.start", json!({ "lesson": "edit-trim-01" }));
    second.pass().await;
    assert_eq!(codes(site.asked("events").last().unwrap()), ["lesson.start"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn the_switch_stops_everything() {
    let dir = scratch("journal-switch");
    let site = Site::new(accepts);
    let journal = journal(&dir);
    let sender = upload(&site.url, &dir, &journal, None);
    journal.event("app.start", Value::Null);
    sender.set_on(false);
    journal.event("lesson.start", Value::Null);
    sender.pass().await;
    assert_eq!(site.count(), 0);
    // выбор переживает перезапуск и главнее галочки установщика
    let sender = upload(&site.url, &dir, &journal, Some(true));
    assert!(!sender.view().on);
    // включили снова: записанное, пока было выключено, не уходит и теперь
    journal.event("lesson.end", Value::Null);
    sender.set_on(true);
    journal.event("export.done", Value::Null);
    sender.pass().await;
    let asked = site.asked("events");
    assert_eq!(asked.len(), 1);
    assert_eq!(codes(&asked[0]), ["export.done"]);
    // предупреждение закрывается один раз
    sender.notice_seen();
    assert!(upload(&site.url, &dir, &journal, None).view().notice_seen);
    // галочка установщика действует, пока человек не выбрал сам
    let other = scratch("journal-switch-2");
    let journal = self::journal(&other);
    assert!(!upload(&site.url, &other, &journal, Some(false)).view().on);
    std::fs::remove_dir_all(dir).unwrap();
    std::fs::remove_dir_all(other).unwrap();
}

#[tokio::test]
async fn a_refused_batch_waits_and_big_ones_are_split() {
    let dir = scratch("journal-batches");
    let site = Site::new(|_: &Asked| Answer::json(400, json!({ "error": "не та версия" })));
    let journal = journal(&dir);
    journal.event("app.start", Value::Null);
    let sender = upload(&site.url, &dir, &journal, None);
    sender.pass().await;
    sender.pass().await;
    assert_eq!(site.count(), 1, "отказ: до следующей попытки шесть часов");
    assert_eq!(sender.view().trouble, "HTTP 400: не та версия");

    // тысяча двести событий — три пачки; негодные строки не мешают
    let name = std::fs::read_dir(dir.join("events"))
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|e| e == "jsonl"))
        .unwrap();
    let line = std::fs::read_to_string(&name).unwrap();
    std::fs::write(&name, format!("не json\n{{}}\n{}недописанная", line.repeat(1200))).unwrap();
    site.answer(accepts);
    let sender = upload(&site.url, &dir, &journal, None);
    sender.pass().await;
    let sizes: Vec<usize> = site.asked("events")[1..]
        .iter()
        .map(|asked| codes(asked).len())
        .collect();
    assert_eq!(sizes, [500, 500, 200]);
    sender.pass().await;
    assert_eq!(site.count(), 4);
    std::fs::remove_dir_all(dir).unwrap();
}
