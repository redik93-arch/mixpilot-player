//! Чем системы отличаются для окон MixPilot: название в текстах, папка с данными программ, клавиши.
//!
//! Тексты окон и уроков написаны словами Windows: «Ctrl+Z», «Home», «Проводник». На клавиатуре Mac
//! вместо Ctrl работает ⌘, вместо Alt — ⌥ (так эти клавиши и подписаны), а Home, End и PageDown
//! нажимают вместе с fn. У трекпада нет колеса: масштаб меняет щипок, а громкость элемента — два
//! пальца. [`keys`] переводит такие слова на показе: сами тексты, отчёты и журнал остаются
//! одинаковыми на всех компьютерах. Перевод включает программа при запуске ([`mac_keyboard`]),
//! поэтому тесты видят одни и те же слова на любой системе.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Windows,
    MacOs,
    /// Linux и остальные: для разработки и проверок.
    Unix,
}

impl Os {
    /// Система, для которой собрана программа.
    pub const HERE: Os = if cfg!(windows) {
        Os::Windows
    } else if cfg!(target_os = "macos") {
        Os::MacOs
    } else {
        Os::Unix
    };

    /// Папка, где программы держат данные этого пользователя: `%LOCALAPPDATA%`,
    /// `~/Library/Application Support` или `~/.local/state`. `None` — система её не назвала.
    pub fn user_data(self, env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
        let named = |name: &str| {
            env(name)
                .filter(|value| !value.trim().is_empty())
                .map(PathBuf::from)
        };
        match self {
            Os::Windows => named("LOCALAPPDATA"),
            Os::MacOs => Some(named("HOME")?.join("Library").join("Application Support")),
            Os::Unix => named("XDG_STATE_HOME").or_else(|| Some(named("HOME")?.join(".local").join("state"))),
        }
    }
}

/// Папка с файлами программы `exe` (уроки, версия выпуска, сервер): та, где лежит она сама, а у
/// программы Mac — `Contents/Resources` внутри её папки `.app`.
pub fn program_files(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    let contents = dir
        .parent()
        .filter(|contents| dir.ends_with("MacOS") && contents.ends_with("Contents"));
    Some(contents.map_or_else(|| dir.to_path_buf(), |contents| contents.join("Resources")))
}

/// Как система называется в текстах окна.
pub const NAME: &str = if cfg!(target_os = "macos") {
    "macOS"
} else {
    "Windows"
};

/// Слова Windows и то, что вместо них на Mac. Выбирается первое, которое подошло, поэтому длинное
/// стоит раньше короткого.
const MAC_WORDS: [(&str, &str); 15] = [
    ("Alt + колесо", "⌥ + два пальца или колесо"),
    ("Ctrl + колесо", "⌘ + два пальца или колесо"),
    ("Приблизь колесом", "Приблизь щипком или колесом"),
    ("приблизь колесом", "приблизь щипком или колесом"),
    ("Отдали колесом", "Отдали щипком или колесом"),
    ("отдали колесом", "отдали щипком или колесом"),
    ("Ctrl", "⌘"),
    ("Alt", "⌥"),
    ("Home", "fn+←"),
    ("End", "fn+→"),
    ("PgDn", "fn+↓"),
    ("PageDown", "fn+↓"),
    ("F2", "fn+F2"),
    ("Проводник", "Finder"),
    ("Проводнике", "Finder"),
];

static MAC_KEYBOARD: AtomicBool = AtomicBool::new(false);

/// Окно работает на Mac: дальше [`keys`] переводит названия клавиш.
pub fn mac_keyboard() {
    MAC_KEYBOARD.store(true, Relaxed);
}

/// Текст для показа: на Mac — с его клавишами, на остальных как написан.
pub fn keys(text: &str) -> Cow<'_, str> {
    if MAC_KEYBOARD.load(Relaxed) {
        for_mac(text)
    } else {
        Cow::Borrowed(text)
    }
}

/// Заменить слова из [`MAC_WORDS`], когда они стоят отдельно: «Ctrl+End» — да, «Endless» — нет.
fn for_mac(text: &str) -> Cow<'_, str> {
    let mut out = String::new();
    // начало куска, который ещё не переписан
    let mut from = 0;
    let mut at = 0;
    let mut before = None;
    while let Some(letter) = text[at..].chars().next() {
        let word = (!before.is_some_and(char::is_alphanumeric))
            .then(|| {
                MAC_WORDS.iter().find(|(word, _)| {
                    text[at..]
                        .strip_prefix(word)
                        .is_some_and(|rest| !rest.starts_with(char::is_alphanumeric))
                })
            })
            .flatten();
        match word {
            Some((word, mac)) => {
                out.push_str(&text[from..at]);
                out.push_str(mac);
                at += word.len();
                from = at;
                before = word.chars().next_back();
            }
            None => {
                at += letter.len_utf8();
                before = Some(letter);
            }
        }
    }
    if from == 0 {
        return Cow::Borrowed(text);
    }
    out.push_str(&text[from..]);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_named_as_on_a_mac() {
        for (written, mac) in [
            ("Ctrl+Shift+Z", "⌘+Shift+Z"),
            ("**Ctrl+Delete** — кусок ушёл", "**⌘+Delete** — кусок ушёл"),
            (
                "**Alt + колесо мыши** над куском, Ctrl+Z",
                "**⌥ + два пальца или колесо мыши** над куском, ⌘+Z",
            ),
            ("Ctrl + колесо или Ctrl+↑", "⌘ + два пальца или колесо или ⌘+↑"),
            (
                "Приблизь колесом мыши. Край не виден — отдали колесом.",
                "Приблизь щипком или колесом мыши. Край не виден — отдали щипком или колесом.",
            ),
            ("с зажатым Alt сдвинь", "с зажатым ⌥ сдвинь"),
            ("Курсор двигали (End / Home)", "Курсор двигали (fn+→ / fn+←)"),
            ("Ctrl+PgDn", "⌘+fn+↓"),
            ("Переименовать файл в Проводнике", "Переименовать файл в Finder"),
        ] {
            assert_eq!(for_mac(written), mac);
        }
    }

    #[test]
    fn other_words_stay() {
        for text in [
            "Shift+M, имя «начало»",
            "Endless, Alto, F20",
            "",
            "Проводниковый",
            "Колесо мыши — масштаб, колесом его и меняют",
        ] {
            assert!(
                matches!(for_mac(text), Cow::Borrowed(same) if same == text),
                "{text}"
            );
        }
        // перевод включает только сама программа на Mac
        assert_eq!(keys("Ctrl+Z"), "Ctrl+Z");
    }

    #[test]
    fn a_mac_program_keeps_its_files_in_resources() {
        let files = |exe: &str| program_files(Path::new(exe));
        assert_eq!(
            files("/Applications/MixPilot Studio.app/Contents/MacOS/MixPilot Studio"),
            Some(PathBuf::from(
                "/Applications/MixPilot Studio.app/Contents/Resources"
            ))
        );
        // сборка без папки .app и остальные системы: всё рядом с программой
        assert_eq!(
            files("/work/target/release/mixpilot-editor"),
            Some(PathBuf::from("/work/target/release"))
        );
        assert_eq!(files("/MacOS/program"), Some(PathBuf::from("/MacOS")));
    }

    #[test]
    fn every_system_has_its_own_folder() {
        let env = |name: &str| match name {
            "LOCALAPPDATA" => Some(r"C:\L".to_string()),
            "HOME" => Some("/h".to_string()),
            "XDG_STATE_HOME" => Some(" ".to_string()),
            _ => None,
        };
        assert_eq!(Os::Windows.user_data(&env), Some(PathBuf::from(r"C:\L")));
        assert_eq!(
            Os::MacOs.user_data(&env),
            Some(PathBuf::from("/h/Library/Application Support"))
        );
        assert_eq!(Os::Unix.user_data(&env), Some(PathBuf::from("/h/.local/state")));
        for os in [Os::Windows, Os::MacOs, Os::Unix] {
            assert_eq!(os.user_data(&|_| None), None);
        }
    }
}
