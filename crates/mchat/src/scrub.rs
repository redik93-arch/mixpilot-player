//! Чистка текста для журнала: пути, имена и почта заменяются метками.
//!
//! Журнал уходит в MChat, и в нём не должно быть ничего о человеке. Программа пишет туда в
//! основном числа и слова из списка, но у ошибки бывает текст, а в нём — путь к файлу или имя.
//! Правила те же, что у журнала MixPilot (`docs/journal.md`):
//!
//! * папки самой программы заменяются меткой, а то, что внутри, остаётся:
//!   `<уроки>\edit-trim-01\lesson.yaml`;
//! * от любого другого пути остаются метка и расширение: `<путь>\*.wav`. Вместе с путём теряется
//!   текст после него до двоеточия, кавычки или конца строки: где кончилось имя файла и началась
//!   фраза, не узнать, и лучше потерять слова, чем оставить имя;
//! * слова в кавычках «ёлочках» — это имена файлов и дорожек: от них остаётся расширение;
//! * имена людей с этого компьютера, имя пользователя Windows и имя компьютера, почта и длинные
//!   ключи — метками.

use crate::{lock, text};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Что оставить от пути внутри известной папки.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    /// Всё: это устройство самой программы.
    Inside,
    /// Только расширение файла.
    Extension,
    /// Папка учеников: следующая за ней папка — имя человека.
    Students,
}

/// Известная папка и её метка.
#[derive(Debug, Clone)]
pub struct Folder {
    pub path: PathBuf,
    pub label: &'static str,
    pub keep: Keep,
}

impl Folder {
    pub fn new(path: &Path, label: &'static str, keep: Keep) -> Folder {
        Folder {
            path: path.to_path_buf(),
            label,
            keep,
        }
    }
}

struct Known {
    /// Путь маленькими буквами, разделители `/`.
    path: Vec<char>,
    label: &'static str,
    keep: Keep,
}

struct Name {
    /// Имя маленькими буквами.
    chars: Vec<char>,
    label: &'static str,
}

pub struct Scrubber {
    folders: Vec<Known>,
    names: Mutex<Vec<Name>>,
}

/// Знаки, которых в имени файла Windows не бывает: на них путь кончается.
const STOP: &str = "\"<>|:*?\r\n";
/// Обычные слова не прячутся, даже если так названа учётная запись: они никого не называют.
const GENERIC: &str = "administrator admin user users root guest owner default public home test student \
    teacher operator editor sound audio music media school class server system local windows desktop laptop \
    computer pc ok mixpilot stand studio mixer localhost temp tmp пользователь администратор админ \
    гость ученик учитель преподаватель оператор звукооператор редактор звук студия школа класс стенд пульт \
    компьютер пк ноутбук дом сеть путь файл проект урок";
const EXTENSIONS: &str =
    "json jsonl log txt md yaml yml xml csv ini cfg toml lock html wav wave w64 mp3 mp2 flac ogg oga opus \
    aif aiff caf m4a m4b aac ac3 wma ape amr 3gp mid mp4 mov avi mkv webm wmv png jpg jpeg gif svg ico bmp pdf \
    zip 7z rar exe dll msi cmd bat ps1 lnk tmp part bak mixproj autosave rs token";
/// Длиннее этого подряд без пробелов бывают ключи и отпечатки, а не слова.
const KEY_LEN: usize = 32;

fn low(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

fn is_sep(c: char) -> bool {
    c == '\\' || c == '/'
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Начинается ли здесь диск: `C:\`.
fn drive_at(chars: &[char], at: usize) -> bool {
    chars.get(at).is_some_and(char::is_ascii_alphabetic)
        && chars.get(at + 1) == Some(&':')
        && chars.get(at + 2).copied().is_some_and(is_sep)
}

/// Имя, которое стоит прятать: не общее слово и не число.
fn worth_hiding(name: &str) -> Option<Vec<char>> {
    let name = name
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let count = name.chars().count();
    let ok = (2..=200).contains(&count)
        && !GENERIC.split_whitespace().any(|word| word == name)
        && !name.chars().all(|c| c.is_ascii_digit());
    ok.then(|| name.chars().collect())
}

impl Scrubber {
    /// `user` и `computer` — имя пользователя Windows и имя компьютера.
    pub fn new(folders: &[Folder], user: Option<&str>, computer: Option<&str>) -> Scrubber {
        let mut known: Vec<Known> = folders
            .iter()
            .map(|folder| Known {
                path: normal(&folder.path.to_string_lossy()),
                label: folder.label,
                keep: folder.keep,
            })
            // папка из одного диска или корня подошла бы к любому пути
            .filter(|known| known.path.iter().filter(|c| !is_sep(**c)).count() > 3)
            .collect();
        known.sort_by_key(|known| std::cmp::Reverse(known.path.len()));
        let mut names = Vec::new();
        for (name, label) in [(user, "<пользователь>"), (computer, "<компьютер>")] {
            if let Some(chars) = name.and_then(worth_hiding) {
                names.push(Name { chars, label });
            }
        }
        Scrubber {
            folders: known,
            names: Mutex::new(names),
        }
    }

    /// Запомнить имя человека: дальше вместо него стоит `<ученик>`.
    pub fn hide(&self, name: &str) {
        let Some(chars) = worth_hiding(name) else { return };
        let mut names = lock(&self.names);
        if names.iter().any(|known| known.chars == chars) {
            return;
        }
        names.push(Name {
            chars,
            label: "<ученик>",
        });
        names.sort_by_key(|name| std::cmp::Reverse(name.chars.len()));
    }

    /// Текст без личного, не длиннее `max` знаков.
    pub fn clean(&self, value: &str, max: usize) -> String {
        self.scrub(value, max, true)
    }

    /// Слова самого человека, которые он разрешил записать: названия и имена в них остаются. Пути,
    /// почта, ключи и имена учётных записей прячутся и здесь.
    pub fn words(&self, value: &str, max: usize) -> String {
        self.scrub(value, max, false)
    }

    fn scrub(&self, value: &str, max: usize, hide_quoted: bool) -> String {
        let value = text::cut(value, max * 4 + 4000);
        let value = value.replace("file:///", "").replace("file://", "");
        let chars: Vec<char> = value.chars().collect();
        let mut out = self.paths(&chars);
        if hide_quoted {
            out = quoted(&out);
        }
        let out = self.names(&out);
        let out = emails(&out);
        let out = keys(&out);
        let out: String = out
            .into_iter()
            .filter(|c| *c != '\r')
            .map(|c| if c.is_control() && c != '\n' { ' ' } else { c })
            .collect();
        if out.chars().count() > max {
            format!("{}…", text::cut(&out, max.saturating_sub(1)))
        } else {
            out
        }
    }

    fn paths(&self, chars: &[char]) -> Vec<char> {
        let mut out: Vec<char> = Vec::with_capacity(chars.len());
        let mut at = 0;
        while at < chars.len() {
            let before = at.checked_sub(1).map(|index| chars[index]);
            match self.path_at(chars, at, before) {
                Some((end, shown)) => {
                    out.extend(shown.chars());
                    // метка не должна слипнуться со словом после неё
                    if chars.get(end).is_some_and(|c| c.is_alphanumeric() || *c == '<') {
                        out.push(' ');
                    }
                    at = end;
                }
                None => {
                    out.push(chars[at]);
                    at += 1;
                }
            }
        }
        out
    }

    /// Начинается ли здесь путь: где он кончается и что от него останется.
    fn path_at(&self, chars: &[char], at: usize, before: Option<char>) -> Option<(usize, String)> {
        let c = chars[at];
        let free = !before.is_some_and(|c| c.is_alphanumeric());
        let free_slash = !before.is_some_and(|c| is_word(c) || ".~:\\/-<>".contains(c));
        let next = chars.get(at + 1).copied();
        let (body, label) = if free && drive_at(chars, at) {
            (at + 2, "<путь>")
        } else if free_slash && is_sep(c) && next == Some(c) && chars.get(at + 2).is_some_and(|c| is_word(*c))
        {
            (at + 2, "<сеть>")
        } else if free_slash && c == '/' && next.is_some_and(is_word) {
            // на Windows таких путей нет; здесь они бывают у проверок
            (at, "<путь>")
        } else {
            return None;
        };
        let mut end = body;
        while end < chars.len() && !STOP.contains(chars[end]) && !(end > body && drive_at(chars, end)) {
            end += 1;
        }
        let path: String = chars[at..end].iter().collect();
        for folder in &self.folders {
            if let Some(rest) = strip_folder(&chars[at..end], &folder.path) {
                return Some((end, inside(folder, &rest)));
            }
        }
        let single = label == "<путь>" && !drive_at(chars, at) && !path[1..].contains('/');
        if single {
            // «и/или», «/lesson» — не путь
            return None;
        }
        let tail = path
            .char_indices()
            .skip(1)
            .find(|(index, c)| is_sep(*c) && *index > 1)
            .map_or("", |(index, _)| &path[index..]);
        Some((end, short(label, tail)))
    }

    fn names(&self, chars: &[char]) -> Vec<char> {
        let names = lock(&self.names);
        if names.is_empty() {
            return chars.to_vec();
        }
        let mut out: Vec<char> = Vec::with_capacity(chars.len());
        let mut at = 0;
        'next: while at < chars.len() {
            let free = at == 0 || !is_word(chars[at - 1]);
            if free && is_word(chars[at]) {
                for name in names.iter() {
                    if let Some(end) = word_at(chars, at, &name.chars) {
                        out.extend(name.label.chars());
                        at = end;
                        continue 'next;
                    }
                }
            }
            out.push(chars[at]);
            at += 1;
        }
        out
    }
}

/// Путь для сравнения: маленькие буквы, один `/` между папками, без него в конце.
fn normal(path: &str) -> Vec<char> {
    let mut out: Vec<char> = Vec::new();
    for c in path.trim().chars() {
        let c = if is_sep(c) { '/' } else { low(c) };
        if c == '/' && out.last() == Some(&'/') {
            continue;
        }
        out.push(c);
    }
    while out.len() > 1 && out.last() == Some(&'/') {
        out.pop();
    }
    out
}

/// Начинается ли путь с папки: что идёт после неё.
fn strip_folder(path: &[char], folder: &[char]) -> Option<String> {
    let mut at = 0;
    for (index, wanted) in folder.iter().enumerate() {
        let c = *path.get(at)?;
        if *wanted == '/' {
            if !is_sep(c) {
                return None;
            }
            // в пути из JSON или Rust разделитель бывает удвоен
            while path.get(at).copied().is_some_and(is_sep) && (index > 0 || at == 0) {
                at += 1;
            }
        } else {
            if low(c) != *wanted {
                return None;
            }
            at += 1;
        }
    }
    // «MixPilotOld» — не папка «MixPilot»
    if path.get(at).is_some_and(|c| is_word(*c) || *c == '-') {
        return None;
    }
    Some(path[at..].iter().collect())
}

fn inside(folder: &Known, rest: &str) -> String {
    match folder.keep {
        Keep::Inside => format!("{}{rest}", folder.label),
        Keep::Extension => short(folder.label, rest),
        Keep::Students => {
            let person = rest.trim_start_matches(is_sep);
            if person.is_empty() || !rest.starts_with(is_sep) {
                return folder.label.to_string();
            }
            let sep = rest.chars().next().unwrap_or('\\');
            let tail = person.find(is_sep).map_or("", |index| &person[index..]);
            short(&format!("{}{sep}<ученик>", folder.label), tail)
        }
    }
}

/// От чужого пути остаются метка и расширение файла.
fn short(label: &str, tail: &str) -> String {
    if tail.trim_matches(is_sep).is_empty() {
        return label.to_string();
    }
    let sep = tail.chars().next().filter(|c| is_sep(*c)).unwrap_or('\\');
    let last = tail.rsplit(is_sep).next().unwrap_or_default();
    match extension(last) {
        Some(extension) => format!("{label}{sep}*.{extension}"),
        None => format!("{label}{sep}…"),
    }
}

/// Знакомое расширение в имени файла или во фразе, которая начинается с имени файла.
fn extension(name: &str) -> Option<String> {
    name.split('.').skip(1).find_map(|part| {
        let word: String = part
            .chars()
            .take_while(|c| is_word(*c))
            .collect::<String>()
            .to_lowercase();
        EXTENSIONS
            .split_whitespace()
            .any(|known| known == word)
            .then_some(word)
    })
}

/// Имена в «ёлочках»: от них остаётся расширение. Уже поставленные метки не трогаем.
fn quoted(chars: &[char]) -> Vec<char> {
    let mut out: Vec<char> = Vec::with_capacity(chars.len());
    let mut at = 0;
    while at < chars.len() {
        out.push(chars[at]);
        if chars[at] == '«' {
            if let Some(len) = chars[at + 1..].iter().position(|c| *c == '»') {
                let name: String = chars[at + 1..at + 1 + len].iter().collect();
                if name.starts_with('<') {
                    out.extend(name.chars());
                } else {
                    let shown = extension(&name).map_or_else(|| "…".to_string(), |e| format!("*.{e}"));
                    out.extend(shown.chars());
                }
                at += len;
            }
        }
        at += 1;
    }
    out
}

/// Стоит ли здесь имя целиком. Пробел в имени — любые пробелы в тексте.
fn word_at(chars: &[char], start: usize, name: &[char]) -> Option<usize> {
    let mut at = start;
    for wanted in name {
        let c = *chars.get(at)?;
        if *wanted == ' ' {
            if !c.is_whitespace() {
                return None;
            }
            while chars.get(at).is_some_and(|c| c.is_whitespace()) {
                at += 1;
            }
        } else {
            if low(c) != *wanted {
                return None;
            }
            at += 1;
        }
    }
    (!chars.get(at).is_some_and(|c| is_word(*c))).then_some(at)
}

fn emails(chars: &[char]) -> Vec<char> {
    let local = |c: char| c.is_alphanumeric() || "._%+-".contains(c);
    let domain = |c: char| c.is_alphanumeric() || c == '-' || c == '.';
    let mut out: Vec<char> = Vec::with_capacity(chars.len());
    let mut at = 0;
    while at < chars.len() {
        if chars[at] == '@' {
            let before = out.iter().rev().take_while(|c| local(**c)).count();
            let after = chars[at + 1..].iter().take_while(|c| domain(**c)).count();
            let host: String = chars[at + 1..at + 1 + after].iter().collect();
            if before > 0 && host.trim_matches('.').contains('.') {
                out.truncate(out.len() - before);
                out.extend("<почта>".chars());
                at += 1 + host.trim_end_matches('.').chars().count();
                continue;
            }
        }
        out.push(chars[at]);
        at += 1;
    }
    out
}

/// Ключи и токены: длинные слова из латиницы и цифр.
fn keys(chars: &[char]) -> Vec<char> {
    let part = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let mut out: Vec<char> = Vec::with_capacity(chars.len());
    let mut at = 0;
    while at < chars.len() {
        let len = chars[at..].iter().take_while(|c| part(**c)).count();
        let word = &chars[at..at + len];
        if len >= KEY_LEN && word.iter().any(char::is_ascii_digit) || starts_with(word, "mxp_") {
            out.extend("<ключ>".chars());
        } else {
            out.extend(word);
        }
        at += len;
        if len == 0 {
            out.push(chars[at]);
            at += 1;
        }
    }
    out
}

fn starts_with(chars: &[char], word: &str) -> bool {
    chars.len() > word.len() && word.chars().zip(chars).all(|(a, b)| a == *b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scrubber() -> Scrubber {
        let folder = |path: &str, label, keep| Folder::new(Path::new(path), label, keep);
        let data = r"C:\Users\Анна Петрова\AppData\Local\MixPilot Studio";
        let scrubber = Scrubber::new(
            &[
                folder(
                    r"C:\Users\Анна Петрова\AppData\Local\Programs\MixPilot Studio",
                    "<программа>",
                    Keep::Inside,
                ),
                folder(data, "<данные>", Keep::Inside),
                folder(&format!(r"{data}\students"), "<ученики>", Keep::Students),
                folder(r"C:\Users\Анна Петрова", "<дом>", Keep::Extension),
                folder(r"C:\", "<диск>", Keep::Inside),
            ],
            Some("Анна Петрова"),
            Some("DESKTOP-50EIORR"),
        );
        for name in ["Иван Сидоров", "ivan_s", "Studio", "12"] {
            scrubber.hide(name);
        }
        scrubber
    }

    #[test]
    fn paths_and_names_become_labels() {
        let scrubber = scrubber();
        let clean = |text: &str| scrubber.clean(text, 500);
        for (text, expected) in [
            (
                r"не открылся C:\Users\Анна Петрова\AppData\Local\MixPilot Studio\logs\events\editor.jsonl: занят",
                r"не открылся <данные>\logs\events\editor.jsonl: занят",
            ),
            (
                r"C:\Users\Анна Петрова\AppData\Local\Programs\MixPilot Studio\lessons\edit-trim-01\lesson.yaml",
                r"<программа>\lessons\edit-trim-01\lesson.yaml",
            ),
            (
                r"C:\\Users\\Анна Петрова\\AppData\\Local\\MixPilot Studio\\install.json",
                r"<данные>\\install.json",
            ),
            (
                r"c:/users/анна петрова/appdata/local/mixpilot studio/students/Иван Сидоров/отчёт Ивана.html",
                r"<ученики>/<ученик>/*.html",
            ),
            (
                r"C:\Users\Анна Петрова\AppData\Local\MixPilot Studio\students",
                "<ученики>",
            ),
            (
                r"C:\Users\Анна Петрова\Desktop\Песня Ивана.mixproj не записан",
                r"<дом>\*.mixproj",
            ),
            (
                r"файл D:\Церковь\запись Иван.wav: нет места",
                r"файл <путь>\*.wav: нет места",
            ),
            (r"D:\Иван → E:\Пётр\b.wav", r"<путь>\… <путь>\*.wav"),
            (r"\\server\Иван\take.flac", r"<сеть>\*.flac"),
            (r"file:///D:/Иван/a.wav", r"<путь>/*.wav"),
            (
                "запись «Иван вокал.wav» не читается",
                "запись «*.wav» не читается",
            ),
            ("дорожка «Иван»", "дорожка «…»"),
            ("вошёл ИВАН  сидоров (@ivan_s)", "вошёл <ученик> (@<ученик>)"),
            ("Иванов и Иван", "Иванов и Иван"),
            ("Studio 12 и студия", "Studio 12 и студия"),
            ("на desktop-50eiorr", "на <компьютер>"),
            ("пишите на ivan.s@mail.ru.", "пишите на <почта>."),
            ("не почта @ и a@b", "не почта @ и a@b"),
            (
                "Bearer mxp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "Bearer <ключ>",
            ),
            ("да/нет, и/или 24/32", "да/нет, и/или 24/32"),
            (
                "https://mchat-ai.com/downloads/a.exe",
                "https://mchat-ai.com/downloads/a.exe",
            ),
            ("строка\r\nещё\tтекст", "строка\nещё текст"),
        ] {
            assert_eq!(clean(text), expected, "{text}");
        }
        assert_eq!(scrubber.clean("абвгдежз", 5), "абвг…");
    }

    #[test]
    fn own_words_keep_titles_and_lose_what_is_secret() {
        let scrubber = scrubber();
        let words = |text: &str| scrubber.words(text, 500);
        assert_eq!(
            words("Номер 5 называется «Первый снег», поёт Мария"),
            "Номер 5 называется «Первый снег», поёт Мария"
        );
        assert_eq!(
            words(r"возьми D:\Записи\Мария.wav: ключ mxp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa, почта a.b@mail.ru"),
            r"возьми <путь>\*.wav: ключ <ключ>, почта <почта>"
        );
        assert_eq!(scrubber.words("абвгдежз", 5), "абвг…");
    }

    #[test]
    fn no_word_of_a_name_survives_in_any_path() {
        let scrubber = scrubber();
        let names = [
            "Иван Сидоров",
            "О'Коннор Иван",
            "Сидоров Иван (2)",
            "Иван.Сидоров",
        ];
        let roots = [
            r"D:\Записи\",
            r"C:\Users\Анна Петрова\AppData\Local\MixPilot Studio\students\",
            r"\\nas\общая\",
            r"C:\Users\Анна Петрова\Music\",
            "E:/a/",
        ];
        let tails = [
            "",
            r"\take 1.wav",
            r"\песня\вокал.wav",
            " занят",
            ".mixproj не читается",
        ];
        let words = ["", "не открылся ", "(", "'", "путь="];
        for name in names {
            for root in roots {
                for tail in tails {
                    for word in words {
                        let text = format!("{word}{root}{name}{tail}: код 5");
                        let clean = scrubber.clean(&text, 500);
                        for part in ["Иван", "Сидоров", "Коннор", "Анна", "Петрова"]
                        {
                            assert!(!clean.contains(part), "{text} → {clean}");
                        }
                        assert!(clean.ends_with(": код 5"), "{text} → {clean}");
                    }
                }
            }
        }
    }
}
