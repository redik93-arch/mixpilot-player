//! Автосохранение: копия проекта на случай, если редактор закроется, не сохранив правки.
//!
//! Пока в проекте есть правки, которых нет в его файле, редактор раз в минуту пишет копию
//! проекта. Копия проекта с файлом лежит рядом с ним: `песня.mixproj.autosave`. Копия проекта
//! без файла лежит в папке автосохранений под своим именем, а рядом с ней замок: его держит
//! открытым тот редактор, чья это копия, поэтому другой редактор, открытый в то же время, её
//! не трогает. Проект сохранили, закрыли или отменили правки до сохранённого — копия больше не
//! нужна и удаляется. Остаётся она только после сбоя, и тогда редактор предлагает её вернуть.

use mixpilot_editor_core::{file, Project};
use mixpilot_editor_lesson::stamp::{self, Civil};
use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

/// Как часто пишется копия, пока есть несохранённые правки.
pub const EVERY: Duration = Duration::from_secs(60);

/// Окончание копии, которая лежит рядом с проектом.
const SUFFIX: &str = ".autosave";
/// Окончание замка рядом с копией проекта без файла.
const LOCK: &str = ".lock";

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Где лежит копия проекта, у которого есть файл `project`.
pub fn copy_of(project: &Path) -> PathBuf {
    with_suffix(project, SUFFIX)
}

fn lock_of(copy: &Path) -> PathBuf {
    with_suffix(copy, LOCK)
}

/// Папка для копий проектов без файла: среди данных программ этого пользователя. `None` —
/// такой папки нет, и проекты без файла не копируются.
pub fn default_dir(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    dir_for(cfg!(windows), env)
}

fn dir_for(windows: bool, env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let named = |name: &str| {
        env(name)
            .filter(|value| !value.trim().is_empty())
            .map(PathBuf::from)
    };
    if windows {
        Some(
            named("LOCALAPPDATA")?
                .join("MixPilot")
                .join("editor")
                .join("autosave"),
        )
    } else {
        let state = named("XDG_STATE_HOME").or_else(|| Some(named("HOME")?.join(".local").join("state")))?;
        Some(state.join("mixpilot-editor").join("autosave"))
    }
}

/// Когда менялся файл, в миллисекундах от 1970 года.
fn modified_ms(path: &Path) -> Option<i64> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    Some(modified.duration_since(UNIX_EPOCH).ok()?.as_millis() as i64)
}

/// Когда записана копия, по часам этого компьютера: «21:15» сегодня, «28.11, 21:15» в другой
/// день этого года, «28.11.2025, 21:15» в другом году.
pub fn saved_text(saved_ms: i64, now_ms: i64, local_now: Civil) -> String {
    // пояс — целые минуты, а между двумя взглядами на часы могли пройти миллисекунды
    let offset = ((local_now.unix_ms() - now_ms) as f64 / 60_000.0).round() as i64 * 60_000;
    let saved = Civil::from_unix_ms(saved_ms + offset);
    let today = Civil::from_unix_ms(now_ms + offset);
    let time = format!("{:02}:{:02}", saved.hour, saved.minute);
    if saved.year != today.year {
        format!("{:02}.{:02}.{}, {time}", saved.day, saved.month, saved.year)
    } else if (saved.month, saved.day) != (today.month, today.day) {
        format!("{:02}.{:02}, {time}", saved.day, saved.month)
    } else {
        time
    }
}

/// Копия проекта, оставшаяся после сбоя.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leftover {
    /// Файл копии.
    pub copy: PathBuf,
    /// Файл проекта, если он у проекта был.
    pub project: Option<PathBuf>,
    /// Когда записана копия, миллисекунды от 1970 года.
    pub saved_ms: i64,
}

impl Leftover {
    /// Когда записана копия, словами для человека.
    pub fn when(&self) -> String {
        saved_text(self.saved_ms, stamp::now_ms(), stamp::local_now())
    }
}

/// Копия проекта `project`, если она не старше его файла: правки в ней сделаны после того, как
/// файл сохранили в последний раз.
pub fn newer_copy(project: &Path) -> Option<Leftover> {
    let copy = copy_of(project);
    let saved_ms = modified_ms(&copy)?;
    // часы файловой системы бывают грубыми: копия, записанная в ту же секунду, всё равно новее,
    // потому что после сохранения копия удаляется
    (saved_ms >= modified_ms(project)?).then(|| Leftover {
        copy,
        project: Some(project.to_path_buf()),
        saved_ms,
    })
}

/// Брошенные копии проектов без файла в папке `dir`: редакторы, которые их писали, закрылись, не
/// убрав их. Копии редакторов, открытых сейчас, сюда не попадают. Самая новая первой.
pub fn leftovers(dir: &Path) -> Vec<Leftover> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<Leftover> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == file::EXTENSION))
        .filter(|copy| !held(copy))
        .filter_map(|copy| {
            Some(Leftover {
                saved_ms: modified_ms(&copy)?,
                copy,
                project: None,
            })
        })
        .collect();
    found.sort_by(|a, b| b.saved_ms.cmp(&a.saved_ms).then_with(|| a.copy.cmp(&b.copy)));
    found
}

/// Копию держит открытый сейчас редактор.
fn held(copy: &Path) -> bool {
    let Ok(lock) = File::options().read(true).write(true).open(lock_of(copy)) else {
        return false;
    };
    // удалось взять замок — значит, его никто не держит; он отпускается, когда файл закрывается
    matches!(lock.try_lock(), Err(TryLockError::WouldBlock))
}

/// Взять замок копии. `None` — замок держит другой редактор или его не открыть.
fn take_lock(copy: &Path) -> Option<File> {
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_of(copy))
        .ok()?;
    lock.try_lock().ok()?;
    Some(lock)
}

/// Удалить брошенную копию вместе с её замком.
pub fn remove(leftover: &Leftover) {
    let _ = fs::remove_file(&leftover.copy);
    if leftover.project.is_none() {
        let _ = fs::remove_file(lock_of(&leftover.copy));
    }
}

/// Автосохранение одного редактора.
#[derive(Debug)]
pub struct Autosave {
    on: bool,
    /// Папка для копий проектов без файла.
    dir: Option<PathBuf>,
    every: Duration,
    /// Копия нынешнего проекта, если она уже заведена.
    copy: Option<PathBuf>,
    /// Замок копии проекта без файла: открыт, пока копия принадлежит этому редактору.
    lock: Option<File>,
    /// Какое состояние проекта лежит в копии: эпоха сессии и номер состояния.
    written: Option<(u64, u64)>,
    /// С какого момента отсчитывается время до следующей копии.
    since: Option<Instant>,
    /// Когда пора писать копию: в проекте есть правки, которых в копии ещё нет.
    due: Option<Instant>,
    /// О неудачной записи уже сказано: до удачной записи не повторять.
    complained: bool,
}

impl Default for Autosave {
    fn default() -> Self {
        Autosave::off()
    }
}

impl Autosave {
    /// Без автосохранения: так редактор работает в тестах и в проверке сборки.
    pub fn off() -> Autosave {
        Autosave {
            on: false,
            dir: None,
            every: EVERY,
            copy: None,
            lock: None,
            written: None,
            since: None,
            due: None,
            complained: false,
        }
    }

    /// Копия раз в `every`, пока есть несохранённые правки; копии проектов без файла — в `dir`.
    pub fn new(dir: Option<PathBuf>, every: Duration) -> Autosave {
        Autosave {
            on: true,
            dir,
            every,
            ..Autosave::off()
        }
    }

    pub fn is_on(&self) -> bool {
        self.on
    }

    /// Папка для копий проектов без файла.
    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    /// Копия нынешнего проекта, если она заведена.
    pub fn copy(&self) -> Option<&Path> {
        self.copy.as_deref()
    }

    /// Когда пора писать следующую копию: в проекте есть правки, которых в копии ещё нет. К этому
    /// времени окно должно проснуться само, даже если к нему никто не притрагивается.
    pub fn due(&self) -> Option<Instant> {
        self.due
    }

    /// Убрать копию с диска; отсчёт до следующей начнётся с новой правки.
    pub(crate) fn discard(&mut self) {
        self.remove_copy();
        self.since = None;
    }

    fn remove_copy(&mut self) {
        if let Some(copy) = self.copy.take() {
            let _ = fs::remove_file(&copy);
            // замок сначала закрыть: открытый файл Windows удалила бы только после закрытия
            if self.lock.take().is_some() {
                let _ = fs::remove_file(lock_of(&copy));
            }
        }
        self.written = None;
    }

    /// Проект сохранили в `project`: копии больше не нужны, ни своя, ни оставшаяся рядом с
    /// файлом от прошлого раза.
    pub(crate) fn saved(&mut self, project: &Path) {
        self.discard();
        let _ = fs::remove_file(copy_of(project));
    }

    /// Взять брошенную копию себе: проект из неё открыт, и дальше его копия пишется в неё же.
    /// Копию проекта без файла берёт только тот, кто взял её замок: если её успел взять другой
    /// редактор, этот заведёт себе новую.
    pub(crate) fn adopt(&mut self, leftover: &Leftover) {
        self.discard();
        match &leftover.project {
            Some(_) => self.copy = Some(leftover.copy.clone()),
            None => {
                if let Some(lock) = take_lock(&leftover.copy) {
                    self.lock = Some(lock);
                    self.copy = Some(leftover.copy.clone());
                }
            }
        }
    }

    /// Записать копию, если пора. `key` — эпоха сессии и номер состояния проекта, `dirty` — в
    /// проекте есть правки, которых нет в его файле `file`. Возвращает ошибку записи, о которой
    /// ещё не говорили.
    pub(crate) fn tick(
        &mut self,
        now: Instant,
        project: &Project,
        file: Option<&Path>,
        dirty: bool,
        key: (u64, u64),
    ) -> Option<String> {
        self.due = None;
        if !self.on {
            return None;
        }
        if !dirty {
            self.discard();
            return None;
        }
        if self.written == Some(key) {
            return None;
        }
        let since = *self.since.get_or_insert(now);
        if now.saturating_duration_since(since) < self.every {
            self.due = Some(since + self.every);
            return None;
        }
        self.since = Some(now);
        // проект получает файл только сохранением, а оно убирает копию проекта без файла; копия
        // проекта без файла заводится всегда вместе с замком
        let target = match (file, &self.copy) {
            (Some(project), _) => copy_of(project),
            (None, Some(copy)) => copy.clone(),
            (None, None) => match self.claim() {
                Ok(Some(copy)) => copy,
                Ok(None) => return None,
                Err(why) => return self.complain(why),
            },
        };
        match file::save_copy(&target, project) {
            Ok(()) => {
                self.copy = Some(target);
                self.written = Some(key);
                self.complained = false;
                None
            }
            Err(e) => self.complain(e.to_string()),
        }
    }

    fn complain(&mut self, why: String) -> Option<String> {
        (!std::mem::replace(&mut self.complained, true)).then_some(why)
    }

    /// Завести копию проекта без файла: новое имя в папке автосохранений и замок на нём.
    /// `Ok(None)` — папки нет, и такие проекты не копируются.
    fn claim(&mut self) -> Result<Option<PathBuf>, String> {
        self.claim_as(&format!("{}-{}", stamp::now_ms(), std::process::id()))
    }

    /// Завести копию под именем `base`, а если оно занято — `base-1`, `base-2` и так далее.
    fn claim_as(&mut self, base: &str) -> Result<Option<PathBuf>, String> {
        let Some(dir) = &self.dir else {
            return Ok(None);
        };
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for n in 0..100 {
            let name = match n {
                0 => format!("{base}.{}", file::EXTENSION),
                _ => format!("{base}-{n}.{}", file::EXTENSION),
            };
            let copy = dir.join(name);
            if copy.exists() {
                continue;
            }
            if let Some(lock) = take_lock(&copy) {
                self.lock = Some(lock);
                self.copy = Some(copy.clone());
                return Ok(Some(copy));
            }
        }
        Err(format!("{}: не нашлось свободного имени", dir.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        }
    }

    #[test]
    fn copies_of_unsaved_projects_live_with_the_users_program_data() {
        let windows = env(&[("LOCALAPPDATA", r"C:\Users\ученик\AppData\Local"), ("HOME", "/h")]);
        assert_eq!(
            dir_for(true, &windows),
            Some(
                PathBuf::from(r"C:\Users\ученик\AppData\Local")
                    .join("MixPilot")
                    .join("editor")
                    .join("autosave")
            )
        );
        assert_eq!(dir_for(true, &env(&[("LOCALAPPDATA", " ")])), None);
        assert_eq!(dir_for(true, &env(&[])), None);
        assert_eq!(
            dir_for(false, &env(&[("XDG_STATE_HOME", "/s"), ("HOME", "/h")])),
            Some(PathBuf::from("/s/mixpilot-editor/autosave"))
        );
        assert_eq!(
            dir_for(false, &env(&[("XDG_STATE_HOME", ""), ("HOME", "/h")])),
            Some(PathBuf::from("/h/.local/state/mixpilot-editor/autosave"))
        );
        assert_eq!(dir_for(false, &env(&[])), None);
    }

    #[test]
    fn the_folder_is_chosen_by_the_system_the_editor_runs_on() {
        let both = env(&[("LOCALAPPDATA", r"C:\L"), ("HOME", "/h")]);
        let expected = if cfg!(windows) {
            PathBuf::from(r"C:\L")
                .join("MixPilot")
                .join("editor")
                .join("autosave")
        } else {
            PathBuf::from("/h/.local/state/mixpilot-editor/autosave")
        };
        assert_eq!(default_dir(&both), Some(expected));
    }

    #[test]
    fn a_taken_name_is_skipped() {
        let dir = std::env::temp_dir().join(format!("mixpilot-autosave-names-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        // занято: файл без замка и замок, который держат
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("7.mixproj"), "").unwrap();
        let held_lock = take_lock(&dir.join("7-1.mixproj")).expect("замок взят");
        let mut autosave = Autosave::new(Some(dir.clone()), EVERY);
        let copy = dir.join("7-2.mixproj");
        assert_eq!(autosave.claim_as("7"), Ok(Some(copy.clone())));
        assert_eq!(autosave.copy(), Some(copy.as_path()));
        assert!(held(&copy), "замок новой копии держит этот редактор");
        drop(held_lock);
        // без папки копий имени не заводят
        assert_eq!(Autosave::new(None, EVERY).claim_as("7"), Ok(None));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_copy_of_a_project_sits_next_to_it() {
        assert_eq!(
            copy_of(Path::new("/проекты/песня.mixproj")),
            PathBuf::from("/проекты/песня.mixproj.autosave")
        );
        assert_eq!(
            lock_of(Path::new("/копии/1-2.mixproj")),
            PathBuf::from("/копии/1-2.mixproj.lock")
        );
    }

    #[test]
    fn the_time_of_a_copy_is_read_on_the_local_clock() {
        // 29.11.2026 14:15 всемирного времени; на часах компьютера UTC+7
        let now = Civil {
            year: 2026,
            month: 11,
            day: 29,
            hour: 14,
            minute: 15,
            second: 7,
            millis: 0,
        }
        .unix_ms();
        let local = Civil::from_unix_ms(now + 7 * 3_600_000 + 3);
        let minutes = |m: i64| now - m * 60_000;
        assert_eq!(saved_text(minutes(5), now, local), "21:10");
        // по всемирному времени это было вчера, а по местным часам уже сегодня
        assert_eq!(saved_text(minutes(18 * 60 + 15), now, local), "03:00");
        assert_eq!(saved_text(minutes(22 * 60), now, local), "28.11, 23:15");
        assert_eq!(
            saved_text(minutes(400 * 24 * 60), now, local),
            "25.10.2025, 21:15"
        );
        // то же число месяцем раньше
        assert_eq!(saved_text(minutes(31 * 24 * 60), now, local), "29.10, 21:15");
        // за миг до новой минуты: часы спросили на 3 мс позже, но это ещё прошлая минута
        assert_eq!(saved_text(now - 7_001, now, local), "21:14");
        // западнее нуля, UTC−3: по всемирному времени тот же день, а по местным часам вчера;
        // часы спросили на миг раньше, чем всемирное время
        let west = Civil::from_unix_ms(now - 3 * 3_600_000 - 4);
        assert_eq!(saved_text(minutes(0), now, west), "11:15");
        assert_eq!(saved_text(minutes(12 * 60), now, west), "28.11, 23:15");
        // по местным часам ещё вчера, а по всемирному времени уже сегодня: «сегодня» — по местным
        let night = now - 13 * 3_600_000;
        let west_night = Civil::from_unix_ms(night - 3 * 3_600_000);
        assert_eq!(saved_text(night - 10 * 60_000, night, west_night), "22:05");
    }
}
