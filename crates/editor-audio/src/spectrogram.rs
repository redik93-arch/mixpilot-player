//! Спектрограмма записи для ленты: какие частоты где звучат.
//!
//! Запись один раз просматривается целиком, в фоне, как для волны. Каналы складываются в один,
//! спектр считается окнами Ханна около 43 мс (2048 кадров на 48 кГц). Столбец спектрограммы —
//! отрезок записи, строка — полоса частот от 40 Гц до 16 кГц (но не выше половины частоты
//! дискретизации) в логарифмической шкале: октава занимает одинаковую высоту и внизу, и вверху.
//! В клетке — самая громкая частота полосы на этом отрезке, поэтому узкий свист (звон микрофона)
//! не теряется и виден яркой чертой поперёк записи.
//!
//! Столбцов не больше 32 768: у длинной записи столбец длиннее, и окна в нём идут через
//! половину своей длины, а в клетку идёт самое громкое из них.

use crate::fft::fft;
use crate::wav::WavFile;
use std::f64::consts::PI;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

/// Строк: полос частот.
pub const ROWS: usize = 128;
/// Нижняя частота нижней строки, Гц.
pub const FREQ_LOW: f64 = 40.0;
/// Верхняя частота верхней строки, Гц, если частота дискретизации позволяет.
pub const FREQ_HIGH: f64 = 16_000.0;
/// Больше столбцов не бывает: у длинной записи столбец длиннее.
pub const COLUMNS_MAX: u64 = 32_768;
/// Уровень клетки хранится байтом через полдецибела: 0 — −127,5 дБ и тише, 255 — 0 дБ и громче.
/// 0 дБ — синус на всю шкалу.
pub const LEVEL_FLOOR_DB: f32 = -127.5;
/// Кадров записи, читаемых за раз.
const CHUNK: usize = 65_536;

/// Длина окна спектра на частоте `rate`: около 43 мс.
pub fn window_len(rate: u32) -> usize {
    if rate > 64_000 {
        4096
    } else if rate > 32_000 {
        2048
    } else {
        1024
    }
}

/// Сколько кадров в столбце и сколько столбцов у записи длиной `frames` на частоте `rate`.
/// Столбец не короче четверти окна.
pub fn layout(frames: u64, rate: u32) -> (u64, usize) {
    let quarter = window_len(rate) as u64 / 4;
    let hop = frames.div_ceil(COLUMNS_MAX).max(quarter);
    (hop, frames.div_ceil(hop) as usize)
}

pub struct Spectrogram {
    rate: u32,
    hop: u64,
    columns: usize,
    high: f64,
    /// Столбец за столбцом, в каждом `ROWS` уровней снизу вверх.
    levels: Vec<u8>,
}

/// Откуда берётся звук: один канал, кадры подряд, тишина за краями записи.
trait Mono {
    fn fill(&mut self, from: i64, out: &mut [f64]) -> io::Result<()>;
}

/// Звук из файла: читается кусками вперёд, прочитанное позади окна забывается.
struct FileMono<'a> {
    file: &'a WavFile,
    channels: usize,
    frames: i64,
    /// Кадр, с которого начинается `buf`.
    start: i64,
    buf: Vec<f64>,
    raw: Vec<f32>,
    scratch: Vec<u8>,
}

impl Mono for FileMono<'_> {
    fn fill(&mut self, from: i64, out: &mut [f64]) -> io::Result<()> {
        out.fill(0.0);
        let first = from.max(0);
        let last = (from + out.len() as i64).min(self.frames);
        if last <= first {
            return Ok(());
        }
        while self.start + (self.buf.len() as i64) < last {
            // окна идут только вперёд: то, что позади этого окна, больше не нужно
            if first > self.start {
                let behind = (first - self.start) as usize;
                if behind < self.buf.len() {
                    self.buf.drain(..behind);
                } else {
                    self.buf.clear();
                }
                self.start = first;
            }
            let at = self.start + self.buf.len() as i64;
            let want = CHUNK.min((self.frames - at) as usize);
            self.raw.resize(want * self.channels, 0.0);
            let got = self.file.read(at as u64, &mut self.raw, &mut self.scratch)?;
            if got == 0 {
                break;
            }
            let scale = 1.0 / self.channels as f64;
            self.buf.extend(
                self.raw[..got * self.channels]
                    .chunks_exact(self.channels)
                    .map(|frame| frame.iter().map(|v| f64::from(*v)).sum::<f64>() * scale),
            );
        }
        for frame in first..last {
            if let Some(value) = self.buf.get((frame - self.start) as usize) {
                out[(frame - from) as usize] = *value;
            }
        }
        Ok(())
    }
}

/// Звук из памяти: пары, тройки… сэмплов по числу каналов.
struct SliceMono<'a> {
    channels: usize,
    interleaved: &'a [f32],
}

impl Mono for SliceMono<'_> {
    fn fill(&mut self, from: i64, out: &mut [f64]) -> io::Result<()> {
        let frames = (self.interleaved.len() / self.channels) as i64;
        let scale = 1.0 / self.channels as f64;
        for (i, value) in out.iter_mut().enumerate() {
            let frame = from + i as i64;
            *value = if (0..frames).contains(&frame) {
                let at = frame as usize * self.channels;
                self.interleaved[at..at + self.channels]
                    .iter()
                    .map(|v| f64::from(*v))
                    .sum::<f64>()
                    * scale
            } else {
                0.0
            };
        }
        Ok(())
    }
}

impl Spectrogram {
    /// Спектрограмма записи. `progress` получает готовую долю в тысячных, `cancel` прерывает
    /// работу (тогда возвращается `None`).
    pub fn build(
        file: &WavFile,
        progress: &AtomicU32,
        cancel: &AtomicBool,
    ) -> io::Result<Option<Spectrogram>> {
        let info = file.info();
        let mut mono = FileMono {
            file,
            channels: usize::from(info.channels.max(1)),
            frames: info.frames as i64,
            start: 0,
            buf: Vec::new(),
            raw: Vec::new(),
            scratch: Vec::new(),
        };
        compute(info.sample_rate, info.frames, &mut mono, progress, cancel)
    }

    /// Спектрограмма звука в памяти (для тестов и коротких кусков).
    pub fn from_samples(rate: u32, channels: usize, interleaved: &[f32]) -> Spectrogram {
        let channels = channels.max(1);
        let mut mono = SliceMono {
            channels,
            interleaved,
        };
        let frames = (interleaved.len() / channels) as u64;
        compute(
            rate,
            frames,
            &mut mono,
            &AtomicU32::new(0),
            &AtomicBool::new(false),
        )
        .ok()
        .flatten()
        .expect("звук в памяти читается всегда")
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Кадров записи в столбце.
    pub fn hop(&self) -> u64 {
        self.hop
    }

    pub fn columns(&self) -> usize {
        self.columns
    }

    /// Верхняя частота верхней строки, Гц.
    pub fn high(&self) -> f64 {
        self.high
    }

    /// Уровни столбца снизу вверх, байтами (см. `LEVEL_FLOOR_DB`).
    pub fn column(&self, column: usize) -> &[u8] {
        &self.levels[column * ROWS..(column + 1) * ROWS]
    }

    /// Уровень клетки, дБ: 0 дБ — синус на всю шкалу.
    pub fn level_db(&self, column: usize, row: usize) -> f32 {
        byte_db(self.column(column)[row])
    }

    /// Частота на высоте `share` от низа (0) до верха (1), Гц.
    pub fn freq_at(&self, share: f64) -> f64 {
        FREQ_LOW * (self.high / FREQ_LOW).powf(share.clamp(0.0, 1.0))
    }

    /// Высота частоты `hz` от низа (0) до верха (1).
    pub fn share_of(&self, hz: f64) -> f64 {
        ((hz / FREQ_LOW).ln() / (self.high / FREQ_LOW).ln()).clamp(0.0, 1.0)
    }

    /// Строка, в которой лежит частота `hz`.
    pub fn row_of(&self, hz: f64) -> usize {
        ((self.share_of(hz) * ROWS as f64) as usize).min(ROWS - 1)
    }

    /// Столбец, в котором лежит кадр записи `frame`.
    pub fn column_of(&self, frame: u64) -> usize {
        ((frame / self.hop) as usize).min(self.columns.saturating_sub(1))
    }
}

/// Байт уровня в децибелы.
pub fn byte_db(level: u8) -> f32 {
    LEVEL_FLOOR_DB + f32::from(level) * 0.5
}

fn db_byte(db: f64) -> u8 {
    ((db - f64::from(LEVEL_FLOOR_DB)) * 2.0).round().clamp(0.0, 255.0) as u8
}

fn compute(
    rate: u32,
    frames: u64,
    mono: &mut impl Mono,
    progress: &AtomicU32,
    cancel: &AtomicBool,
) -> io::Result<Option<Spectrogram>> {
    let rate = rate.max(1);
    let n = window_len(rate);
    let (hop, columns) = layout(frames, rate);
    let high = FREQ_HIGH.min(f64::from(rate) / 2.0);
    // полосы спектра каждой строки; строка уже полосы берёт ближайшую к своей середине
    let bin = |hz: f64| hz * n as f64 / f64::from(rate);
    let edge = |row: usize| FREQ_LOW * (high / FREQ_LOW).powf(row as f64 / ROWS as f64);
    let half = n / 2;
    let rows: Vec<(usize, usize)> = (0..ROWS)
        .map(|row| {
            let (lo, hi) = (
                bin(edge(row)).ceil() as usize,
                bin(edge(row + 1)).floor() as usize,
            );
            if lo <= hi {
                (lo.min(half), hi.min(half))
            } else {
                let middle = (bin((edge(row) * edge(row + 1)).sqrt()).round() as usize).min(half);
                (middle, middle)
            }
        })
        .collect();
    let window: Vec<f64> = (0..n)
        .map(|i| 0.5 - 0.5 * (2.0 * PI * i as f64 / n as f64).cos())
        .collect();
    // синус амплитуды A даёт в своей полосе |X| = A·n/4: мощность в долях полной шкалы
    let norm = 1.0 / (n as f64 / 4.0).powi(2);
    // в длинном столбце окна идут через половину своей длины
    let per_column = hop.div_ceil(n as u64 / 2).max(1);
    // окно не выходит за края записи, если она длиннее окна: обрыв звука на краю дал бы всплеск
    // всех частот, и конец записи на ленте выглядел бы ударом
    let last_start = (frames as i64 - n as i64).max(0);
    let (mut re, mut im, mut sound) = (vec![0.0; n], vec![0.0; n], vec![0.0; n]);
    let mut loudest = vec![0.0f64; ROWS];
    let mut levels = Vec::with_capacity(columns * ROWS);
    for column in 0..columns {
        if cancel.load(Relaxed) {
            return Ok(None);
        }
        loudest.fill(0.0);
        for part in 0..per_column {
            let middle = column as f64 * hop as f64 + (part as f64 + 0.5) * hop as f64 / per_column as f64;
            let from = (middle.round() as i64 - half as i64).clamp(0, last_start);
            mono.fill(from, &mut sound)?;
            for i in 0..n {
                re[i] = sound[i] * window[i];
                im[i] = 0.0;
            }
            fft(&mut re, &mut im);
            for (top, &(lo, hi)) in loudest.iter_mut().zip(&rows) {
                for k in lo..=hi {
                    let power = (re[k] * re[k] + im[k] * im[k]) * norm;
                    if power > *top {
                        *top = power;
                    }
                }
            }
        }
        levels.extend(loudest.iter().map(|power| {
            if *power > 0.0 {
                db_byte(10.0 * power.log10())
            } else {
                0
            }
        }));
        progress.store(((column + 1) * 1000 / columns.max(1)) as u32, Relaxed);
    }
    progress.store(1000, Relaxed);
    Ok(Some(Spectrogram {
        rate,
        hop,
        columns,
        high,
        levels,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_level_byte_goes_both_ways() {
        assert_eq!(db_byte(0.0), 255);
        assert_eq!(db_byte(-200.0), 0);
        assert_eq!(byte_db(db_byte(-28.0)), -28.0);
        assert_eq!(byte_db(db_byte(-28.3)), -28.5);
    }

    #[test]
    fn a_long_recording_has_longer_columns() {
        // минута на 48 кГц: столбец в четверть окна, около 11 мс
        assert_eq!(layout(60 * 48_000, 48_000), (512, 5625));
        // час: столбцов не больше предела
        let (hop, columns) = layout(3600 * 48_000, 48_000);
        assert!(columns as u64 <= COLUMNS_MAX && hop * columns as u64 >= 3600 * 48_000);
        assert_eq!(layout(0, 48_000), (512, 0));
    }
}
