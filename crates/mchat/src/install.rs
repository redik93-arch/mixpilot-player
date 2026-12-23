//! Номер установки: случайный UUID этой копии программы в `install.json` папки данных.
//!
//! По нему сайт отличает один компьютер от другого и узнаёт повторно присланное. О человеке он
//! ничего не говорит; у MixPilot и Studio на одном компьютере номера разные.

use crate::files;
use serde_json::{json, Value};
use std::path::Path;

const FILE: &str = "install.json";

/// Номер этой установки. Файла нет или он испорчен — номер создаётся заново.
pub fn ensure(data: &Path) -> std::io::Result<String> {
    let file = data.join(FILE);
    if let Ok(Some(saved)) = files::read_json(&file) {
        if let Some(id) = saved
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| files::is_uuid(id))
        {
            return Ok(id.to_lowercase());
        }
    }
    let id = files::uuid();
    files::write_json(
        &file,
        &json!({ "id": id, "createdAt": files::iso(files::now_ms()) }),
    )?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_number_is_made_once() {
        let dir = files::scratch("install");
        let id = ensure(&dir).unwrap();
        assert!(files::is_uuid(&id));
        assert_eq!(ensure(&dir).unwrap(), id);
        std::fs::write(dir.join(FILE), "испорчен").unwrap();
        let fresh = ensure(&dir).unwrap();
        assert_ne!(fresh, id);
        assert_eq!(ensure(&dir).unwrap(), fresh);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
