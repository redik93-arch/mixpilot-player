//! Studio на компьютере одна: второй запуск передаёт открытому окну, что просили, и кончается.
//!
//! Два окна с одной папкой данных мешали бы друг другу: отправляли бы одни и те же итоги, качали
//! одни и те же записи. Кто первый, решает замок на файле `studio.lock`: его держит работающая
//! программа, и он пропадает вместе с ней, как бы она ни кончилась. Просьбы второго запуска —
//! файлы в папке `open`: открыть проект, начать урок или просто показать окно.
//!
//! На Mac второй программы не бывает: проект из Finder и урок из MixPilot приносит открытой система
//! ([`Opened`]). Дальше они идут тем же путём, просьбой.

use mixpilot_mchat::files;
use mixpilot_ui::mac::Opened;
use serde_json::{json, Value};
use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Duration;

/// Как часто открытая программа заглядывает в папку просьб.
const LOOK_EVERY: Duration = Duration::from_millis(250);
/// Просьба старше этого не нужна: тот, кто просил, давно ушёл.
const STALE_MS: i64 = 60_000;
/// Ссылка, которой MixPilot на Mac показывает урок: дальше его имя.
const LESSON_LINK: &str = "mixpilot-studio:go/";

/// С чем запустили программу.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ask {
    /// Проект или записи, которые открыть.
    pub paths: Vec<PathBuf>,
    /// Урок, который показать.
    pub lesson: Option<String>,
}

impl Ask {
    pub fn is_empty(&self) -> bool {
        self.paths.is_empty() && self.lesson.is_none()
    }

    fn to_json(&self) -> Value {
        let paths: Vec<_> = self.paths.iter().map(|path| path.to_string_lossy()).collect();
        json!({ "paths": paths, "lesson": self.lesson })
    }

    fn from_json(value: &Value) -> Ask {
        let paths = value.get("paths").and_then(Value::as_array);
        Ask {
            paths: paths
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(PathBuf::from)
                .collect(),
            lesson: value.get("lesson").and_then(Value::as_str).map(str::to_string),
        }
    }
}

impl From<Opened> for Ask {
    /// Ссылка, в которой урока нет, — просьба просто показать окно.
    fn from(opened: Opened) -> Ask {
        match opened {
            Opened::File(path) => Ask {
                paths: vec![path],
                lesson: None,
            },
            Opened::Link(link) => Ask {
                paths: Vec::new(),
                lesson: link
                    .strip_prefix(LESSON_LINK)
                    .filter(|lesson| !lesson.is_empty())
                    .map(str::to_string),
            },
        }
    }
}

/// Место единственной программы. Пока оно занято, второй запуск сюда не попадёт.
#[derive(Debug)]
pub struct Place {
    /// Замок снимается, когда файл закрывается.
    _lock: File,
    asks: PathBuf,
    stop: Arc<AtomicBool>,
}

impl Drop for Place {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Занять место. `Ok(None)` — программа с этой папкой данных уже открыта.
pub fn enter(data: &Path) -> std::io::Result<Option<Place>> {
    std::fs::create_dir_all(data)?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(data.join("studio.lock"))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Ok(None),
        Err(TryLockError::Error(e)) => return Err(e),
    }
    let asks = data.join("open");
    // просьбы к прошлой программе уже никому не нужны
    for name in files::names(&asks) {
        let _ = std::fs::remove_file(asks.join(name));
    }
    Ok(Some(Place {
        _lock: lock,
        asks,
        stop: Arc::new(AtomicBool::new(false)),
    }))
}

/// Попросить открытую программу: пусть откроет то, что назвали, и покажет окно.
pub fn ask(data: &Path, ask: &Ask) -> std::io::Result<()> {
    let name = format!("{}-{}.json", files::now_ms(), std::process::id());
    let dir = data.join("open");
    std::fs::create_dir_all(&dir)?;
    let asked = files::write_json(&dir.join(name), &ask.to_json());
    // окно откроет то, о чём просили, и выйдет вперёд
    mixpilot_ui::front::give_way();
    asked
}

/// Просьбы, которые лежат в папке, по порядку. Прочитанные убираются.
fn take(asks: &Path) -> Vec<Ask> {
    let mut names: Vec<String> = files::names(asks)
        .into_iter()
        .filter(|name| name.ends_with(".json"))
        .collect();
    names.sort();
    names
        .iter()
        .filter_map(|name| {
            let file = asks.join(name);
            let fresh = files::age_ms(&file).is_none_or(|age| age < STALE_MS);
            let ask = files::read_json(&file).ok().flatten();
            std::fs::remove_file(&file).ok()?;
            ask.filter(|_| fresh).map(|ask| Ask::from_json(&ask))
        })
        .collect()
}

impl Place {
    /// Следить за просьбами. На каждую зовётся `wake`: окно заберёт её на следующем кадре.
    pub fn watch(&self, wake: impl Fn() + Send + 'static) -> Receiver<Ask> {
        let (sender, asks) = channel();
        let (dir, stop) = (self.asks.clone(), self.stop.clone());
        let work = move || {
            while !stop.load(Ordering::Relaxed) {
                for ask in take(&dir) {
                    if sender.send(ask).is_err() {
                        return;
                    }
                    wake();
                }
                std::thread::sleep(LOOK_EVERY);
            }
        };
        // поток не запустился: программа работает, только второй запуск её не позовёт
        let _ = std::thread::Builder::new().name("studio-asks".into()).spawn(work);
        asks
    }
}

/// Имя для вызова Windows: с нулём на конце.
#[cfg(windows)]
fn wide(name: &str) -> Vec<u16> {
    name.encode_utf16().chain([0]).collect()
}

/// Знак установщику, что программа открыта: пока он есть, файлы программы заняты. Держится до
/// конца процесса и снимается системой.
#[cfg(windows)]
pub fn tell_installer() {
    use windows_sys::Win32::System::Threading::CreateMutexW;
    let name = wide("MixPilotStudio");
    // SAFETY: имя кончается нулём и живёт до конца вызова; ручку мьютекса намеренно не закрываем —
    // это делает система вместе с процессом.
    unsafe {
        CreateMutexW(std::ptr::null(), 0, name.as_ptr());
    }
}

#[cfg(not(windows))]
pub fn tell_installer() {}

/// Идёт установка Studio: установщик сейчас заменяет её файлы. Его знак — такой же мьютекс.
#[cfg(windows)]
pub fn being_installed() -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
    let name = wide("MixPilotStudioSetup");
    // SAFETY: имя кончается нулём и живёт до конца вызова; ручка закрывается здесь же.
    unsafe {
        let mutex = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, name.as_ptr());
        if mutex.is_null() {
            return false;
        }
        CloseHandle(mutex);
    }
    true
}

#[cfg(not(windows))]
pub fn being_installed() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mixpilot-studio-single-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn the_second_program_hands_its_errand_to_the_first() {
        let data = data("ask");
        let place = enter(&data).unwrap().expect("первая программа заняла место");
        assert!(enter(&data).unwrap().is_none(), "место одно");

        let (woken, waiting) = channel();
        let asks = place.watch(move || {
            let _ = woken.send(());
        });
        let errand = Ask {
            paths: vec![PathBuf::from("Моя запись.wav")],
            lesson: Some("trim-01".into()),
        };
        ask(&data, &errand).unwrap();
        waiting.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(asks.recv_timeout(Duration::from_secs(10)).unwrap(), errand);
        ask(&data, &Ask::default()).unwrap();
        let empty = asks.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(empty.is_empty(), "просят только показать окно");
        assert_eq!(files::names(&data.join("open")), [""; 0]);

        // первая кончилась — место свободно
        drop(place);
        assert!(enter(&data).unwrap().is_some());
        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn what_a_mac_opens_is_an_errand_too() {
        let project = PathBuf::from("/Users/a/Моя запись.mixproj");
        assert_eq!(
            Ask::from(Opened::File(project.clone())),
            Ask {
                paths: vec![project],
                lesson: None
            }
        );
        let link = |link: &str| Ask::from(Opened::Link(link.into()));
        assert_eq!(
            link("mixpilot-studio:go/edit-trim-01"),
            Ask {
                paths: Vec::new(),
                lesson: Some("edit-trim-01".into())
            }
        );
        for other in [
            "mixpilot-studio:",
            "mixpilot-studio:go/",
            "https://mchat-ai.com/go/x",
        ] {
            assert!(link(other).is_empty(), "{other}");
        }
    }

    #[test]
    fn errands_to_a_program_that_is_gone_are_dropped() {
        let data = data("stale");
        ask(
            &data,
            &Ask {
                lesson: Some("trim-01".into()),
                ..Ask::default()
            },
        )
        .unwrap();
        let place = enter(&data).unwrap().unwrap();
        assert_eq!(take(&place.asks), []);
        // испорченный файл просьбы не мешает следующим
        std::fs::write(place.asks.join("1.json"), "{").unwrap();
        ask(&data, &Ask::default()).unwrap();
        assert_eq!(take(&place.asks), [Ask::default()]);
        assert_eq!(files::names(&place.asks), [""; 0]);
        drop(place);
        std::fs::remove_dir_all(data).unwrap();
    }
}
