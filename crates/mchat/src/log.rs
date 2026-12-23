//! Текстовый лог программы: `logs\studio-<день>.log` на этом компьютере.
//!
//! В нём строки для человека: что программа делала и что не вышло. Он лежит только здесь и уходит
//! в MChat лишь вместе с обращением «Сообщить о проблеме», когда его отправил сам человек.

use crate::files;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Сколько дней лежат логи.
const KEEP_DAYS: i64 = 30;
/// Больше этого за день не пишем: зациклившаяся ошибка не должна занять диск.
const DAY_MAX: u64 = 5 * 1024 * 1024;

pub struct Log {
    dir: Option<PathBuf>,
    /// Замок на запись: строки разных потоков не перемешиваются.
    writing: Mutex<()>,
}

impl Log {
    /// Лог в папке `dir`. Старые файлы убираются сразу.
    pub fn new(dir: &Path) -> Log {
        for name in files::names(dir) {
            let file = dir.join(&name);
            if is_log(&name) && files::age_ms(&file).is_some_and(|age| age > KEEP_DAYS * 86_400_000) {
                let _ = std::fs::remove_file(file);
            }
        }
        Log {
            dir: Some(dir.to_path_buf()),
            writing: Mutex::new(()),
        }
    }

    /// Лог, который никуда не пишет: для проверок.
    pub fn nowhere() -> Log {
        Log {
            dir: None,
            writing: Mutex::new(()),
        }
    }

    /// Записать строку. Не вышло — не беда: лог не должен мешать работе.
    pub fn say(&self, text: &str) {
        let Some(dir) = &self.dir else {
            return;
        };
        let now = chrono::Local::now();
        let file = dir.join(format!("studio-{}.log", now.format("%Y-%m-%d")));
        let _one = crate::lock(&self.writing);
        if std::fs::metadata(&file).is_ok_and(|meta| meta.len() > DAY_MAX) {
            return;
        }
        let _ = std::fs::create_dir_all(dir);
        let line = format!("{} {}\n", now.format("%H:%M:%S%.3f"), text.replace('\n', "\n  "));
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&file)
            .and_then(|mut file| file.write_all(line.as_bytes()));
    }
}

/// Файл лога по имени.
pub fn is_log(name: &str) -> bool {
    name.starts_with("studio-") && name.ends_with(".log")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_go_to_the_file_of_the_day() {
        let dir = files::scratch("log").join("logs");
        let log = Log::new(&dir);
        log.say("первая");
        log.say("вторая\nс продолжением");
        let names = files::names(&dir);
        assert_eq!(names.len(), 1);
        assert!(is_log(&names[0]), "{names:?}");
        let text = std::fs::read_to_string(dir.join(&names[0])).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3, "{text}");
        assert!(lines[0].ends_with(" первая"));
        assert_eq!(lines[2], "  с продолжением");
        Log::nowhere().say("никуда");
        std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
    }
}
