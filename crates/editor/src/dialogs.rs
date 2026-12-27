//! Окна выбора файла: какой проект открыть, куда сохранить, какие записи взять.

#[cfg(any(windows, target_os = "macos"))]
use mixpilot_ffmpeg::kinds;
use std::collections::VecDeque;
use std::path::PathBuf;

/// Расширение файла проекта.
pub use mixpilot_editor_core::file::EXTENSION as PROJECT_EXTENSION;

/// В каких папках открываются окна выбора файла. Без папки окно открывается там, где решит
/// система (обычно там, где его закрыли в прошлый раз).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Folders {
    /// Где открывать и сохранять проект и куда записывать готовый файл. Пока идёт урок — папка
    /// ученика для этого урока.
    pub project: Option<PathBuf>,
    /// Откуда брать записи. Пока идёт урок — папка, где лежит его запись.
    pub audio: Option<PathBuf>,
}

pub trait Dialogs {
    /// Есть ли на этой системе окна выбора файла.
    fn available(&self) -> bool {
        true
    }
    /// В каких папках открывать окна выбора файла с этого момента.
    fn set_folders(&mut self, _folders: Folders) {}
    /// Какой проект открыть.
    fn open_project(&mut self) -> Option<PathBuf>;
    /// Куда сохранить проект. `name` — имя файла, которое стоит предложить.
    fn save_project(&mut self, name: &str) -> Option<PathBuf>;
    /// Какие записи положить на ленту.
    fn import_audio(&mut self) -> Vec<PathBuf>;
    /// Куда записать готовый файл.
    fn export_audio(&mut self, name: &str) -> Option<PathBuf>;
}

/// Обычные окна Windows и macOS. На других системах их нет: файлы открываются перетаскиванием в
/// окно и из командной строки.
#[derive(Default)]
pub struct SystemDialogs {
    /// Делает окно редактора хозяином окна выбора файла.
    #[cfg(any(windows, target_os = "macos"))]
    owner: Option<Box<dyn Fn(rfd::FileDialog) -> rfd::FileDialog>>,
    #[cfg(any(windows, target_os = "macos"))]
    folders: Folders,
}

impl SystemDialogs {
    /// Окна выбора файла, у которых хозяин — окно редактора. Пока такое окно открыто, редактор не
    /// принимает нажатий (иначе они сработали бы все разом после выбора файла) и не может
    /// заслонить его собой.
    pub fn new(cc: &eframe::CreationContext<'_>) -> SystemDialogs {
        #[cfg(any(windows, target_os = "macos"))]
        {
            // слабая ссылка: окно редактора живёт столько, сколько решит eframe
            let window = cc.winit_window().map(std::sync::Arc::downgrade);
            let owner = window.map(|window| {
                Box::new(move |dialog: rfd::FileDialog| match window.upgrade() {
                    Some(window) => dialog.set_parent(&*window),
                    None => dialog,
                }) as Box<dyn Fn(rfd::FileDialog) -> rfd::FileDialog>
            });
            SystemDialogs {
                owner,
                folders: Folders::default(),
            }
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            let _ = cc;
            SystemDialogs::default()
        }
    }
}

#[cfg(any(windows, target_os = "macos"))]
impl SystemDialogs {
    /// Окно выбора файла с заголовком `title`, открытое в папке `folder`, если она есть.
    fn dialog(&self, title: &str, folder: Option<&PathBuf>) -> rfd::FileDialog {
        let mut dialog = rfd::FileDialog::new().set_title(title);
        if let Some(folder) = folder.filter(|folder| folder.is_dir()) {
            dialog = dialog.set_directory(folder);
        }
        match &self.owner {
            Some(attach) => attach(dialog),
            None => dialog,
        }
    }
}

#[cfg(any(windows, target_os = "macos"))]
impl Dialogs for SystemDialogs {
    fn set_folders(&mut self, folders: Folders) {
        self.folders = folders;
    }

    fn open_project(&mut self) -> Option<PathBuf> {
        self.dialog("Открыть проект", self.folders.project.as_ref())
            .add_filter("Проект MixPilot Studio", &[PROJECT_EXTENSION])
            .pick_file()
    }

    fn save_project(&mut self, name: &str) -> Option<PathBuf> {
        self.dialog("Сохранить проект", self.folders.project.as_ref())
            .add_filter("Проект MixPilot Studio", &[PROJECT_EXTENSION])
            .set_file_name(name)
            .save_file()
    }

    fn import_audio(&mut self) -> Vec<PathBuf> {
        let kinds: Vec<&str> = kinds::SOUND.iter().chain(&kinds::VIDEO).copied().collect();
        let dialog = self
            .dialog("Импорт записи", self.folders.audio.as_ref())
            .add_filter("Звук и видео", &kinds);
        // Studio смотрит, что внутри файла, поэтому годится и файл с чужим расширением. На Mac второй
        // строки не бывает: там все расширения складываются в один список
        #[cfg(windows)]
        let dialog = dialog.add_filter("Все файлы", &["*"]);
        dialog.pick_files().unwrap_or_default()
    }

    fn export_audio(&mut self, name: &str) -> Option<PathBuf> {
        self.dialog("Экспорт в WAV", self.folders.project.as_ref())
            .add_filter("Файл WAV", &["wav"])
            .set_file_name(name)
            .save_file()
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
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
    /// В каких папках открылись бы окна.
    pub folders: std::rc::Rc<std::cell::RefCell<Folders>>,
}

impl Scripted {
    pub fn new(answers: impl IntoIterator<Item = PathBuf>) -> Scripted {
        Scripted {
            answers: answers.into_iter().collect(),
            asked: Default::default(),
            folders: Default::default(),
        }
    }

    fn ask(&mut self, what: String) -> Option<PathBuf> {
        self.asked.borrow_mut().push(what);
        self.answers.pop_front()
    }
}

impl Dialogs for Scripted {
    fn set_folders(&mut self, folders: Folders) {
        *self.folders.borrow_mut() = folders;
    }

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
