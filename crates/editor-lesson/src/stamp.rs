//! Отпечаток урока, время и номера: то, чем занятие подписывает свои файлы.
//!
//! Всё здесь считается так же, как в приложении MixPilot: отчёты двух программ лежат в одной папке
//! ученика и уходят в MChat одной очередью.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// SHA-256 (FIPS 180-4). Своя, чтобы не тянуть библиотеку ради одного отпечатка.
pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    // сообщение, бит 1, нули до 56 байтов по модулю 64, длина в битах
    let mut message = bytes.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&((bytes.len() as u64).wrapping_mul(8)).to_be_bytes());

    let mut w = [0u32; 64];
    for block in message.chunks_exact(64) {
        for (i, word) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choose = (e & f) ^ (!e & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(choose)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let majority = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(majority);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, value) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *slot = slot.wrapping_add(value);
        }
    }
    let mut out = [0u8; 32];
    for (chunk, word) in out.chunks_exact_mut(4).zip(state) {
        chunk.copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Отпечаток файла урока: первые 16 знаков SHA-256 от его байтов. По нему в отчёте видно, какую
/// редакцию урока проходил ученик.
pub fn revision(bytes: &[u8]) -> String {
    hex(&sha256(bytes)[..8])
}

/// Дата и время по календарю.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Civil {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub millis: u32,
}

impl Civil {
    /// Всемирное время по счёту миллисекунд от 1 января 1970 года.
    pub fn from_unix_ms(ms: i64) -> Civil {
        let days = ms.div_euclid(86_400_000);
        let rest = ms.rem_euclid(86_400_000);
        // дни в дату: счёт эрами по 400 лет от 1 марта, так високосный день оказывается последним
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let day_of_era = z.rem_euclid(146_097);
        let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let shifted_month = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
        let month = if shifted_month < 10 {
            shifted_month + 3
        } else {
            shifted_month - 9
        };
        let year = year_of_era + era * 400 + i64::from(month <= 2);
        Civil {
            year,
            month: month as u32,
            day: day as u32,
            hour: (rest / 3_600_000) as u32,
            minute: (rest / 60_000 % 60) as u32,
            second: (rest / 1000 % 60) as u32,
            millis: (rest % 1000) as u32,
        }
    }

    /// Сколько миллисекунд от 1 января 1970 года до этой даты, если считать её всемирным
    /// временем. Обратно к `from_unix_ms`.
    pub fn unix_ms(&self) -> i64 {
        // тот же счёт эрами по 400 лет от 1 марта
        let year = self.year - i64::from(self.month <= 2);
        let era = year.div_euclid(400);
        let year_of_era = year.rem_euclid(400);
        let month = i64::from(self.month);
        let shifted_month = if month > 2 { month - 3 } else { month + 9 };
        let day_of_year = (153 * shifted_month + 2) / 5 + i64::from(self.day) - 1;
        let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
        let days = era * 146_097 + day_of_era - 719_468;
        days * 86_400_000
            + i64::from(self.hour) * 3_600_000
            + i64::from(self.minute) * 60_000
            + i64::from(self.second) * 1000
            + i64::from(self.millis)
    }
}

/// Время, как его пишут MixPilot и MChat: `2026-11-28T19:05:12.000Z`.
pub fn iso(unix_ms: i64) -> String {
    let t = Civil::from_unix_ms(unix_ms);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        t.year, t.month, t.day, t.hour, t.minute, t.second, t.millis
    )
}

/// Метка в именах файлов занятия: местное время до минуты, `2026-11-28T19-05`.
pub fn file_stamp(local: &Civil) -> String {
    format!(
        "{:04}-{:02}-{:02}T{:02}-{:02}",
        local.year, local.month, local.day, local.hour, local.minute
    )
}

/// Сколько сейчас миллисекунд от 1 января 1970 года.
pub fn now_ms() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(since) => since.as_millis() as i64,
        Err(before) => -(before.duration().as_millis() as i64),
    }
}

/// Сколько сейчас времени по часам этого компьютера. Им подписаны папка и файлы занятия: ученик
/// и преподаватель ищут их по тому времени, которое видели на своих часах.
#[cfg(windows)]
pub fn local_now() -> Civil {
    #[repr(C)]
    #[derive(Default)]
    struct WinTime {
        year: u16,
        month: u16,
        _day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        millis: u16,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetLocalTime(time: *mut WinTime);
    }
    let mut time = WinTime::default();
    // SAFETY: GetLocalTime только заполняет структуру, на которую ей дали указатель; структура
    // повторяет SYSTEMTIME из Windows поле в поле.
    unsafe { GetLocalTime(&mut time) };
    Civil {
        year: i64::from(time.year),
        month: u32::from(time.month),
        day: u32::from(time.day),
        hour: u32::from(time.hour),
        minute: u32::from(time.minute),
        second: u32::from(time.second),
        millis: u32::from(time.millis),
    }
}

#[cfg(unix)]
pub fn local_now() -> Civil {
    let now = now_ms();
    let seconds = now.div_euclid(1000) as libc::time_t;
    // SAFETY: система разбирает переданное ей число и заполняет структуру, на которую дали указатель.
    let time = unsafe {
        let mut time: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&seconds, &mut time).is_null() {
            return Civil::from_unix_ms(now);
        }
        time
    };
    Civil {
        year: i64::from(time.tm_year) + 1900,
        month: time.tm_mon as u32 + 1,
        day: time.tm_mday as u32,
        hour: time.tm_hour as u32,
        minute: time.tm_min as u32,
        second: time.tm_sec as u32,
        millis: now.rem_euclid(1000) as u32,
    }
}

/// Номер из шестнадцати случайных байтов, записанный как UUID версии 4:
/// `3f2a6c1e-8f0b-4d57-9a3e-0c1d2e3f4a5b`.
pub fn uuid_text(mut bytes: [u8; 16]) -> String {
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    format!(
        "{}-{}-{}-{}-{}",
        hex(&bytes[..4]),
        hex(&bytes[4..6]),
        hex(&bytes[6..8]),
        hex(&bytes[8..10]),
        hex(&bytes[10..])
    )
}

/// Новый случайный номер: для итога урока и для элемента очереди отправки.
pub fn new_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut bytes = [0u8; 16];
    if getrandom::fill(&mut bytes).is_err() {
        // у системы нет случайных чисел (так не бывает на Windows): номер из времени и счётчика
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|since| since.as_nanos())
            .unwrap_or_default();
        let seed = format!(
            "{nanos} {} {}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        bytes.copy_from_slice(&sha256(seed.as_bytes())[..16]);
    }
    uuid_text(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_the_standard_vectors() {
        assert_eq!(
            hex(&sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex(&sha256(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        // длина ровно в блок и на байт больше: дополнение уходит в следующий блок
        assert_eq!(
            hex(&sha256(&[b'a'; 64])),
            "ffe054fe7ae0cb6dc65c3af9b61d5209f439851db43d0ba5997337df154668eb"
        );
        assert_eq!(
            hex(&sha256(&[b'a'; 1_000_000])),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    #[test]
    fn revision_is_the_first_sixteen_digits() {
        assert_eq!(revision(b"abc"), "ba7816bf8f01cfea");
        assert_eq!(revision(b""), "e3b0c44298fc1c14");
    }

    #[test]
    fn time_is_written_the_way_javascript_writes_it() {
        assert_eq!(iso(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso(1_795_892_712_120), "2026-11-28T19:05:12.120Z");
        // високосный день и последняя миллисекунда года
        assert_eq!(iso(1_709_164_800_000), "2024-02-29T00:00:00.000Z");
        assert_eq!(iso(1_735_689_599_999), "2024-12-31T23:59:59.999Z");
        assert_eq!(iso(951_782_400_000), "2000-02-29T00:00:00.000Z");
        assert_eq!(iso(-1), "1969-12-31T23:59:59.999Z");
    }

    #[test]
    fn a_date_turns_back_into_the_same_moment() {
        for ms in [
            0,
            -1,
            1_795_892_712_120,
            1_709_164_800_000,
            1_735_689_599_999,
            951_782_400_000,
            // 1 марта: первый день года в счёте эрами
            1_709_251_200_000,
            // за 1900 год: високосных столетий в нём нет
            -2_203_891_200_001,
        ] {
            assert_eq!(Civil::from_unix_ms(ms).unix_ms(), ms, "{}", iso(ms));
        }
        let hour = Civil {
            year: 2026,
            month: 11,
            day: 29,
            hour: 21,
            minute: 15,
            second: 0,
            millis: 0,
        };
        assert_eq!(iso(hour.unix_ms()), "2026-11-29T21:15:00.000Z");
    }

    #[test]
    fn file_stamp_keeps_minutes_and_sorts_as_text() {
        let local = Civil::from_unix_ms(1_795_892_712_120);
        assert_eq!(file_stamp(&local), "2026-11-28T19-05");
        let early = Civil::from_unix_ms(1_767_229_260_000);
        assert_eq!(file_stamp(&early), "2026-01-01T01-01");
    }

    #[test]
    fn local_time_is_a_real_date_close_to_universal_time() {
        let (local, universal) = (local_now(), Civil::from_unix_ms(now_ms()));
        assert!((1..=12).contains(&local.month) && (1..=31).contains(&local.day));
        assert!(local.hour < 24 && local.minute < 60 && local.second < 61);
        // пояса отстоят от всемирного времени не больше чем на сутки: год тот же или соседний
        assert!(
            (local.year - universal.year).abs() <= 1,
            "{local:?} и {universal:?}"
        );
    }

    #[test]
    fn ids_are_version_four_uuids() {
        assert_eq!(uuid_text([0; 16]), "00000000-0000-4000-8000-000000000000");
        assert_eq!(uuid_text([0xff; 16]), "ffffffff-ffff-4fff-bfff-ffffffffffff");
        let (a, b) = (new_id(), new_id());
        assert_ne!(a, b);
        for id in [a, b] {
            assert_eq!(id.len(), 36);
            assert_eq!(&id[14..15], "4");
            assert!(matches!(&id[19..20], "8" | "9" | "a" | "b"));
            assert!(id
                .chars()
                .all(|c| c == '-' || c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        }
    }
}
