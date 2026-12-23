//! Уроки курса в папке уроков: список для начального экрана и открытие выбранного.
//!
//! У самостоятельной Studio уроки лежат рядом с программой, а записи к ним — в папке данных: они
//! большие и скачиваются отдельно. Урок называет запись путём от своей папки
//! (`../../Материалы/Проповедь/raw.wav`); [`StudioDisk`] находит её там, где она есть.

use crate::lesson::without_solution;
use mixpilot_editor_lesson::lesson::{AudioFormat, Disk, RealDisk, FILE};
use mixpilot_editor_lesson::{Lesson, ReferenceFiles};
use mixpilot_mchat::courses::CatalogLesson;
use mixpilot_mchat::media;
use std::path::{Component, Path, PathBuf};

/// Урок в списке.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: String,
    pub dir: PathBuf,
    pub title: String,
    pub description: String,
    pub module: String,
    pub order: f64,
    pub steps: usize,
    /// Записи урока, как они названы в хранилище: `Материалы/Проповедь/raw.wav`.
    pub recordings: Vec<String>,
    /// Решение преподавателя, с которым урок сравнивает работу. `None` — он обходится без решения.
    compared: Option<Compared>,
    /// Почему урок не открыть: файл урока не читается или просит того, чего программа не умеет.
    pub trouble: Option<String>,
}

/// Решение преподавателя, которое нужно уроку.
#[derive(Debug, Clone, PartialEq)]
struct Compared {
    /// Решение, которое приходит вместе с уроком.
    shipped: ReferenceFiles,
    /// Что сказать, пока его нет.
    without: &'static str,
}

/// Как у урока с решением преподавателя.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Solution {
    /// Решение пришло с уроком или не нужно ему.
    Fine,
    /// Нужно, а его нет: что об этом сказать.
    Missing(&'static str),
    /// Записано на этом компьютере: урок сравнивает работу с ним.
    Own,
}

/// Уроки курса по порядку.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Course {
    pub entries: Vec<Entry>,
    /// Почему уроков нет.
    pub problem: Option<String>,
}

/// Имя записи в хранилище для пути, который назвал урок из папки `lesson`. `None` — файл лежит у
/// самого урока и ставится вместе с ним.
fn stored(lesson: &Path, named: &Path) -> Option<String> {
    if named.starts_with(lesson) {
        return None;
    }
    let parts: Vec<&str> = named
        .components()
        .filter_map(|part| match part {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect();
    let at = parts.iter().rposition(|part| *part == media::FOLDER)?;
    let path = parts[at..].join("/");
    media::inside(&path).map(|_| path)
}

/// Диск, на котором записи лежат отдельно от уроков.
pub struct StudioDisk {
    lesson: PathBuf,
    /// Папки записей: своя, куда они скачиваются, и те, где уже могут лежать.
    places: Vec<PathBuf>,
}

impl StudioDisk {
    /// Диск для урока из папки `lesson`. Папка — полным путём: так же урок называет свои файлы.
    pub fn new(lesson: &Path, places: Vec<PathBuf>) -> StudioDisk {
        StudioDisk {
            lesson: std::path::absolute(lesson).unwrap_or_else(|_| lesson.to_path_buf()),
            places,
        }
    }
}

impl Disk for StudioDisk {
    fn find(&self, named: PathBuf) -> PathBuf {
        if named.is_file() {
            return named;
        }
        let Some(path) = stored(&self.lesson, &named) else {
            return named;
        };
        let found = media::find(&self.places, &path);
        // записи нигде нет: называем место, куда она скачается
        let own = || Some(self.places.first()?.join(media::inside(&path)?));
        found.or_else(own).unwrap_or(named)
    }

    fn exists(&self, path: &Path) -> bool {
        RealDisk.exists(path)
    }

    fn audio_format(&self, path: &Path) -> Result<AudioFormat, String> {
        RealDisk.audio_format(path)
    }
}

/// Диск для списка уроков: записи считаются скачанными, чтобы урок было видно и без них.
struct Listed {
    lesson: PathBuf,
}

impl Disk for Listed {
    fn exists(&self, path: &Path) -> bool {
        stored(&self.lesson, path).is_some() || RealDisk.exists(path)
    }

    fn audio_format(&self, path: &Path) -> Result<AudioFormat, String> {
        if stored(&self.lesson, path).is_none() {
            return RealDisk.audio_format(path);
        }
        // в список формат записи не попадает: годится любой
        Ok(AudioFormat {
            sample_rate: 48_000,
            channels: 2,
            bits: 24,
        })
    }
}

/// Почему урок не пройти в этой программе.
fn blocked(lesson: &Lesson) -> Option<String> {
    let blockers = lesson.blockers();
    (!blockers.is_empty()).then(|| format!("Урок пока не пройти в Studio: {}.", blockers.join("; ")))
}

impl Entry {
    /// Урок из папки `dir`. `None` — там не урок этого курса.
    fn read(dir: &Path) -> Option<Entry> {
        if !dir.join(FILE).is_file() {
            return None;
        }
        let id = dir.file_name()?.to_string_lossy().into_owned();
        if Lesson::kind_in(dir).is_some_and(|kind| kind != "editor") {
            return None;
        }
        let dir = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
        let disk = Listed { lesson: dir.clone() };
        let lesson = match Lesson::load_from(&dir, &disk) {
            Ok(lesson) => lesson,
            Err(e) => {
                return Some(Entry {
                    title: id.clone(),
                    id,
                    dir,
                    description: String::new(),
                    module: String::new(),
                    order: f64::MAX,
                    steps: 0,
                    recordings: Vec::new(),
                    compared: None,
                    trouble: Some(format!("Файл урока не читается: {e}")),
                });
            }
        };
        let mut recordings: Vec<String> = [&lesson.material, &lesson.screencast]
            .into_iter()
            .flatten()
            .filter_map(|file| stored(&dir, file))
            .collect();
        recordings.dedup();
        Some(Entry {
            trouble: blocked(&lesson),
            compared: without_solution(&lesson).map(|without| Compared {
                shipped: lesson.reference.clone(),
                without,
            }),
            steps: lesson.steps.len(),
            id: lesson.id,
            title: lesson.title,
            description: lesson.description,
            module: lesson.module,
            order: lesson.order,
            recordings,
            dir,
        })
    }

    /// Как у урока с решением преподавателя. `own` — папка решений, записанных на этом компьютере. На
    /// диск смотрит каждый раз: преподаватель записывает решение прямо в Studio.
    pub fn solution(&self, own: Option<&Path>) -> Solution {
        if own.is_some_and(|dir| ReferenceFiles::in_dir(&dir.join(&self.id)).recorded()) {
            return Solution::Own;
        }
        match &self.compared {
            Some(compared) if !compared.shipped.recorded() => Solution::Missing(compared.without),
            _ => Solution::Fine,
        }
    }

    /// Открыть урок. Записи ищутся в `places`.
    pub fn open(&self, places: &[PathBuf]) -> Result<Lesson, String> {
        let disk = StudioDisk::new(&self.dir, places.to_vec());
        let lesson = Lesson::load_from(&self.dir, &disk).map_err(|e| format!("Урок не открылся: {e}"))?;
        match blocked(&lesson) {
            Some(why) => Err(why),
            None => Ok(lesson),
        }
    }
}

impl Course {
    /// Прочитать уроки из папки `dir`: в каждой подпапке — урок. Уроки других курсов пропускаются.
    pub fn read(dir: &Path) -> Course {
        let folders = match std::fs::read_dir(dir) {
            Ok(folders) => folders,
            Err(e) => {
                return Course {
                    entries: Vec::new(),
                    problem: Some(format!("Папка уроков {} не открылась: {e}", dir.display())),
                };
            }
        };
        let mut entries: Vec<Entry> = folders
            .flatten()
            .map(|folder| folder.path())
            .filter(|path| path.is_dir())
            .filter_map(|path| Entry::read(&path))
            .collect();
        entries.sort_by(|a, b| a.order.total_cmp(&b.order).then_with(|| a.id.cmp(&b.id)));
        let problem = entries
            .is_empty()
            .then(|| format!("В папке {} уроков нет.", dir.display()));
        Course { entries, problem }
    }

    pub fn entry(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    /// Уроки по модулям курса, в том порядке, в каком модули идут.
    pub fn modules(&self) -> Vec<(&str, Vec<&Entry>)> {
        let mut modules: Vec<(&str, Vec<&Entry>)> = Vec::new();
        for entry in &self.entries {
            match modules.iter_mut().find(|(name, _)| *name == entry.module) {
                Some((_, entries)) => entries.push(entry),
                None => modules.push((&entry.module, vec![entry])),
            }
        }
        modules
    }

    /// Все ли уроки открываются: так папку уроков проверяет сборка установщика. В ответе — список
    /// уроков, в ошибке — что не так.
    pub fn check(&self) -> Result<String, String> {
        if let Some(problem) = &self.problem {
            return Err(problem.clone());
        }
        let mut bad = Vec::new();
        let mut list = String::new();
        for entry in &self.entries {
            if let Some(why) = &entry.trouble {
                bad.push(format!("{}: {why}", entry.id));
            }
            let recordings = match entry.recordings.as_slice() {
                [] => String::new(),
                names => format!(", записи: {}", names.join(", ")),
            };
            let solution = match entry.solution(None) {
                Solution::Missing(_) => ", решения преподавателя ещё нет",
                Solution::Fine | Solution::Own => "",
            };
            list += &format!(
                "{}: {} — шагов {}{recordings}{solution}\n",
                entry.id, entry.title, entry.steps
            );
        }
        if bad.is_empty() {
            Ok(format!("{list}Уроков: {}, открываются все", self.entries.len()))
        } else {
            Err(bad.join("\n"))
        }
    }

    /// Уроки для каталога на сайте: по нему преподаватель привязывает практику к курсу. Урок,
    /// который не открыть, туда не идёт.
    pub fn catalog(&self) -> Vec<CatalogLesson> {
        self.entries
            .iter()
            .filter(|entry| entry.trouble.is_none())
            .map(|entry| CatalogLesson {
                id: entry.id.clone(),
                title: entry.title.clone(),
                module: Some(entry.module.clone()).filter(|module| !module.is_empty()),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe;

    /// Курс проверки: пробный урок со своей записью, урок с записью из хранилища, урок другого
    /// курса, испорченный урок и посторонняя папка.
    fn course(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mixpilot-studio-course-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let lessons = dir.join("lessons");
        std::fs::create_dir_all(&lessons).unwrap();
        probe::write(&lessons).unwrap();
        let lesson = |id: &str, text: &str| {
            std::fs::create_dir_all(lessons.join(id)).unwrap();
            std::fs::write(lessons.join(id).join("lesson.yaml"), text).unwrap();
        };
        lesson(
            "speech-01",
            "version: 2\nkind: editor\nid: speech-01\ntitle: Речь\nmodule: Монтаж\norder: 1.1\n\
             material: ../../Материалы/Речь/raw.wav\nsteps:\n  - id: a\n    title: Шаг\n    text: Слушай.\n",
        );
        lesson("stage-01", "version: 1\nid: stage-01\ntitle: Сцена\n");
        lesson("radio-01", "version: 2\nkind: rf\nid: radio-01\ntitle: Радио\n");
        lesson("broken-01", "version: 2\nkind: editor\nid: broken-01\n");
        std::fs::create_dir_all(lessons.join("_presets")).unwrap();
        dir
    }

    #[test]
    fn the_list_shows_this_course_only_and_in_its_order() {
        let dir = course("list");
        let course = Course::read(&dir.join("lessons"));
        assert_eq!(course.problem, None);
        let ids: Vec<&str> = course.entries.iter().map(|entry| entry.id.as_str()).collect();
        assert_eq!(ids, ["speech-01", "probe-trim-01", "broken-01"]);
        let modules: Vec<(&str, usize)> = course
            .modules()
            .iter()
            .map(|(name, entries)| (*name, entries.len()))
            .collect();
        assert_eq!(modules, [("Монтаж", 1), ("Проба", 1), ("", 1)]);

        // записи урока ещё не скачаны, а он в списке целый
        let speech = course.entry("speech-01").unwrap();
        assert_eq!((speech.steps, &speech.trouble), (1, &None));
        assert_eq!(speech.recordings, ["Материалы/Речь/raw.wav"]);
        // запись, которая лежит у самого урока, скачивать не нужно
        assert_eq!(course.entry("probe-trim-01").unwrap().recordings, [""; 0]);
        // испорченный урок виден вместе с причиной, но в каталог сайта не идёт
        let why = course.entry("broken-01").unwrap().trouble.clone().unwrap();
        assert!(why.starts_with("Файл урока не читается"), "{why}");
        let catalog: Vec<String> = course.catalog().into_iter().map(|lesson| lesson.id).collect();
        assert_eq!(catalog, ["speech-01", "probe-trim-01"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_folder_of_lessons_is_checked_before_it_goes_into_the_installer() {
        let dir = course("check");
        let lessons = dir.join("lessons");
        let why = Course::read(&lessons).check().unwrap_err();
        assert!(
            why.starts_with("broken-01: Файл урока не читается") && why.lines().count() == 1,
            "{why}"
        );
        std::fs::remove_dir_all(lessons.join("broken-01")).unwrap();
        let list = Course::read(&lessons).check().unwrap();
        assert!(
            list.contains("speech-01") && list.contains("Материалы/Речь/raw.wav"),
            "{list}"
        );
        assert!(list.ends_with("Уроков: 2, открываются все"), "{list}");
        // пробный урок сравнивает работу с решением преподавателя, а его ещё не записали
        let line = |list: &str, id: &str| list.lines().find(|line| line.starts_with(id)).unwrap().to_owned();
        let wanted = "решения преподавателя ещё нет";
        assert!(line(&list, "probe-trim-01").ends_with(wanted), "{list}");
        assert!(!line(&list, "speech-01").contains(wanted), "{list}");
        std::fs::write(lessons.join("probe-trim-01").join("reference.mixproj"), "").unwrap();
        let list = Course::read(&lessons).check().unwrap();
        assert!(!list.contains(wanted), "{list}");
        assert!(Course::read(&dir.join("nowhere")).check().is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_recording_is_found_wherever_it_lies() {
        let dir = course("find");
        let course = Course::read(&dir.join("lessons"));
        let speech = course.entry("speech-01").unwrap();
        let (own, near) = (dir.join("own"), dir.join("near"));
        let places = [own.clone(), near.clone()];
        // нигде нет: урок называет место, куда она скачается
        let why = speech.open(&places).unwrap_err();
        let expected = own.join("Речь").join("raw.wav");
        assert!(why.contains(&expected.display().to_string()), "{why}");

        std::fs::create_dir_all(near.join("Речь")).unwrap();
        probe::write_tone(&near.join("Речь").join("raw.wav"), 1).unwrap();
        let lesson = speech.open(&places).unwrap();
        assert_eq!(lesson.material, Some(near.join("Речь").join("raw.wav")));

        // своя папка главнее соседской
        std::fs::create_dir_all(own.join("Речь")).unwrap();
        probe::write_tone(&own.join("Речь").join("raw.wav"), 1).unwrap();
        assert_eq!(speech.open(&places).unwrap().material, Some(expected));
        // урок со своей записью открывается без хранилища
        assert!(course.entry("probe-trim-01").unwrap().open(&[]).is_ok());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_missing_folder_is_told_about() {
        let dir = course("missing");
        let course = Course::read(&dir.join("nowhere"));
        assert!(course.problem.unwrap().contains("nowhere"));
        std::fs::create_dir_all(dir.join("empty")).unwrap();
        assert!(Course::read(&dir.join("empty")).problem.is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_paths_of_the_storage_are_asked_from_it() {
        let lesson = Path::new("/p/lessons/a");
        let named = |path: &str| stored(lesson, Path::new(path));
        assert_eq!(
            named("/p/Материалы/Речь/raw.wav").as_deref(),
            Some("Материалы/Речь/raw.wav")
        );
        assert_eq!(named("/p/lessons/a/media/talk.wav"), None);
        assert_eq!(named("/p/lessons/a/Материалы/talk.wav"), None);
        assert_eq!(named("/p/media/talk.wav"), None);
        assert_eq!(named("/p/Материалы"), None);
    }
}
