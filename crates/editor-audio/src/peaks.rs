//! Волна записи для ленты.
//!
//! Чтобы нарисовать час звука в окне шириной в тысячу точек, читать весь файл нельзя. При импорте
//! запись один раз просматривается целиком, и для каждых 256 кадров запоминаются наименьший и
//! наибольший сэмпл. Над этим слоем лежат слои грубее, каждый вчетверо: лента берёт тот, что
//! подходит к масштабу. Ближе 256 кадров на точку лента читает сам файл.

use crate::wav::WavFile;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

/// Кадров в одной ячейке самого подробного слоя.
pub const BASE: u64 = 256;
/// Во сколько раз каждый следующий слой грубее.
const FACTOR: usize = 4;
/// Слой грубее не строится, когда в нём осталось бы меньше стольких ячеек.
const SMALLEST_LEVEL: usize = 64;

/// Наименьший и наибольший сэмпл на отрезке.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MinMax {
    pub min: f32,
    pub max: f32,
}

impl MinMax {
    /// Пустой отрезок: любое значение его расширит.
    pub const EMPTY: MinMax = MinMax {
        min: f32::INFINITY,
        max: f32::NEG_INFINITY,
    };

    #[inline]
    pub fn add(&mut self, sample: f32) {
        self.min = self.min.min(sample);
        self.max = self.max.max(sample);
    }

    #[inline]
    pub fn join(&mut self, other: MinMax) {
        self.min = self.min.min(other.min);
        self.max = self.max.max(other.max);
    }

    pub fn is_empty(&self) -> bool {
        self.min > self.max
    }
}

struct Level {
    /// Кадров в ячейке.
    bin: u64,
    /// Ячейки подряд, в каждой по одному значению на канал.
    data: Vec<MinMax>,
}

pub struct Peaks {
    channels: usize,
    frames: u64,
    levels: Vec<Level>,
}

impl Peaks {
    /// Построить волну записи. `progress` получает готовую долю в тысячных; `cancel` прерывает
    /// работу (тогда возвращается `None`).
    pub fn build(file: &WavFile, progress: &AtomicU32, cancel: &AtomicBool) -> io::Result<Option<Peaks>> {
        let info = file.info();
        let channels = info.channels as usize;
        let bins = info.frames.div_ceil(BASE) as usize;
        let mut base = Vec::with_capacity(bins * channels);
        // читаем кусками примерно по секунде звука, кратно ячейке
        let chunk_frames = (BASE * 256) as usize;
        let mut buf = vec![0.0f32; chunk_frames * channels];
        let mut scratch = Vec::new();
        let mut frame = 0u64;
        while frame < info.frames {
            if cancel.load(Relaxed) {
                return Ok(None);
            }
            let got = file.read(frame, &mut buf, &mut scratch)?;
            if got == 0 {
                break;
            }
            for cell in buf[..got * channels].chunks(BASE as usize * channels) {
                let start = base.len();
                base.resize(start + channels, MinMax::EMPTY);
                for sample_frame in cell.chunks_exact(channels) {
                    for (slot, &sample) in base[start..].iter_mut().zip(sample_frame) {
                        slot.add(sample);
                    }
                }
            }
            frame += got as u64;
            progress.store((frame * 1000 / info.frames.max(1)) as u32, Relaxed);
        }
        progress.store(1000, Relaxed);
        Ok(Some(Peaks::from_base(channels, frame, base)))
    }

    /// Волна по готовым сэмплам в памяти (для тестов и коротких кусков).
    pub fn from_samples(channels: usize, interleaved: &[f32]) -> Peaks {
        let channels = channels.max(1);
        let mut base = Vec::new();
        for cell in interleaved.chunks(BASE as usize * channels) {
            let start = base.len();
            base.resize(start + channels, MinMax::EMPTY);
            for sample_frame in cell.chunks_exact(channels) {
                for (slot, &sample) in base[start..].iter_mut().zip(sample_frame) {
                    slot.add(sample);
                }
            }
        }
        Peaks::from_base(channels, (interleaved.len() / channels) as u64, base)
    }

    fn from_base(channels: usize, frames: u64, base: Vec<MinMax>) -> Peaks {
        let mut levels = vec![Level {
            bin: BASE,
            data: base,
        }];
        loop {
            let last = levels.last().expect("первый слой есть всегда");
            let bins = last.data.len() / channels;
            if bins / FACTOR < SMALLEST_LEVEL {
                break;
            }
            let mut data = Vec::with_capacity(bins.div_ceil(FACTOR) * channels);
            for group in last.data.chunks(FACTOR * channels) {
                let start = data.len();
                data.resize(start + channels, MinMax::EMPTY);
                for cell in group.chunks_exact(channels) {
                    for (slot, &value) in data[start..].iter_mut().zip(cell) {
                        slot.join(value);
                    }
                }
            }
            let bin = last.bin * FACTOR as u64;
            levels.push(Level { bin, data });
        }
        Peaks {
            channels,
            frames,
            levels,
        }
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Наименьший и наибольший сэмпл канала на кадрах от `from` до `to` (не включая `to`).
    /// Границы округляются до ячеек наружу: отрезок короче ячейки даёт значение всей ячейки.
    /// За пределами записи ответ пустой.
    pub fn range(&self, channel: usize, from: u64, to: u64) -> MinMax {
        let to = to.min(self.frames);
        if channel >= self.channels || from >= to {
            return MinMax::EMPTY;
        }
        // самый грубый слой, у которого на отрезок приходится хотя бы две ячейки
        let span = to - from;
        let level = self
            .levels
            .iter()
            .rev()
            .find(|level| level.bin * 2 <= span)
            .unwrap_or(&self.levels[0]);
        let first = (from / level.bin) as usize;
        let last = ((to - 1) / level.bin) as usize;
        let mut result = MinMax::EMPTY;
        for bin in first..=last {
            if let Some(&value) = level.data.get(bin * self.channels + channel) {
                result.join(value);
            }
        }
        result
    }

    /// Сколько памяти занимает волна, байты.
    pub fn memory(&self) -> usize {
        self.levels
            .iter()
            .map(|l| l.data.len() * std::mem::size_of::<MinMax>())
            .sum()
    }
}
