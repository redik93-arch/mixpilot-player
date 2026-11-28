//! Окна выбора файла: какой проект открыть, куда сохранить, какие записи взять.

use std::collections::VecDeque;
use std::path::PathBuf;

/// Расширение файла проекта.
pub use mixpilot_editor_core::file::EXTENSION as PROJECT_EXTENSION;

pub trait Dialogs {
    /// Есть ли на этой системе окна выбора файла.
    fn available(&self) -> bool {
        true
    }
    /// Какой проект открыть.
    fn open_project(&mut self) -> Option<PathBuf>;
    /// Куда сохранить проект. `name` — имя файла, которое стоит предложить.
    fn save_project(&mut self, name: &str) -> Option<PathBuf>;
    /// Какие записи положить на ленту.
    fn import_audio(&mut self) -> Vec<PathBuf>;
    /// Куда записать готовый файл.
    fn export_audio(&mut self, name: &str) -> Option<PathBuf>;
}

/// Обычные окна Windows. На других системах их нет: файлы открываются перетаскиванием в окно
/// и из командной строки.
#[derive(Default)]
pub struct SystemDialogs {
    /// Делает окно редактора хозяином окна выбора файла.
    #[cfg(windows)]
    owner: Option<Box<dyn Fn(rfd::FileDialog) -> rfd::FileDialog>>,
}

impl SystemDialogs {
    /// Окна выбора файла, у которых хозяин — окно редактора. Пока такое окно открыто, редактор не
    /// принимает нажатий (иначе они сработали бы все разом после выбора файла) и не может
    /// заслонить его собой.
    pub fn new(cc: &eframe::CreationContext<'_>) -> SystemDialogs {
        #[cfg(windows)]
        {
            // слабая ссылка: окно редактора живёт столько, сколько решит eframe
            let window = cc.winit_window().map(std::sync::Arc::downgrade);
            let owner = window.map(|window| {
                Box::new(move |dialog: rfd::FileDialog| match window.upgrade() {
                    Some(window) => dialog.set_parent(&*window),
                    None => dialog,
                }) as Box<dyn Fn(rfd::FileDialog) -> rfd::FileDialog>
            });
            SystemDialogs { owner }
        }
        #[cfg(not(windows))]
        {
            let _ = cc;
            SystemDialogs::default()
        }
    }
}

#[cfg(windows)]
impl SystemDialogs {
    fn dialog(&self, title: &str) -> rfd::FileDialog {
        let dialog = rfd::FileDialog::new().set_title(title);
        match &self.owner {
            Some(attach) => attach(dialog),
            None => dialog,
        }
    }
}

#[cfg(windows)]
impl Dialogs for SystemDialogs {
    fn open_project(&mut self) -> Option<PathBuf> {
        self.dialog("Открыть проект")
            .add_filter("Проект редактора MixPilot", &[PROJECT_EXTENSION])
            .pick_file()
    }

    fn save_project(&mut self, name: &str) -> Option<PathBuf> {
        self.dialog("Сохранить проект")
            .add_filter("Проект редактора MixPilot", &[PROJECT_EXTENSION])
            .set_file_name(name)
            .save_file()
    }

    fn import_audio(&mut self) -> Vec<PathBuf> {
        self.dialog("Импорт записи")
            .add_filter("Записи WAV", &["wav", "wave"])
            .pick_files()
            .unwrap_or_default()
    }

    fn export_audio(&mut self, name: &str) -> Option<PathBuf> {
        self.dialog("Экспорт в WAV")
            .add_filter("Файл WAV", &["wav"])
            .set_file_name(name)
            .save_file()
    }
}

#[cfg(not(windows))]
impl Dialogs for SystemDialogs {
    fn available(&self) -> bool {
        false
    }

    fn open_project(&mut self) -> Option<PathBuf> {
        None
    }

    fn save_project(&mut self, _name: &str) -> Option<PathBuf> {
        None
    }

    fn import_audio(&mut self) -> Vec<PathBuf> {
        Vec::new()
    }

    fn export_audio(&mut self, _name: &str) -> Option<PathBuf> {
        None
    }
}

/// Заранее заготовленные ответы вместо окон: так редактор проверяют тесты. Каждый вопрос берёт
/// следующий ответ из очереди; пустая очередь значит «в окне нажали „Отмена“».
#[derive(Default)]
pub struct Scripted {
    pub answers: VecDeque<PathBuf>,
    /// Что спрашивали, по порядку.
    pub asked: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
}

impl Scripted {
    pub fn new(answers: impl IntoIterator<Item = PathBuf>) -> Scripted {
        Scripted {
            answers: answers.into_iter().collect(),
            asked: Default::default(),
        }
    }

    fn ask(&mut self, what: String) -> Option<PathBuf> {
        self.asked.borrow_mut().push(what);
        self.answers.pop_front()
    }
}

impl Dialogs for Scripted {
    fn open_project(&mut self) -> Option<PathBuf> {
        self.ask("open".into())
    }

    fn save_project(&mut self, name: &str) -> Option<PathBuf> {
        self.ask(format!("save {name}"))
    }

    fn import_audio(&mut self) -> Vec<PathBuf> {
        self.ask("import".into()).into_iter().collect()
    }

    fn export_audio(&mut self, name: &str) -> Option<PathBuf> {
        self.ask(format!("export {name}"))
    }
}
