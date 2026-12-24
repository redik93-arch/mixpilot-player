//! Имена номеров: на ленте, в папке готовых файлов и в тегах.

/// Самое длинное имя файла без расширения, в знаках: полному пути в Windows хватает 260.
const LONGEST: usize = 120;

/// Виды номеров, как их называет хозяин записей. ИИ может назвать и другой, если его просят.
pub const KINDS: [&str; 10] = [
    "Общее пение",
    "Хор",
    "Пение",
    "Музыка",
    "Слово",
    "Ведущий",
    "Стих",
    "Псалом",
    "Проза",
    "Детская страничка",
];

/// Имя дорожки: `05 Хор`. Порядковый номер — с единицы.
pub fn track(place: usize, kind: &str) -> String {
    format!("{place:02} {}", kind.trim())
}

/// Вид номера из имени дорожки: `05 Хор` — «Хор».
pub fn kind_of(track: &str) -> &str {
    track
        .trim_start_matches(|c: char| c.is_ascii_digit() || c == '.')
        .trim()
}

/// Имя элемента на дорожке: название, а у номера без названия его вид.
pub fn item(kind: &str, title: &str) -> String {
    let title = title.trim();
    if title.is_empty() { kind.trim() } else { title }.to_string()
}

/// Имя файла без расширения: `05. Хор - Название песни`.
pub fn file(place: usize, kind: &str, title: &str) -> String {
    let (kind, title) = (kind.trim(), title.trim());
    let name = if title.is_empty() || title == kind {
        format!("{place:02}. {kind}")
    } else {
        format!("{place:02}. {kind} - {title}")
    };
    clean(&name)
}

/// Имя, которое годится для файла в Windows и macOS.
pub fn clean(name: &str) -> String {
    let mut text = String::with_capacity(name.len());
    for c in name.chars() {
        match c {
            // «Деяния 4:8» в имени файла — «Деяния 4.8»
            ':' => text.push('.'),
            '/' | '\\' | '|' => text.push('-'),
            '"' => text.push('\''),
            '?' | '*' | '<' | '>' => {}
            c if c.is_control() => text.push(' '),
            c => text.push(c),
        }
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    let short: String = words.join(" ").chars().take(LONGEST).collect();
    // точку и пробел в конце имени Windows отбрасывает сама
    short.trim_end_matches(['.', ' ']).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_named_by_its_place_kind_and_title() {
        assert_eq!(file(5, "Хор", " Название песни "), "05. Хор - Название песни");
        assert_eq!(file(12, "Ведущий", ""), "12. Ведущий");
        assert_eq!(
            file(1, "Детская страничка", "Детская страничка"),
            "01. Детская страничка"
        );
        assert_eq!(
            (track(5, "Хор"), item("Хор", "")),
            ("05 Хор".into(), "Хор".into())
        );
        assert_eq!(
            [
                kind_of("05 Хор"),
                kind_of("Хор"),
                kind_of("12. Общее пение"),
                kind_of("7")
            ],
            ["Хор", "Хор", "Общее пение", ""]
        );
    }

    #[test]
    fn signs_a_file_name_cannot_hold_are_replaced() {
        let name = file(3, "Слово", "Деяния 4:8–12, «Кто \"Он\"?» / часть 2...");
        assert_eq!(name, "03. Слово - Деяния 4.8–12, «Кто 'Он'» - часть 2");
        let long = file(3, "Слово", &"очень длинное название ".repeat(20));
        assert!(long.chars().count() <= LONGEST && !long.ends_with(' '), "{long}");
    }
}
