//! Файлы и время: запись целиком, чтение JSON, метки времени, случайные номера.

use serde_json::Value;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Миллисекунды от 1970 года.
pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Время для сайта: `2026-12-23T10:20:56.123Z`.
pub fn iso(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .unwrap_or_default()
        .format("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string()
}

/// Время из записи сайта или из своего файла. Не время — `None`.
pub fn parse_iso(text: &str) -> Option<i64> {
    let time = chrono::DateTime::parse_from_rfc3339(text.trim()).ok()?;
    Some(time.timestamp_millis())
}

/// День по UTC: `2026-12-23`. Дни в именах файлов журнала считаются по нему.
pub fn utc_day(ms: i64) -> String {
    iso(ms)[..10].to_string()
}

/// `bytes` случайных байтов шестнадцатеричными цифрами.
pub fn random_hex(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    if getrandom::fill(&mut buffer).is_err() {
        // система не дала случайных байтов: номер из времени, лишь бы он был свой
        let seed = now_ms().to_le_bytes();
        for (index, byte) in buffer.iter_mut().enumerate() {
            *byte = seed[index % seed.len()]
                .wrapping_mul(31)
                .wrapping_add(index as u8);
        }
    }
    buffer.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Случайный номер вида UUID версии 4.
pub fn uuid() -> String {
    let hex = random_hex(16);
    let variant = match hex.as_bytes()[16] {
        b'0' | b'4' | b'8' | b'c' => '8',
        b'1' | b'5' | b'9' | b'd' => '9',
        b'2' | b'6' | b'a' | b'e' => 'a',
        _ => 'b',
    };
    format!(
        "{}-{}-4{}-{variant}{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[13..16],
        &hex[17..20],
        &hex[20..32]
    )
}

pub fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(k, b)| match k {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

/// Метка UTF-8 в начале файла: её оставляет Блокнот старых Windows.
pub fn without_bom(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

/// Прочитать JSON из файла. Файла нет — `Ok(None)`; файл есть, но не читается, — ошибка словами.
pub fn read_json(path: &Path) -> Result<Option<Value>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    serde_json::from_str(without_bom(&text))
        .map(Some)
        .map_err(|e| e.to_string())
}

/// Переименовать файл. Антивирус или индексатор Windows держат файл доли секунды: ждём и пробуем
/// ещё несколько раз.
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let mut tries = 0;
    loop {
        match std::fs::rename(from, to) {
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied && cfg!(windows) && tries < 8 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(25));
            }
            other => return other,
        }
    }
}

/// Записать файл так, чтобы он появился сразу целиком: сначала рядом, потом на место.
pub fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{}.tmp", random_hex(4)));
    let partial = PathBuf::from(name);
    let written = std::fs::write(&partial, bytes).and_then(|()| rename(&partial, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    written
}

/// Записать JSON с отступами.
pub fn write_json(path: &Path, value: &Value) -> io::Result<()> {
    write_whole(path, format!("{value:#}\n").as_bytes())
}

/// SHA-256 файла шестнадцатеричными цифрами.
pub fn sha256(path: &Path) -> io::Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read]);
    }
    Ok(hex(&hash.finalize()))
}

/// SHA-256 байтов.
pub fn sha256_of(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Имена файлов в папке. Папки нет — пусто.
pub fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// Сколько миллисекунд назад менялся файл.
pub fn age_ms(path: &Path) -> Option<i64> {
    let changed = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(changed.elapsed().map_or(0, |age| age.as_millis() as i64))
}

/// Папка для проверок этого крейта: своя на каждую, пустая.
#[cfg(test)]
pub(crate) fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mixpilot-mchat-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn times_go_there_and_back() {
        assert_eq!(iso(0), "1970-01-01T00:00:00.000Z");
        let ms = 1_798_021_256_123;
        assert_eq!(parse_iso(&iso(ms)), Some(ms));
        assert_eq!(
            parse_iso("2026-12-08T19:03:00+07:00"),
            parse_iso("2026-12-08T12:03:00Z")
        );
        assert_eq!(parse_iso("вчера"), None);
        assert_eq!(
            utc_day(parse_iso("2026-12-23T23:59:59.999Z").unwrap()),
            "2026-12-23"
        );
    }

    #[test]
    fn numbers_are_uuids_and_differ() {
        let (a, b) = (uuid(), uuid());
        assert!(is_uuid(&a), "{a}");
        assert_eq!(a.as_bytes()[14], b'4');
        assert!(b"89ab".contains(&a.as_bytes()[19]), "{a}");
        assert_ne!(a, b);
        assert!(!is_uuid("12345678"));
        assert_eq!(random_hex(4).len(), 8);
    }

    #[test]
    fn a_file_appears_whole() {
        let dir = scratch("files");
        let file = dir.join("глубже").join("a.json");
        assert_eq!(read_json(&file), Ok(None));
        write_json(&file, &json!({ "a": 1 })).unwrap();
        write_json(&file, &json!({ "a": 2 })).unwrap();
        assert_eq!(read_json(&file), Ok(Some(json!({ "a": 2 }))));
        assert_eq!(names(file.parent().unwrap()), ["a.json"]);
        // файл из Блокнота начинается с метки UTF-8
        std::fs::write(&file, "\u{feff}{\"a\": 3}").unwrap();
        assert_eq!(read_json(&file), Ok(Some(json!({ "a": 3 }))));
        std::fs::write(&file, "{").unwrap();
        assert!(read_json(&file).is_err());
        assert_eq!(sha256(&file).unwrap(), sha256_of(b"{"));
        assert_eq!(names(&dir.join("нет")), Vec::<String>::new());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
