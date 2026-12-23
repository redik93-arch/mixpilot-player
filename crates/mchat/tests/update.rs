//! Обновление программы: подставной сайт с `latest.json` и установщиком.

#[path = "common/site.rs"]
mod site;

use mixpilot_mchat::journal::Journal;
use mixpilot_mchat::log::Log;
use mixpilot_mchat::scrub::Scrubber;
use mixpilot_mchat::update::{Phase, Updater, INSTALL_LOG};
use mixpilot_mchat::{api, files};
use serde_json::json;
use site::{scratch, Answer, Asked, Site};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;

const SETUP: &[u8] = b"MZ not a real installer, only bytes";

/// Сайт с одной версией. `sum` — какая сумма названа в `latest.json`.
fn storage(version: &'static str, sum: String) -> impl Fn(&Asked) -> Answer {
    move |asked: &Asked| match asked.path.rsplit('/').next() {
        Some("latest.json") => Answer::json(
            200,
            json!({
                "version": version,
                "url": format!("MixPilot-Studio-Setup-{version}.exe"),
                "sha256": sum,
                "size": SETUP.len(),
                "notes": "- Вход через MChat",
                "page": "./",
            }),
        ),
        Some(name) if name.ends_with(".exe") => Answer::bytes(SETUP.to_vec()),
        _ => Answer::status(404),
    }
}

struct Setup {
    dir: PathBuf,
    updater: Arc<Updater>,
    journal: Arc<Journal>,
}

fn setup(site: &str, name: &str) -> Setup {
    let dir = scratch(name);
    let journal = Arc::new(Journal::open(
        dir.join("events"),
        "0.2.0",
        Scrubber::new(&[], None, None),
    ));
    let updater = Updater::new(
        api::client(),
        Some(&format!("{site}/downloads/mixpilot-studio/latest.json")),
        "0.2.0",
        dir.join("update"),
        Arc::new(Log::nowhere()),
        journal.clone(),
        Arc::new(|| {}),
    );
    Setup {
        dir,
        updater,
        journal,
    }
}

impl Setup {
    /// Коды событий журнала по порядку.
    fn events(&self) -> Vec<String> {
        files::names(self.journal.dir())
            .iter()
            .filter(|name| name.ends_with(".jsonl"))
            .flat_map(|name| {
                let text = std::fs::read_to_string(self.journal.dir().join(name)).unwrap();
                text.lines()
                    .map(|line| {
                        let event: serde_json::Value = serde_json::from_str(line).unwrap();
                        event["code"].as_str().unwrap().to_string()
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }
}

#[tokio::test]
async fn a_new_version_is_downloaded_checked_and_started() {
    let site = Site::new(storage("0.3.0", files::sha256_of(SETUP)));
    let t = setup(&site.url, "update");
    assert!(t.updater.view().enabled);
    assert!(t.updater.install().is_err(), "ещё нечего ставить");
    t.updater.check(false).await;
    let view = t.updater.view();
    assert!(view.available, "{view:?}");
    assert_eq!(view.latest, "0.3.0");
    assert_eq!(view.notes, "- Вход через MChat");
    assert_eq!(
        view.page,
        Some(format!("{}/downloads/mixpilot-studio/", site.url))
    );
    // только что смотрели: второй раз сам не спрашивает, а по просьбе — да
    t.updater.check(false).await;
    assert_eq!(site.asked("latest.json").len(), 1);
    t.updater.check(true).await;
    assert_eq!(site.asked("latest.json").len(), 2);
    assert_eq!(site.asked("latest.json")[0].header("cache-control"), "no-cache");

    t.updater.download().await;
    let view = t.updater.view();
    assert_eq!((view.phase, view.error.as_str()), (Phase::Ready, ""), "{view:?}");
    let started = RefCell::new(None);
    t.updater
        .install_with(|setup, log| {
            *started.borrow_mut() = Some((setup.to_path_buf(), log.to_path_buf()));
            Ok(())
        })
        .unwrap();
    let (exe, log) = started.borrow_mut().take().unwrap();
    assert_eq!(std::fs::read(&exe).unwrap(), SETUP);
    assert_eq!(exe.file_name().unwrap(), "MixPilot-Studio-Setup-0.3.0.exe");
    assert_eq!(log, t.dir.join("update").join(INSTALL_LOG));
    assert_eq!(t.updater.view().phase, Phase::Installing);
    assert_eq!(
        t.events(),
        [
            "update.available",
            "update.download_start",
            "update.install_start"
        ]
    );

    // при следующем запуске скачанный установщик убирается, лог остаётся
    std::fs::write(&log, "лог").unwrap();
    let again = setup_in(&site.url, &t);
    assert_eq!(again.view().phase, Phase::Idle);
    assert!(!exe.exists());
    assert!(log.exists());
    std::fs::remove_dir_all(t.dir).unwrap();
}

/// Та же папка, новый запуск программы.
fn setup_in(site: &str, t: &Setup) -> Arc<Updater> {
    Updater::new(
        api::client(),
        Some(&format!("{site}/downloads/mixpilot-studio/latest.json")),
        "0.3.0",
        t.dir.join("update"),
        Arc::new(Log::nowhere()),
        t.journal.clone(),
        Arc::new(|| {}),
    )
}

#[tokio::test]
async fn a_spoiled_installer_is_never_started() {
    let site = Site::new(storage("0.3.0", "0".repeat(64)));
    let t = setup(&site.url, "update-bad");
    t.updater.check(false).await;
    t.updater.download().await;
    let view = t.updater.view();
    assert_eq!(view.phase, Phase::Idle);
    assert!(view.error.contains("контрольная сумма"), "{view:?}");
    assert!(files::names(&t.dir.join("update")).is_empty());
    assert!(t.updater.install_with(|_, _| panic!("нельзя")).is_err());

    // сайт исправили — та же кнопка работает
    site.answer(storage("0.3.0", files::sha256_of(SETUP)));
    t.updater.check(true).await;
    t.updater.download().await;
    assert_eq!(t.updater.view().phase, Phase::Ready);
    // установщик не запустился: об этом сказано, и его можно скачать заново
    let refused = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "занят антивирусом");
    let refused = RefCell::new(Some(refused));
    let why = t
        .updater
        .install_with(|_, _| Err(refused.borrow_mut().take().unwrap()))
        .unwrap_err();
    assert!(why.contains("занят антивирусом"), "{why}");
    let view = t.updater.view();
    assert_eq!((view.phase, view.error.as_str()), (Phase::Idle, why.as_str()));
    std::fs::remove_dir_all(t.dir).unwrap();
}

#[tokio::test]
async fn no_news_and_no_connection_do_not_bother() {
    let site = Site::new(storage("0.2.0", files::sha256_of(SETUP)));
    let t = setup(&site.url, "update-none");
    t.updater.check(false).await;
    assert!(!t.updater.view().available);
    t.updater.download().await;
    assert_eq!(t.updater.view().phase, Phase::Idle);
    site.set_down(true);
    t.updater.check(true).await;
    let view = t.updater.view();
    assert!(view.check_error.contains("Не удалось проверить"), "{view:?}");
    assert_eq!((view.phase, view.error.as_str()), (Phase::Idle, ""));
    assert_eq!(t.events(), ["update.check_failed"]);
    std::fs::remove_dir_all(t.dir).unwrap();
}
