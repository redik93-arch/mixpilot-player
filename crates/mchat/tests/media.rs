//! Записи к урокам: подставное хранилище, настоящие файлы.

#[path = "common/site.rs"]
mod site;

use mixpilot_mchat::journal::Journal;
use mixpilot_mchat::log::Log;
use mixpilot_mchat::media::{self, MediaSync, Missing, Phase, Timing};
use mixpilot_mchat::scrub::Scrubber;
use mixpilot_mchat::{api, files};
use serde_json::json;
use site::{scratch, Answer, Asked, Site};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Что лежит в хранилище: путь и байты.
fn stock() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("Материалы/Проповедь/raw.wav", vec![7u8; 300_000]),
        ("Материалы/Проповедь/тон.wav", vec![1u8; 2_000]),
        ("Материалы/Интервью/raw.wav", vec![9u8; 40_000]),
    ]
}

fn decoded(path: &str) -> String {
    let mut out = Vec::new();
    let bytes = path.as_bytes();
    let mut k = 0;
    while k < bytes.len() {
        if bytes[k] == b'%' {
            out.push(u8::from_str_radix(&path[k + 1..k + 3], 16).unwrap());
            k += 3;
        } else {
            out.push(bytes[k]);
            k += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

/// Ответ хранилища, которое умеет продолжать с середины.
fn serve(asked: &Asked) -> Answer {
    let path = decoded(asked.path.trim_start_matches("/mixpilot-media/"));
    if path == "media.json" {
        let files: Vec<_> = stock()
            .into_iter()
            .map(|(path, bytes)| {
                json!({ "path": path, "size": bytes.len(), "sha256": files::sha256_of(&bytes) })
            })
            .collect();
        return Answer::json(200, json!({ "files": files }));
    }
    let Some((_, bytes)) = stock().into_iter().find(|(known, _)| *known == path) else {
        return Answer::status(404);
    };
    let from: Option<usize> = asked
        .header("range")
        .strip_prefix("bytes=")
        .and_then(|range| range.strip_suffix('-'))
        .and_then(|from| from.parse().ok());
    match from {
        None => Answer::bytes(bytes),
        Some(from) => {
            let mut answer = Answer::bytes(bytes[from..].to_vec());
            answer.status = 206;
            answer
        }
    }
}

struct Setup {
    dir: PathBuf,
    media: Arc<MediaSync>,
    journal: Arc<Journal>,
}

fn setup(site: &str, name: &str) -> Setup {
    let dir = scratch(name);
    let journal = Arc::new(Journal::open(
        dir.join("events"),
        "0.2.0",
        Scrubber::new(&[], None, None),
    ));
    let media = MediaSync::new(
        api::client(),
        Some(&format!("{site}/mixpilot-media")),
        dir.join("своё"),
        vec![dir.join("mixpilot")],
        Arc::new(Log::nowhere()),
        journal.clone(),
        Timing {
            stall: Duration::from_secs(5),
            tries: 4,
            pause: Duration::from_millis(20),
            pause_max: Duration::from_millis(60),
        },
        Arc::new(|| {}),
    );
    Setup { dir, media, journal }
}

impl Setup {
    fn file(&self, path: &str) -> Vec<u8> {
        std::fs::read(self.dir.join("своё").join(path)).unwrap_or_default()
    }

    async fn until(&self, what: &str, ready: impl Fn(&Setup) -> bool) {
        for _ in 0..1000 {
            if ready(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("не дождались: {what}; {:?}", self.media.view());
    }

    async fn done(&self) {
        self.until("скачивание кончилось", |t| {
            t.media.view().phase == Phase::Idle
        })
        .await;
    }

    fn events(&self) -> String {
        files::names(self.journal.dir())
            .iter()
            .filter(|name| name.ends_with(".jsonl"))
            .map(|name| std::fs::read_to_string(self.journal.dir().join(name)).unwrap())
            .collect()
    }
}

#[tokio::test]
async fn a_lesson_gets_its_recording() {
    let site = Site::new(serve);
    let t = setup(&site.url, "media");
    // запись, которую уже скачал MixPilot, второй раз не нужна
    let theirs = t.dir.join("mixpilot/Интервью/raw.wav");
    std::fs::create_dir_all(theirs.parent().unwrap()).unwrap();
    std::fs::write(&theirs, vec![9u8; 40_000]).unwrap();
    t.media.check().await;
    let view = t.media.view();
    assert!(view.known, "{view:?}");
    assert_eq!(
        view.missing(None),
        Missing {
            files: 2,
            bytes: 302_000
        }
    );
    let wanted = ["Материалы/Проповедь/raw.wav".to_string()];
    assert_eq!(view.missing(Some(&wanted)).bytes, 300_000);
    t.media.start(Some(&wanted));
    assert_eq!(t.media.view().phase, Phase::Downloading);
    t.done().await;
    let view = t.media.view();
    assert_eq!((view.done, view.need), (300_000, 300_000));
    assert_eq!(view.missing(Some(&wanted)), Missing::default());
    assert_eq!(view.missing(None).files, 1);
    assert_eq!(t.file("Проповедь/raw.wav"), vec![7u8; 300_000]);
    let places = [t.dir.join("своё"), t.dir.join("mixpilot")];
    assert_eq!(media::find(&places, "Материалы/Интервью/raw.wav"), Some(theirs));
    assert_eq!(media::find(&places, "Материалы/Проповедь/тон.wav"), None);
    t.media.start(None);
    t.done().await;
    assert_eq!(t.media.view().missing(None), Missing::default());
    // нечего качать — ничего и не происходит
    let before = site.count();
    t.media.start(None);
    assert_eq!(t.media.view().phase, Phase::Idle);
    assert_eq!(site.count(), before);
    let events = t.events();
    for code in ["media.missing", "media.download_start", "media.download_done"] {
        assert!(events.contains(code), "{code}: {events}");
    }
    assert!(!events.contains("Проповедь"), "{events}");
    std::fs::remove_dir_all(t.dir).unwrap();
}

#[tokio::test]
async fn a_broken_download_goes_on_from_the_same_place() {
    let site = Site::new(|asked: &Asked| {
        let answer = serve(asked);
        // первые два ответа обрываются посреди файла
        if asked.path.ends_with(".wav") && asked.header("range") != "bytes=200000-" {
            return answer.cut(100_000);
        }
        answer
    });
    let t = setup(&site.url, "media-cut");
    t.media.check().await;
    let wanted = ["Материалы/Проповедь/raw.wav".to_string()];
    t.media.start(Some(&wanted));
    t.done().await;
    let view = t.media.view();
    assert_eq!(view.error, "", "{view:?}");
    assert_eq!(t.file("Проповедь/raw.wav"), vec![7u8; 300_000]);
    let ranges: Vec<String> = site
        .asked("raw.wav")
        .iter()
        .map(|asked| asked.header("range").to_string())
        .collect();
    assert_eq!(ranges, ["", "bytes=100000-", "bytes=200000-"]);
    assert!(t.events().contains("media.retry"));
    std::fs::remove_dir_all(t.dir).unwrap();
}

#[tokio::test]
async fn a_missing_file_does_not_stop_the_others() {
    let bad = Arc::new(AtomicUsize::new(0));
    let spoiled = bad.clone();
    let site = Site::new(move |asked: &Asked| {
        let path = decoded(&asked.path);
        if path.ends_with("Интервью/raw.wav") {
            return Answer::status(404);
        }
        // этот файл первый раз приходит испорченным
        if path.ends_with("тон.wav") && spoiled.fetch_add(1, Ordering::SeqCst) == 0 {
            return Answer::bytes(vec![2u8; 2_000]);
        }
        serve(asked)
    });
    let t = setup(&site.url, "media-404");
    t.media.check().await;
    t.media.start(None);
    t.done().await;
    let view = t.media.view();
    assert!(
        view.error.contains("Интервью/raw.wav") && view.error.contains("404"),
        "{view:?}"
    );
    assert_eq!(view.missing(None).files, 1);
    assert_eq!(t.file("Проповедь/тон.wav"), vec![1u8; 2_000]);
    assert_eq!(bad.load(Ordering::SeqCst), 2);
    // такого файла в хранилище нет: спросили один раз
    assert_eq!(
        site.asked("raw.wav")
            .iter()
            .filter(|asked| decoded(&asked.path).contains("Интервью"))
            .count(),
        1
    );
    std::fs::remove_dir_all(t.dir).unwrap();
}

#[tokio::test]
async fn a_stopped_download_goes_on_later() {
    let open = Arc::new(AtomicBool::new(false));
    let gate = open.clone();
    let site = Site::new(move |asked: &Asked| {
        // половина пришла, связь оборвалась, а на продолжение хранилище молчит
        if asked.path.ends_with("raw.wav") && !gate.load(Ordering::SeqCst) {
            if asked.header("range").is_empty() {
                return serve(asked).cut(150_000);
            }
            while !gate.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        serve(asked)
    });
    let t = setup(&site.url, "media-stop");
    t.media.check().await;
    let wanted = ["Материалы/Проповедь/raw.wav".to_string()];
    t.media.start(Some(&wanted));
    t.until("половина на диске", |t| {
        t.media.view().done >= 150_000
    })
    .await;
    t.media.stop();
    t.done().await;
    assert!(t.events().contains("media.download_stopped"));
    assert_eq!(t.media.view().missing(Some(&wanted)).files, 1);
    let part = t.dir.join("своё/Проповедь/raw.wav.part");
    assert_eq!(std::fs::metadata(&part).unwrap().len(), 150_000);
    open.store(true, Ordering::SeqCst);
    t.media.start(Some(&wanted));
    t.done().await;
    assert_eq!(t.file("Проповедь/raw.wav"), vec![7u8; 300_000]);
    assert!(!part.exists());
    std::fs::remove_dir_all(t.dir).unwrap();
}

#[tokio::test]
async fn without_the_list_nothing_is_downloaded() {
    let site = Site::new(|_: &Asked| Answer::status(503));
    let t = setup(&site.url, "media-none");
    t.media.check().await;
    let view = t.media.view();
    assert!(!view.known);
    assert!(view.check_error.contains("503"), "{view:?}");
    t.media.start(None);
    assert_eq!(t.media.view().phase, Phase::Idle);
    // список появился
    site.answer(serve);
    t.media.check().await;
    let view = t.media.view();
    assert_eq!((view.known, view.check_error.as_str()), (true, ""));
    std::fs::remove_dir_all(t.dir).unwrap();
}
