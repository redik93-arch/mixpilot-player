//! Обновление программы: подставной сайт с `latest.json` и установщиком.

#[path = "common/site.rs"]
mod site;

use mixpilot_mchat::journal::Journal;
use mixpilot_mchat::log::Log;
use mixpilot_mchat::scrub::Scrubber;
use mixpilot_mchat::update::{Build, Phase, Updater, INSTALL_LOG};
use mixpilot_mchat::{api, files};
use serde_json::json;
use site::{clean, scratch, Answer, Asked, Site};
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

fn release(version: &str) -> Build {
    Build {
        version: version.into(),
        trial: false,
    }
}

fn trial(version: &str) -> Build {
    Build {
        trial: true,
        ..release(version)
    }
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
        release("0.2.0"),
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
    assert!(t.updater.install(|_, _| panic!("ещё нечего ставить")).is_err());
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
        .install(|setup, log| {
            *started.borrow_mut() = Some((setup.to_path_buf(), log.to_path_buf()));
            Ok(())
        })
        .unwrap();
    let (exe, log) = started.borrow_mut().take().unwrap();
    assert_eq!(std::fs::read(&exe).unwrap(), SETUP);
    let name = if cfg!(target_os = "macos") {
        "MixPilot-Studio-0.3.0.dmg"
    } else {
        "MixPilot-Studio-Setup-0.3.0.exe"
    };
    assert_eq!(exe.file_name().unwrap(), name);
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
    let again = setup_in(&site.url, &t, release("0.3.0"));
    assert!(!exe.exists());
    assert!(log.exists());
    // новая версия встала: об этом говорится один раз
    let view = again.view();
    assert_eq!((view.phase, view.installed), (Phase::Idle, true), "{view:?}");
    assert_eq!(view.error, "");
    again.forget_installed();
    assert!(!again.view().installed);
    assert_eq!(t.events().last().map(String::as_str), Some("update.installed"));
    assert!(!setup_in(&site.url, &t, release("0.3.0")).view().installed);
    clean(t.dir);
}

#[tokio::test]
async fn an_installer_that_changed_nothing_is_noticed_at_the_next_start() {
    let site = Site::new(storage("0.3.0", files::sha256_of(SETUP)));
    let t = setup(&site.url, "update-stuck");
    t.updater.check(false).await;
    t.updater.download().await;
    t.updater.install(|_, _| Ok(())).unwrap();

    let again = setup_in(&site.url, &t, release("0.2.0"));
    let view = again.view();
    assert!(!view.installed);
    assert!(view.error.contains("0.3.0 не установилось"), "{view:?}");
    assert_eq!(t.events().last().map(String::as_str), Some("update.failed"));
    // попробовать ещё раз можно сразу
    again.forget_error();
    again.check(false).await;
    again.download().await;
    let view = again.view();
    assert_eq!((view.phase, view.error.as_str()), (Phase::Ready, ""), "{view:?}");
    // об одной неудаче сказано один раз
    assert_eq!(setup_in(&site.url, &t, release("0.2.0")).view().error, "");
    clean(t.dir);
}

/// Та же папка, новый запуск программы: теперь это `build`.
fn setup_in(site: &str, t: &Setup, build: Build) -> Arc<Updater> {
    Updater::new(
        api::client(),
        Some(&format!("{site}/downloads/mixpilot-studio/latest.json")),
        build,
        t.dir.join("update"),
        Arc::new(Log::nowhere()),
        t.journal.clone(),
        Arc::new(|| {}),
    )
}

#[tokio::test]
async fn a_trial_is_replaced_by_the_release_with_the_same_number() {
    let site = Site::new(storage("0.4.0", files::sha256_of(SETUP)));
    let t = setup(&site.url, "update-trial");
    // выпуск со своим же номером не предлагает
    let updater = setup_in(&site.url, &t, release("0.4.0"));
    updater.check(false).await;
    assert!(!updater.view().available);

    let updater = setup_in(&site.url, &t, trial("0.4.0"));
    updater.check(false).await;
    assert!(updater.view().available);
    updater.download().await;
    updater.install(|_, _| Ok(())).unwrap();
    // установщик ничего не поменял: это всё ещё проба
    let again = setup_in(&site.url, &t, trial("0.4.0"));
    let view = again.view();
    assert!(!view.installed);
    assert!(
        view.error.contains("прежняя версия 0.4.0 (проба)"),
        "{}",
        view.error
    );
    again.check(false).await;
    again.download().await;
    again.install(|_, _| Ok(())).unwrap();
    // теперь открылся сам выпуск
    let view = setup_in(&site.url, &t, release("0.4.0")).view();
    assert_eq!((view.installed, view.error.as_str()), (true, ""));
    clean(t.dir);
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
    assert!(t.updater.install(|_, _| panic!("нельзя")).is_err());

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
        .install(|_, _| Err(refused.borrow_mut().take().unwrap()))
        .unwrap_err();
    assert!(why.contains("занят антивирусом"), "{why}");
    let view = t.updater.view();
    assert_eq!((view.phase, view.error.as_str()), (Phase::Idle, why.as_str()));
    clean(t.dir);
}

#[tokio::test]
async fn a_check_is_seen_before_the_site_answers_and_goes_alone() {
    let site = Site::new(storage("0.3.0", files::sha256_of(SETUP)));
    let t = setup(&site.url, "update-seen");
    let address = t.updater.start_check(true).unwrap();
    assert_eq!(t.updater.view().phase, Phase::Checking);
    // пока идёт эта, другой нет: ни по просьбе, ни своей
    assert!(t.updater.start_check(true).is_none());
    t.updater.check(false).await;
    assert!(site.asked("latest.json").is_empty());

    t.updater.finish_check(&address).await;
    let view = t.updater.view();
    assert_eq!((view.phase, view.latest.as_str()), (Phase::Idle, "0.3.0"));
    assert_eq!(site.asked("latest.json").len(), 1);
    clean(t.dir);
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
    clean(t.dir);
}
