//! Запись WAV кусками: моно, 16 кГц.

use mixpilot_editor_audio::resample::Kernel;
use mixpilot_editor_audio::{WavError, WavFile};
use std::io;
use std::path::Path;

/// Частота, на которой слушают модели.
pub const RATE: u32 = 16_000;
/// Кадров за одно чтение с диска.
const CHUNK: usize = 1 << 16;
/// Сумма каналов тише самого громкого из них во столько раз: каналы в противофазе или один пустой.
const CANCELLED: f64 = 0.4;

/// Открытая запись.
pub struct Sound {
    file: WavFile,
}

impl Sound {
    pub fn open(path: &Path) -> Result<Sound, WavError> {
        Ok(Sound {
            file: WavFile::open(path)?,
        })
    }

    /// Частота записи.
    pub fn rate(&self) -> u32 {
        self.file.info().sample_rate
    }

    /// Длина записи в кадрах.
    pub fn frames(&self) -> u64 {
        self.file.info().frames
    }

    pub fn seconds(&self) -> f64 {
        self.frames() as f64 / f64::from(self.rate())
    }

    /// Кадры записи с `from`, сведённые в моно, на частоте записи. За концом записи — тишина.
    pub fn mono(&self, from: u64, frames: usize) -> io::Result<Vec<f32>> {
        let channels = usize::from(self.file.info().channels);
        let mut out = Vec::with_capacity(frames);
        let mut scratch = Vec::new();
        let mut block = vec![0.0f32; CHUNK.min(frames.max(1)) * channels];
        while out.len() < frames {
            let wanted = (frames - out.len()).min(CHUNK);
            let block = &mut block[..wanted * channels];
            self.file.read(from + out.len() as u64, block, &mut scratch)?;
            if channels == 1 {
                out.extend_from_slice(block);
            } else {
                mix(block, channels, &mut out);
            }
        }
        Ok(out)
    }

    /// Звук с `from` до `to` секунд, 16 кГц.
    pub fn listen(&self, from: f64, to: f64) -> io::Result<Vec<f32>> {
        let first = (from * f64::from(RATE)).round() as u64;
        let last = (to * f64::from(RATE)).round() as u64;
        let count = last.saturating_sub(first) as usize;
        let rate = self.rate();
        if rate == RATE {
            return self.mono(first, count);
        }
        let kernel = Kernel::new(rate, RATE);
        let step = f64::from(rate) / f64::from(RATE);
        let reach = kernel.reach() as u64 + 2;
        // кадр записи, с которого начинается чтение: фильтру нужны соседи слева
        let start = ((first as f64 * step) as u64).saturating_sub(reach);
        let end = (last as f64 * step) as u64 + reach;
        let data = self.mono(start, (end - start) as usize)?;
        Ok((0..count as u64)
            .map(|n| kernel.frame_at(&data, 1, (first + n) as f64 * step - start as f64)[0])
            .collect())
    }
}

/// Свести каналы в один. Обычно это среднее; если среднее почти пропало (каналы в противофазе)
/// или звук есть только в одном канале, берётся самый громкий канал.
fn mix(block: &[f32], channels: usize, out: &mut Vec<f32>) {
    let mut power = vec![0.0f64; channels];
    let mut whole = 0.0f64;
    for frame in block.chunks_exact(channels) {
        let mut sum = 0.0f32;
        for (power, &x) in power.iter_mut().zip(frame) {
            *power += f64::from(x) * f64::from(x);
            sum += x;
        }
        let mean = f64::from(sum) / channels as f64;
        whole += mean * mean;
    }
    let (loudest, most) =
        power.iter().enumerate().fold(
            (0, 0.0),
            |best, (at, &power)| if power > best.1 { (at, power) } else { best },
        );
    let frames = block.chunks_exact(channels);
    if whole < most * CANCELLED * CANCELLED {
        out.extend(frames.map(|frame| frame[loudest]));
    } else {
        out.extend(frames.map(|frame| frame.iter().sum::<f32>() / channels as f32));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channels_become_one() {
        let mut out = Vec::new();
        mix(&[0.5, 0.3, -0.5, -0.1], 2, &mut out);
        assert!(
            (out[0] - 0.4).abs() < 1e-6 && (out[1] + 0.3).abs() < 1e-6,
            "{out:?}"
        );
    }

    #[test]
    fn channels_in_opposite_phase_do_not_vanish() {
        let mut out = Vec::new();
        mix(&[0.5, -0.5, -0.25, 0.25], 2, &mut out);
        assert_eq!(out, [0.5, -0.25]);
    }

    #[test]
    fn an_empty_channel_does_not_make_the_sound_quieter() {
        // запись моно в первом канале четырёхканального файла
        let mut out = Vec::new();
        mix(&[0.5, 0.0, 0.0, 0.0, -0.5, 0.0, 0.0, 0.0], 4, &mut out);
        assert_eq!(out, [0.5, -0.5]);
    }
}
