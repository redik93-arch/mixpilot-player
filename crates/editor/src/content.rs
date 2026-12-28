//! По чему узнаётся файл записи, когда имя и папка не важны: его могли переложить или переименовать.

use mixpilot_mchat::files;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

/// Сколько мест файла смотреть и по сколько байтов: читать целиком запись в несколько гигабайт долго.
const PLACES: u64 = 64;
const PLACE: usize = 4096;

/// Отпечаток файла: его длина и байты в [`PLACES`] местах.
pub fn key(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let mut seen = size.to_le_bytes().to_vec();
    let mut place = vec![0u8; PLACE];
    for n in 0..PLACES {
        let at = size.saturating_sub(PLACE as u64) as u128 * u128::from(n) / u128::from(PLACES - 1);
        file.seek(SeekFrom::Start(at as u64))?;
        let mut got = 0;
        while got < place.len() {
            match file.read(&mut place[got..])? {
                0 => break,
                more => got += more,
            }
        }
        seen.extend_from_slice(&place[..got]);
    }
    Ok(files::sha256_of(&seen)[..12].to_string())
}
