//! Свои проекты, которые открывали последними: список на начальном экране.
//!
//! У каждого человека список свой: за одним компьютером занимаются несколько. Проекты уроков сюда
//! не попадают — они лежат в папке ученика и открываются из отчёта.

use mixpilot_mchat::files;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// Сколько проектов помнить.
const MOST: usize = 8;

/// Проект из списка.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub path: PathBuf,
    /// Когда открывали или сохраняли, миллисекунды от 1970 года.
    pub at: i64,
}

impl Project {
    /// Имя для показа: имя файла без расширения.
    pub fn name(&self) -> String {
        self.path
            .file_stem()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

/// Список на диске: `recent.json` в папке данных.
#[derive(Debug)]
pub struct Recent {
    file: PathBuf,
    all: Map<String, Value>,
}

impl Recent {
    /// Прочитать список. Испорченный файл — пустой список: терять в нём нечего.
    pub fn open(data: &Path) -> Recent {
        let file = data.join("recent.json");
        let all = match files::read_json(&file) {
            Ok(Some(Value::Object(all))) => all,
            _ => Map::new(),
        };
        Recent { file, all }
    }

    /// Проекты человека, новые первыми. Тех, которых на диске уже нет, в списке нет.
    pub fn of(&self, user: &str) -> Vec<Project> {
        self.list(user)
            .into_iter()
            .filter(|project| project.path.is_file())
            .collect()
    }

    fn list(&self, user: &str) -> Vec<Project> {
        let Some(list) = self.all.get(user).and_then(Value::as_array) else {
            return Vec::new();
        };
        list.iter()
            .filter_map(|project| {
                Some(Project {
                    path: PathBuf::from(project.get("path")?.as_str()?),
                    at: project.get("at").and_then(Value::as_i64).unwrap_or(0),
                })
            })
            .collect()
    }

    /// Проект открыли или сохранили: он встаёт первым.
    pub fn add(&mut self, user: &str, path: &Path, at: i64) -> std::io::Result<()> {
        let mut list = self.list(user);
        list.retain(|project| project.path != path);
        list.insert(
            0,
            Project {
                path: path.to_path_buf(),
                at,
            },
        );
        list.truncate(MOST);
        self.write(user, &list)
    }

    /// Убрать проект из списка. Сам файл остаётся.
    pub fn remove(&mut self, user: &str, path: &Path) -> std::io::Result<()> {
        let mut list = self.list(user);
        list.retain(|project| project.path != path);
        self.write(user, &list)
    }

    fn write(&mut self, user: &str, list: &[Project]) -> std::io::Result<()> {
        let list: Vec<Value> = list
            .iter()
            .map(|project| json!({ "path": project.path.to_string_lossy(), "at": project.at }))
            .collect();
        self.all.insert(user.to_string(), Value::Array(list));
        files::write_json(&self.file, &Value::Object(self.all.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everybody_has_a_list_of_their_own() {
        let dir = std::env::temp_dir().join(format!("mixpilot-studio-recent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let project = |name: &str| {
            let path = dir.join(format!("{name}.mixproj"));
            std::fs::write(&path, "{}").unwrap();
            path
        };
        let mut recent = Recent::open(&dir);
        for n in 0..10 {
            recent.add("anna", &project(&format!("p{n}")), n).unwrap();
        }
        recent.add("boris", &project("свой"), 5).unwrap();
        // снова открытый встаёт первым и не повторяется
        recent.add("anna", &dir.join("p4.mixproj"), 20).unwrap();

        let recent = Recent::open(&dir);
        let names: Vec<String> = recent.of("anna").iter().map(Project::name).collect();
        assert_eq!(names, ["p4", "p9", "p8", "p7", "p6", "p5", "p3", "p2"]);
        assert_eq!(recent.of("anna")[0].at, 20);
        assert_eq!(recent.of("boris").len(), 1);
        assert_eq!(recent.of("vera"), []);

        // удалённый файл пропадает с экрана, а убранный из списка остаётся на диске
        std::fs::remove_file(dir.join("p9.mixproj")).unwrap();
        let mut recent = recent;
        recent.remove("anna", &dir.join("p8.mixproj")).unwrap();
        let names: Vec<String> = recent.of("anna").iter().map(Project::name).collect();
        assert_eq!(names, ["p4", "p7", "p6", "p5", "p3", "p2"]);
        assert!(dir.join("p8.mixproj").exists());

        std::fs::write(dir.join("recent.json"), "{").unwrap();
        assert_eq!(Recent::open(&dir).of("anna"), []);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
