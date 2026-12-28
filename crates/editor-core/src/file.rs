//! Файл проекта.
//!
//! Проект лежит на диске понятным текстом (JSON). Сохранение не портит прежний файл: новый
//! пишется рядом и только целиком записанным встаёт на место старого, а старый остаётся
//! под именем с окончанием `.bak`.
//!
//! Записи, которые лежат в папке проекта, записываются в файл относительно неё: папку можно
//! перенести на другой диск или другой компьютер, и проект откроется.

use crate::effect::EffectKind;
use crate::model::{Project, TrackId};
use crate::time::TICKS_PER_SECOND;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf, MAIN_SEPARATOR};

/// Расширение файла проекта.
pub const EXTENSION: &str = "mixproj";
const FORMAT: &str = "mixpilot-project";
/// Самый новый формат, который редактор читает. Формат 2 появился вместе с компрессором,
/// де-эссером, лимитером и ревербератором, формат 3 — вместе с эффектами мастера, формат 4 — вместе
/// с задержкой дорожек.
const VERSION: u32 = 4;

/// Каким форматом записать проект: самым старым из тех, что вмещают его целиком. Такой проект
/// открывает и прежняя версия редактора, а более новый она не читает и по номеру формата говорит,
/// что редактор пора обновить. Без номера она открыла бы и проект с эффектами на мастере или с
/// задержкой дорожек, но без них: незнакомое поле пропустила бы молча.
fn version_of(project: &Project) -> u32 {
    if project.tracks.iter().any(|track| !track.delay.is_zero()) {
        return 4;
    }
    if !project.master.fx.is_empty() {
        return 3;
    }
    let newer = project.tracks.iter().flat_map(|track| &track.fx).any(|effect| {
        matches!(
            effect.kind,
            EffectKind::Compressor(_)
                | EffectKind::DeEsser(_)
                | EffectKind::Limiter(_)
                | EffectKind::Reverb(_)
        )
    });
    if newer {
        2
    } else {
        1
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectFile {
    format: String,
    version: u32,
    ticks_per_second: i64,
    project: Project,
    #[serde(default, skip_serializing_if = "Look::is_plain", deserialize_with = "look")]
    look: Look,
}

/// Как человек разложил проект на экране. Звука это не меняет, поэтому лежит в файле рядом с
/// проектом, а не в нём самом: отмена этого не трогает, и формат от этого не новее.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Look {
    /// Дорожки, у которых своя высота: во сколько раз они выше остальных.
    pub track_heights: BTreeMap<TrackId, f32>,
}

impl Look {
    /// Рассказать не о чем: всё как у нового проекта.
    pub fn is_plain(&self) -> bool {
        *self == Look::default()
    }
}

/// Непонятный вид — не повод не открыть проект: тогда всё на экране как у нового.
fn look<'de, D: Deserializer<'de>>(from: D) -> Result<Look, D::Error> {
    let value = serde_json::Value::deserialize(from)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

#[derive(Debug)]
pub enum FileError {
    Io(PathBuf, io::Error),
    /// Файл не читается как проект.
    Format(String),
}

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FileError::Io(path, e) => write!(f, "{}: {e}", path.display()),
            FileError::Format(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for FileError {}

impl FileError {
    /// Причина без пути: там, где имя файла человек и так видит, и в журнале, где путям не место.
    pub fn why(&self) -> String {
        match self {
            FileError::Io(_, e) => e.to_string(),
            FileError::Format(why) => why.clone(),
        }
    }
}

fn is_absolute(path: &str) -> bool {
    let bytes = path.as_bytes();
    path.starts_with('/')
        || path.starts_with('\\')
        || (bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'/' | b'\\'))
}

/// Путь записи для файла проекта: относительно папки проекта, если запись лежит в ней.
fn stored_path(dir: &Path, path: &str) -> String {
    match Path::new(path).strip_prefix(dir) {
        Ok(inside) if !inside.as_os_str().is_empty() => inside.to_string_lossy().replace('\\', "/"),
        _ => path.to_string(),
    }
}

/// Полный путь записи по тому, что написано в файле проекта.
fn full_path(dir: &Path, stored: &str) -> String {
    if is_absolute(stored) {
        return stored.to_string();
    }
    let native: String = stored
        .chars()
        .map(|c| if c == '/' { MAIN_SEPARATOR } else { c })
        .collect();
    dir.join(native).to_string_lossy().into_owned()
}

/// Текст файла проекта. `dir` — папка, где файл будет лежать.
pub fn to_text(project: &Project, dir: &Path) -> String {
    to_text_with(project, &Look::default(), dir)
}

fn to_text_with(project: &Project, look: &Look, dir: &Path) -> String {
    let mut project = project.clone();
    for source in &mut project.sources {
        source.path = stored_path(dir, &source.path);
    }
    let file = ProjectFile {
        format: FORMAT.into(),
        version: version_of(&project),
        ticks_per_second: TICKS_PER_SECOND,
        project,
        look: look.clone(),
    };
    let mut text = serde_json::to_string_pretty(&file).expect("проект всегда записывается в JSON");
    text.push('\n');
    text
}

/// Разобрать текст файла проекта. `dir` — папка, где файл лежит.
pub fn from_text(text: &str, dir: &Path) -> Result<Project, FileError> {
    from_text_with(text, dir).map(|(project, _)| project)
}

fn from_text_with(text: &str, dir: &Path) -> Result<(Project, Look), FileError> {
    // сначала только шапка: по ней понятно, что это за файл, даже если остальное устроено иначе
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Head {
        format: Option<String>,
        version: Option<u32>,
        ticks_per_second: Option<i64>,
    }
    let head: Head = serde_json::from_str(text)
        .map_err(|e| FileError::Format(format!("файл не читается как проект ({e})")))?;
    if head.format.as_deref() != Some(FORMAT) {
        return Err(FileError::Format("это не проект MixPilot Studio".into()));
    }
    match head.version {
        Some(v) if (1..=VERSION).contains(&v) => {}
        Some(v) if v > VERSION => {
            return Err(FileError::Format(format!(
                "проект записан более новой версией Studio (формат {v}): обновите Studio"
            )))
        }
        _ => return Err(FileError::Format("в проекте не указана версия формата".into())),
    }
    if head.ticks_per_second != Some(TICKS_PER_SECOND) {
        return Err(FileError::Format("в проекте другая единица времени".into()));
    }
    let file: ProjectFile =
        serde_json::from_str(text).map_err(|e| FileError::Format(format!("проект повреждён: {e}")))?;
    let mut project = file.project;
    for source in &mut project.sources {
        source.path = full_path(dir, &source.path);
    }
    project
        .validate()
        .map_err(|why| FileError::Format(format!("проект повреждён: {why}")))?;
    Ok((project, file.look))
}

fn parent_of(path: &Path) -> &Path {
    match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    }
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Сохранить проект. Прежний файл остаётся рядом с окончанием `.bak`.
pub fn save(path: &Path, project: &Project) -> Result<(), FileError> {
    save_with(path, project, &Look::default())
}

/// Сохранить проект и то, как он разложен на экране.
pub fn save_with(path: &Path, project: &Project, look: &Look) -> Result<(), FileError> {
    write(path, project, look, true)
}

/// Записать копию проекта на случай сбоя (автосохранение). Пишется так же надёжно, как сам
/// проект, только прежняя копия в `.bak` не остаётся: нужна одна последняя. Пути записей в копии
/// считаются от её папки, как в проекте, поэтому копия, которая лежит рядом с проектом, читается
/// так же, как он.
pub fn save_copy(path: &Path, project: &Project, look: &Look) -> Result<(), FileError> {
    write(path, project, look, false)
}

fn write(path: &Path, project: &Project, look: &Look, keep_old: bool) -> Result<(), FileError> {
    let text = to_text_with(project, look, parent_of(path));
    let tmp = with_suffix(path, ".tmp");
    let io_err = |p: &Path| {
        let p = p.to_path_buf();
        move |e| FileError::Io(p, e)
    };
    {
        let mut file = File::create(&tmp).map_err(io_err(&tmp))?;
        file.write_all(text.as_bytes()).map_err(io_err(&tmp))?;
        // данные должны дойти до диска раньше, чем новый файл встанет на место старого
        file.sync_all().map_err(io_err(&tmp))?;
    }
    if keep_old && path.exists() {
        let bak = with_suffix(path, ".bak");
        fs::copy(path, &bak).map_err(io_err(&bak))?;
    }
    fs::rename(&tmp, path).map_err(io_err(path))?;
    Ok(())
}

pub fn load(path: &Path) -> Result<Project, FileError> {
    load_with(path).map(|(project, _)| project)
}

/// Прочитать проект и то, как он был разложен на экране.
pub fn load_with(path: &Path) -> Result<(Project, Look), FileError> {
    let text = fs::read_to_string(path).map_err(|e| FileError::Io(path.to_path_buf(), e))?;
    from_text_with(&text, parent_of(path))
}
