//! Слух чата: где лежит услышанное и как запускается программа, которая слушает.
//!
//! Слушает запись отдельная программа `mixpilot-listen`: модели занимают почти гигабайт памяти и все
//! ядра, а Studio в это время играет звук. Услышанное ложится в файл, и второй раз ту же запись не
//! слушают. Файл лежит рядом с проектом, а у проекта без файла — в данных Studio.

use super::World;
use mixpilot_assistant::hearing::Hearing;
use mixpilot_editor_audio::WavFile;
use mixpilot_editor_core::SourceId;
use mixpilot_mchat::files;
use serde_json::Value;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::Arc;
use std::time::Duration;

/// Папка рядом с проектом: что услышано в его записях и разговор о них.
pub const FOLDER: &str = "Расшифровка";
/// Где взять программу, которая слушает, если не рядом со Studio: для сборки и проверок.
pub const PROGRAM_ENV: &str = "MIXPILOT_LISTEN";
/// Прослушивание остановили.
pub const STOPPED: &str = "прослушивание остановлено";

/// Ход прослушивания.
#[derive(Debug, Clone, PartialEq)]
pub enum Progress {
    /// Прочитана доля записи: измеряется громкость.
    Read(f64),
    /// Послушано столько секунд, и последние слова.
    Heard { seconds: f64, words: String },
}

/// Программа `mixpilot-listen`.
#[derive(Debug, Clone)]
pub struct Helper {
    program: PathBuf,
}

impl Helper {
    pub fn new(program: PathBuf) -> Helper {
        Helper { program }
    }

    /// Программа рядом со Studio.
    pub fn here(env: &dyn Fn(&str) -> Option<String>) -> Helper {
        let name = format!("mixpilot-listen{}", std::env::consts::EXE_SUFFIX);
        let near = || {
            let studio = std::env::current_exe().ok()?;
            Some(studio.parent()?.join(&name))
        };
        let named = env(PROGRAM_ENV)
            .filter(|path| !path.is_empty())
            .map(PathBuf::from);
        Helper::new(named.or_else(near).unwrap_or_else(|| name.into()))
    }

    /// Послушать запись `wav` моделями из папки `models` и записать услышанное в `out`. Ждёт до конца;
    /// `stop` стал `true` — программа закрывается, а вместо ответа [`STOPPED`].
    pub fn listen(
        &self,
        models: &Path,
        wav: &Path,
        out: &Path,
        stop: &AtomicBool,
        on: &mut dyn FnMut(Progress),
    ) -> Result<(), String> {
        if !self.program.is_file() {
            return Err(format!(
                "рядом со Studio нет программы {}: переустановите MixPilot Studio",
                self.program.file_name().unwrap_or_default().to_string_lossy()
            ));
        }
        let mut child = self
            .start(models, wav, out)
            .map_err(|e| format!("слух не запустился: {e}"))?;
        // пока этот конец открыт, программа знает, что Studio жива
        let alive = child.stdin.take();
        let lines = child.stdout.take().map(BufReader::new);
        let (say, said) = channel();
        std::thread::spawn(move || {
            for line in lines.into_iter().flat_map(BufRead::lines).map_while(Result::ok) {
                if say.send(line).is_err() {
                    break;
                }
            }
        });
        let mut end = None;
        loop {
            if stop.load(SeqCst) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(STOPPED.into());
            }
            match said.recv_timeout(Duration::from_millis(100)) {
                Ok(line) => match read(&line) {
                    Some(Said::Progress(progress)) => on(progress),
                    Some(Said::End(result)) => end = Some(result),
                    None => {}
                },
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        drop(alive);
        let status = child.wait();
        end.unwrap_or_else(|| {
            let code = status.ok().and_then(|status| status.code());
            let code = code.map_or("без кода".into(), |code| format!("код {code}"));
            Err(format!(
                "программа, которая слушает, закрылась раньше времени ({code})"
            ))
        })
    }

    fn start(&self, models: &Path, wav: &Path, out: &Path) -> io::Result<Child> {
        let mut command = quiet(&self.program);
        command
            .arg("--models")
            .arg(models)
            .arg("--out")
            .arg(out)
            .arg(wav)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
    }
}

/// Запуск без чёрного окна и с низким приоритетом: звук и окно Studio важнее.
#[cfg(windows)]
fn quiet(program: &Path) -> Command {
    use std::os::windows::process::CommandExt;
    const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x4000;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = Command::new(program);
    command.creation_flags(BELOW_NORMAL_PRIORITY_CLASS | CREATE_NO_WINDOW);
    command
}

/// Запуск с низким приоритетом: звук и окно Studio важнее. `nice` становится самой программой, поэтому
/// остановить её можно как обычно.
#[cfg(not(windows))]
fn quiet(program: &Path) -> Command {
    let nice = Path::new("/usr/bin/nice");
    if !nice.is_file() {
        return Command::new(program);
    }
    let mut command = Command::new(nice);
    command.args(["-n", "10"]).arg(program);
    command
}

enum Said {
    Progress(Progress),
    End(Result<(), String>),
}

/// Строка программы, которая слушает.
fn read(line: &str) -> Option<Said> {
    let line: Value = serde_json::from_str(line).ok()?;
    let number = |key: &str| line.get(key).and_then(Value::as_f64).unwrap_or(0.0);
    let text = |key: &str| {
        line.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    Some(match line.get("t").and_then(Value::as_str)? {
        "levels" => Said::Progress(Progress::Read(number("done"))),
        "heard" => Said::Progress(Progress::Heard {
            seconds: number("seconds"),
            words: text("words"),
        }),
        "done" => Said::End(Ok(())),
        "error" => Said::End(Err(text("message"))),
        _ => return None,
    })
}

/// Сколько мест записи смотреть, чтобы её узнать, и по сколько байтов.
const PLACES: u64 = 64;
const PLACE: usize = 4096;

/// По чему узнаётся запись: её длина и байты в [`PLACES`] местах. Имя и папка не важны: запись могли
/// переложить к проекту.
pub fn key(wav: &Path) -> io::Result<String> {
    let mut file = File::open(wav)?;
    let size = file.metadata()?.len();
    let mut seen = size.to_le_bytes().to_vec();
    let mut place = vec![0u8; PLACE];
    for n in 0..PLACES {
        let at = size.saturating_sub(PLACE as u64) as u128 * u128::from(n) / u128::from(PLACES - 1);
        file.seek(SeekFrom::Start(at as u64))?;
        let mut got = 0;
        while got < place.len() {
            match file.read(&mut place[got..])? {
                0 => break,
                more => got += more,
            }
        }
        seen.extend_from_slice(&place[..got]);
    }
    Ok(files::sha256_of(&seen)[..12].to_string())
}

/// Где лежит услышанное: папки по порядку, пишется в первую.
#[derive(Debug, Clone, Default)]
pub struct Shelf {
    pub folders: Vec<PathBuf>,
}

impl Shelf {
    /// Файл записи с таким [`key`]: в имени файла он стоит последним.
    pub fn find(&self, key: &str) -> Option<PathBuf> {
        let end = format!("{key}.json");
        let here = |folder: &PathBuf| {
            let name = files::names(folder)
                .into_iter()
                .find(|name| name.ends_with(&end))?;
            Some(folder.join(name))
        };
        self.folders.iter().find_map(here)
    }

    /// Как назвать новый файл: `Запись 0517 a1b2c3d4e5f6.json`.
    pub fn place(&self, wav: &Path, key: &str) -> Option<PathBuf> {
        let stem = wav.file_stem().unwrap_or_default().to_string_lossy();
        Some(self.folders.first()?.join(format!("{stem} {key}.json")))
    }

    /// Прочитать услышанное. Файла нет или он испорчен — `None`: запись послушают заново.
    pub fn load(&self, key: &str) -> Option<(PathBuf, Hearing)> {
        let file = self.find(key)?;
        let hearing = Hearing::load(&file).ok()?;
        Some((file, hearing))
    }
}

/// Запись, которую надо услышать.
#[derive(Debug, Clone)]
pub struct Wanted {
    pub source: SourceId,
    pub path: PathBuf,
    pub seconds: f64,
}

/// Услышанная запись.
#[derive(Debug, Clone)]
pub struct Known {
    pub source: SourceId,
    /// По чему запись узнаётся: [`key`].
    pub key: String,
    pub hearing: Arc<Hearing>,
    /// Файл с услышанным.
    pub file: PathBuf,
}

/// Что стало с прослушиванием.
#[derive(Debug)]
pub enum News {
    /// Столько секунд записей ещё никто не слушал: их слушают сейчас.
    Start(f64),
    /// Из них послушано, с, и последние слова. Слов нет — читается громкость, это доля её.
    Heard {
        seconds: f64,
        words: String,
    },
    Read(f64),
    /// Послушать некому: на компьютере ещё нет слуха.
    NoEars,
    End(Result<Vec<Known>, String>),
}

/// Услышать записи: те, что уже слушали, берутся из файлов, остальные слушаются по очереди. Ждёт до
/// конца; последней приходит [`News::End`] или [`News::NoEars`].
pub fn hear(
    world: &dyn World,
    shelf: &Shelf,
    wanted: &[Wanted],
    stop: &AtomicBool,
    tell: &mut dyn FnMut(News),
) {
    let mut known = Vec::new();
    let mut left = Vec::new();
    for one in wanted {
        let name = one.path.file_name().unwrap_or_default().to_string_lossy();
        let key = match key(&one.path) {
            Ok(key) => key,
            Err(e) => return tell(News::End(Err(format!("запись «{name}» не читается: {e}")))),
        };
        match shelf.load(&key) {
            Some((file, hearing)) => known.push(Known {
                source: one.source,
                key,
                hearing: Arc::new(hearing),
                file,
            }),
            None => left.push((one, key)),
        }
    }
    if !left.is_empty() {
        if !world.ears().ready {
            return tell(News::NoEars);
        }
        tell(News::Start(left.iter().map(|(one, _)| one.seconds).sum()));
    }
    let mut before = 0.0;
    for (one, key) in left {
        let heard = shelf
            .place(&one.path, &key)
            .ok_or("некуда записать услышанное".to_string())
            .and_then(|out| {
                world.listen(&one.path, &out, stop, &mut |progress| {
                    tell(match progress {
                        Progress::Read(share) => News::Read(share),
                        Progress::Heard { seconds, words } => News::Heard {
                            seconds: before + seconds,
                            words,
                        },
                    })
                })?;
                let hearing = Hearing::load(&out).map_err(|e| format!("услышанное не прочиталось: {e}"))?;
                Ok((out, hearing))
            });
        match heard {
            Ok((file, hearing)) => known.push(Known {
                source: one.source,
                key,
                hearing: Arc::new(hearing),
                file,
            }),
            Err(why) => return tell(News::End(Err(why))),
        }
        before += one.seconds;
    }
    tell(News::End(Ok(known)));
}

/// Сколько кадров смотреть по обе стороны стыка.
const JOINT: usize = 64;

/// Продолжает ли звук `after` с кадра `from` звук `before`, который кончился перед кадром `to`: рекордер
/// просто начал новый файл. Скачок на стыке не больше тех, что в самом звуке рядом.
pub fn goes_on(before: &WavFile, to: u64, after: &WavFile, from: u64) -> bool {
    let channels = usize::from(before.info().channels);
    if channels != usize::from(after.info().channels) || before.info().sample_rate != after.info().sample_rate
    {
        return false;
    }
    let mut scratch = Vec::new();
    let mut read = |file: &WavFile, frame: u64| {
        let mut out = vec![0.0f32; JOINT * channels];
        let got = file.read(frame, &mut out, &mut scratch).unwrap_or(0);
        (got == JOINT).then_some(out)
    };
    let left = to.checked_sub(JOINT as u64).and_then(|frame| read(before, frame));
    let (Some(left), Some(right)) = (left, read(after, from)) else {
        return false;
    };
    (0..channels).all(|channel| {
        let samples =
            |side: &[f32]| -> Vec<f32> { side.iter().skip(channel).step_by(channels).copied().collect() };
        let (left, right) = (samples(&left), samples(&right));
        let step = |side: &[f32]| {
            side.windows(2)
                .fold(0.0f32, |most, pair| most.max((pair[1] - pair[0]).abs()))
        };
        let usual = step(&left).max(step(&right));
        (right[0] - left[left.len() - 1]).abs() <= 1.5 * usual + 1e-4
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_listener_speaks_in_lines() {
        let heard = read(r#"{"t":"heard","seconds":60.5,"of":100,"words":"споём все"}"#);
        assert!(matches!(
            heard,
            Some(Said::Progress(Progress::Heard { seconds, words })) if seconds == 60.5 && words == "споём все"
        ));
        let levels = read(r#"{"t":"levels","done":0.5}"#);
        assert!(matches!(levels, Some(Said::Progress(Progress::Read(done))) if done == 0.5));
        assert!(matches!(read(r#"{"t":"done"}"#), Some(Said::End(Ok(())))));
        let error = read(r#"{"t":"error","message":"нет файла"}"#);
        assert!(matches!(error, Some(Said::End(Err(why))) if why == "нет файла"));
        assert!(read("не json").is_none() && read(r#"{"t":"новое"}"#).is_none());
    }

    #[test]
    fn a_missing_program_is_told_in_words() {
        let helper = Helper::new(PathBuf::from("/нет/mixpilot-listen"));
        let here = Path::new("x");
        let result = helper.listen(here, here, here, &AtomicBool::new(false), &mut |_| {});
        assert!(result.unwrap_err().contains("нет программы mixpilot-listen"));
    }
}
