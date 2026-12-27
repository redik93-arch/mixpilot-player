//! Сбор записей в папку проекта: записи, что лежат вне её, копируются к файлу проекта, и проект
//! берёт копии. Так проект со всеми записями — одна папка, её можно перенести целиком.
//!
//! Копирование идёт в фоне: запись может весить гигабайт. Записи на месте не трогаются никогда.

use mixpilot_editor_core::SourceId;
use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::thread::JoinHandle;

/// Сколько байт читается за раз: между кусками поток смотрит, не остановили ли его.
const CHUNK: usize = 1 << 20;

/// Где запись оказалась после сбора.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placed {
    /// Скопирована в папку проекта сюда.
    Copied(PathBuf),
    /// В папке проекта уже лежал тот же самый файл: проект берёт его, копировать незачем.
    Found(PathBuf),
}

impl Placed {
    pub fn path(&self) -> &Path {
        match self {
            Placed::Copied(path) | Placed::Found(path) => path,
        }
    }
}

/// Что сбор сделал с записями.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Collected {
    /// Место каждой записи в папке проекта.
    pub placed: Vec<(SourceId, Placed)>,
    /// Записи, которых не оказалось на диске: их не скопировать.
    pub missing: Vec<String>,
}

/// Почему сбор не удался.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failed {
    /// Файл записи, на которой он остановился.
    file: Option<String>,
    pub why: String,
}

impl fmt::Display for Failed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.file {
            Some(file) => write!(f, "{file}: {}", self.why),
            None => f.write_str(&self.why),
        }
    }
}

/// Чем кончился сбор: `None` — сбор остановили.
pub type Outcome = Result<Option<Collected>, Failed>;

fn torn() -> Failed {
    Failed {
        file: None,
        why: "поток копирования оборвался".into(),
    }
}

/// Запись лежит в папке `folder` или в одной из её подпапок.
pub fn inside(folder: &Path, path: &Path) -> bool {
    path.strip_prefix(folder)
        .is_ok_and(|rest| !rest.as_os_str().is_empty())
}

/// Сбор, который идёт в фоне.
pub struct Collecting {
    folder: PathBuf,
    done: Arc<AtomicU64>,
    total: u64,
    cancel: Arc<AtomicBool>,
    outcome: Receiver<Outcome>,
    worker: JoinHandle<()>,
}

impl Collecting {
    /// Начать копировать записи `sources` (номер записи и где она лежит) в папку `folder`.
    pub fn start(sources: Vec<(SourceId, PathBuf)>, folder: PathBuf) -> io::Result<Collecting> {
        // доля готового считается по байтам: запись в гигабайт — не то же, что в мегабайт
        let total = sources
            .iter()
            .map(|(_, path)| fs::metadata(path).map_or(0, |meta| meta.len()))
            .sum();
        let done = Arc::new(AtomicU64::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (sender, outcome) = channel();
        let (thread_done, thread_cancel, thread_folder) = (done.clone(), cancel.clone(), folder.clone());
        let worker = std::thread::Builder::new()
            .name("mixpilot-editor-collect".into())
            .spawn(move || {
                let _ = sender.send(collect(&sources, &thread_folder, &thread_done, &thread_cancel));
            })?;
        Ok(Collecting {
            folder,
            done,
            total,
            cancel,
            outcome,
            worker,
        })
    }

    /// Папка, в которую собираются записи.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Готовая доля от 0 до 1.
    pub fn progress(&self) -> f32 {
        if self.total == 0 {
            return 0.0;
        }
        (self.done.load(Relaxed) as f64 / self.total as f64).min(1.0) as f32
    }

    /// Итог, если сбор кончился; поток при этом дожидается конца.
    pub fn finished(&mut self) -> Option<Outcome> {
        let outcome = match self.outcome.try_recv() {
            Ok(outcome) => outcome,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(torn()),
        };
        Some(outcome)
    }

    /// Остановить сбор и дождаться потока. Недокопированный файл поток убирает сам, а
    /// скопированные целиком остаются в папке проекта.
    pub fn stop(self) -> Outcome {
        self.cancel.store(true, Relaxed);
        self.join()
    }

    /// Дождаться конца потока и забрать итог.
    pub fn join(self) -> Outcome {
        let _ = self.worker.join();
        self.outcome.try_recv().unwrap_or_else(|_| Err(torn()))
    }
}

/// Работа потока: каждой записи найти место в папке проекта и скопировать её туда.
fn collect(sources: &[(SourceId, PathBuf)], folder: &Path, done: &AtomicU64, cancel: &AtomicBool) -> Outcome {
    let mut collected = Collected::default();
    for (id, from) in sources {
        let name = from.file_name().ok_or_else(|| Failed {
            file: Some(from.display().to_string()),
            why: "у пути нет имени файла".into(),
        })?;
        let shown = name.to_string_lossy().into_owned();
        // запись пропала с диска (вынули флешку, файл удалили): остальные собираются без неё
        if !from.is_file() {
            collected.missing.push(shown);
            continue;
        }
        let fail = |e: io::Error| Failed {
            file: Some(shown.clone()),
            why: e.to_string(),
        };
        // то же имя занято другим файлом — следующее с номером: «запись (2).wav»
        let mut number = 1;
        let place = loop {
            let target = folder.join(numbered(name, number));
            if !target.exists() {
                match copy(from, &target, done, cancel).map_err(fail)? {
                    true => break Placed::Copied(target),
                    false => return Ok(None),
                }
            }
            match same_file(from, &target, done, cancel).map_err(fail)? {
                Some(true) => break Placed::Found(target),
                Some(false) => number += 1,
                None => return Ok(None),
            }
        };
        collected.placed.push((*id, place));
    }
    Ok(Some(collected))
}

/// Имя файла с номером: `запись.wav`, `запись (2).wav`, `запись (3).wav`…
fn numbered(name: &std::ffi::OsStr, number: u32) -> OsString {
    if number < 2 {
        return name.to_owned();
    }
    let path = Path::new(name);
    let mut numbered = path.file_stem().unwrap_or(name).to_owned();
    numbered.push(format!(" ({number})"));
    if let Some(extension) = path.extension() {
        numbered.push(".");
        numbered.push(extension);
    }
    numbered
}

/// Скопировать файл. Пишется он под временным именем и встаёт на место, только когда
/// скопирован целиком: недокопированный файл не выдаёт себя за запись. `false` — остановили.
fn copy(from: &Path, to: &Path, done: &AtomicU64, cancel: &AtomicBool) -> io::Result<bool> {
    let mut part = to.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let copied = (|| {
        let mut source = File::open(from)?;
        let mut target = File::create(&part)?;
        let mut buffer = vec![0u8; CHUNK];
        loop {
            if cancel.load(Relaxed) {
                return Ok(false);
            }
            let read = source.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            target.write_all(&buffer[..read])?;
            done.fetch_add(read as u64, Relaxed);
        }
        // время правки у копии прежнее: по нему и по содержимому узнаётся запись, которую уже
        // распаковывали
        if let Ok(changed) = source.metadata().and_then(|meta| meta.modified()) {
            let _ = target.set_modified(changed);
        }
        // данные должны дойти до диска раньше, чем файл встанет под своим именем
        target.sync_all()?;
        Ok(true)
    })();
    match copied {
        Ok(true) => fs::rename(&part, to).map(|()| true).inspect_err(|_| {
            let _ = fs::remove_file(&part);
        }),
        other => {
            let _ = fs::remove_file(&part);
            other
        }
    }
}

/// Тот же ли это файл: тот же путь на диске или те же байты. `None` — сравнение остановили.
fn same_file(a: &Path, b: &Path, done: &AtomicU64, cancel: &AtomicBool) -> io::Result<Option<bool>> {
    if fs::canonicalize(a)? == fs::canonicalize(b)? {
        done.fetch_add(fs::metadata(a)?.len(), Relaxed);
        return Ok(Some(true));
    }
    if fs::metadata(a)?.len() != fs::metadata(b)?.len() {
        return Ok(Some(false));
    }
    let (mut a, mut b) = (File::open(a)?, File::open(b)?);
    let (mut left, mut right) = (vec![0u8; CHUNK], vec![0u8; CHUNK]);
    let mut counted = 0;
    let outcome = loop {
        if cancel.load(Relaxed) {
            break None;
        }
        let read = read_full(&mut a, &mut left)?;
        if read_full(&mut b, &mut right)? != read || left[..read] != right[..read] {
            break Some(false);
        }
        if read == 0 {
            break Some(true);
        }
        done.fetch_add(read as u64, Relaxed);
        counted += read as u64;
    };
    // разные файлы: доля готового идёт по байтам записи, сравнение с чужим файлом в неё не входит
    if outcome == Some(false) {
        done.fetch_sub(counted, Relaxed);
    }
    Ok(outcome)
}

/// Прочитать сколько влезет, пока файл не кончится.
fn read_full(file: &mut File, buffer: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match file.read(&mut buffer[filled..])? {
            0 => break,
            read => filled += read,
        }
    }
    Ok(filled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_taken_name_gets_a_number() {
        let name = std::ffi::OsStr::new("запись.wav");
        assert_eq!(numbered(name, 1), "запись.wav");
        assert_eq!(numbered(name, 2), "запись (2).wav");
        assert_eq!(numbered(std::ffi::OsStr::new("без точки"), 3), "без точки (3)");
        assert_eq!(numbered(std::ffi::OsStr::new("a.b.wav"), 2), "a.b (2).wav");
    }

    /// Пустая папка теста.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join("mixpilot-editor-collect").join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn run(sources: &[(SourceId, PathBuf)], folder: &Path) -> (Collected, u64) {
        let done = AtomicU64::new(0);
        let collected = collect(sources, folder, &done, &AtomicBool::new(false))
            .unwrap()
            .unwrap();
        (collected, done.load(Relaxed))
    }

    #[test]
    fn recordings_are_copied_once_and_a_different_file_gets_a_number() {
        let dir = scratch("copy");
        let (here, there) = (dir.join("здесь"), dir.join("там"));
        let folder = dir.join("проект");
        for path in [&here, &there, &folder] {
            fs::create_dir_all(path).unwrap();
        }
        let bytes: Vec<u8> = (0..3 * CHUNK + 17).map(|n| (n * 7 % 251) as u8).collect();
        fs::write(here.join("запись.wav"), &bytes).unwrap();
        fs::write(there.join("запись.wav"), b"other").unwrap();
        let sources = [
            (SourceId(1), here.join("запись.wav")),
            (SourceId(2), there.join("запись.wav")),
            (SourceId(3), here.join("пропала.wav")),
        ];
        let (collected, done) = run(&sources, &folder);
        assert_eq!(
            collected,
            Collected {
                placed: vec![
                    (SourceId(1), Placed::Copied(folder.join("запись.wav"))),
                    (SourceId(2), Placed::Copied(folder.join("запись (2).wav"))),
                ],
                missing: vec!["пропала.wav".into()],
            }
        );
        assert_eq!(fs::read(folder.join("запись.wav")).unwrap(), bytes);
        assert_eq!(fs::read(folder.join("запись (2).wav")).unwrap(), b"other");
        assert_eq!(done, bytes.len() as u64 + 5);

        // второй раз: те же файлы уже в папке, копировать незачем; чужой файл с тем же размером,
        // но другими байтами, получает следующий номер
        fs::write(dir.join("пять.wav"), b"OTHER").unwrap();
        fs::write(folder.join("пять.wav"), b"other").unwrap();
        // и чужой файл, что расходится с записью только за первым куском
        let mut long = vec![3u8; CHUNK + 3];
        fs::write(dir.join("длинная.wav"), &long).unwrap();
        *long.last_mut().unwrap() = 4;
        fs::write(folder.join("длинная.wav"), &long).unwrap();
        let again = [
            (SourceId(1), here.join("запись.wav")),
            (SourceId(2), there.join("запись.wav")),
            (SourceId(4), dir.join("пять.wav")),
            (SourceId(6), dir.join("длинная.wav")),
        ];
        let (collected, done) = run(&again, &folder);
        assert_eq!(
            collected.placed,
            [
                (SourceId(1), Placed::Found(folder.join("запись.wav"))),
                (SourceId(2), Placed::Found(folder.join("запись (2).wav"))),
                (SourceId(4), Placed::Copied(folder.join("пять (2).wav"))),
                (SourceId(6), Placed::Copied(folder.join("длинная (2).wav"))),
            ]
        );
        assert_eq!(
            done,
            bytes.len() as u64 + 10 + (CHUNK + 3) as u64,
            "сравнение с чужим файлом не в счёт"
        );
        // запись, что уже в папке проекта, — тот же файл
        let inside = [(SourceId(5), folder.join("пять.wav"))];
        assert_eq!(
            run(&inside, &folder).0.placed,
            [(SourceId(5), Placed::Found(folder.join("пять.wav")))]
        );
        let names: Vec<_> = fs::read_dir(&folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".part"))
            .collect();
        assert!(names.is_empty(), "{names:?}");
    }

    #[test]
    fn the_share_done_counts_the_bytes_of_the_recordings() {
        let dir = scratch("progress");
        fs::write(dir.join("a.wav"), vec![7u8; 1000]).unwrap();
        fs::write(dir.join("b.wav"), vec![9u8; 3000]).unwrap();
        let folder = dir.join("проект");
        fs::create_dir_all(&folder).unwrap();
        let sources = vec![(SourceId(1), dir.join("a.wav")), (SourceId(2), dir.join("b.wav"))];
        let mut job = Collecting::start(sources, folder.clone()).unwrap();
        assert_eq!(job.folder(), folder);
        let outcome = loop {
            if let Some(outcome) = job.finished() {
                break outcome;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        };
        assert_eq!(outcome.unwrap().unwrap().placed.len(), 2);
        assert_eq!(job.progress(), 1.0);
        job.done.store(1000, Relaxed);
        assert_eq!(job.progress(), 0.25);
    }

    #[test]
    fn a_stopped_copy_leaves_nothing_half_done() {
        let dir = scratch("stop");
        let from = dir.join("запись.wav");
        fs::write(&from, vec![1u8; CHUNK + 1]).unwrap();
        let to = dir.join("копия.wav");
        let (done, stop) = (AtomicU64::new(0), AtomicBool::new(true));
        assert!(!copy(&from, &to, &done, &stop).unwrap());
        assert!(!to.exists() && !dir.join("копия.wav.part").exists());
        let folder = dir.join("проект");
        fs::create_dir_all(&folder).unwrap();
        assert_eq!(
            collect(&[(SourceId(1), from.clone())], &folder, &done, &stop),
            Ok(None),
            "остановленный сбор ничего не берёт"
        );
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0, "и ничего не оставляет");
        // остановили, пока сравнивали с таким же файлом в папке проекта: без остановки сбор взял
        // бы его
        fs::write(folder.join("запись.wav"), vec![1u8; CHUNK + 1]).unwrap();
        assert_eq!(
            collect(&[(SourceId(1), from.clone())], &folder, &done, &stop),
            Ok(None)
        );
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        // папки нет: копия не создаётся, сбор говорит, с какой записью беда
        let error = collect(
            &[(SourceId(1), from)],
            &dir.join("нет"),
            &done,
            &AtomicBool::new(false),
        )
        .unwrap_err();
        assert_eq!(error.to_string(), format!("запись.wav: {}", error.why));
        assert!(!dir.join("нет").exists());
    }

    #[test]
    fn a_recording_is_inside_its_folder_or_a_subfolder() {
        let folder = Path::new("/проекты/урок");
        assert!(inside(folder, Path::new("/проекты/урок/a.wav")));
        assert!(inside(folder, Path::new("/проекты/урок/записи/a.wav")));
        assert!(!inside(folder, Path::new("/проекты/урок-2/a.wav")));
        assert!(!inside(folder, Path::new("/проекты/a.wav")));
        assert!(!inside(folder, folder));
    }
}
