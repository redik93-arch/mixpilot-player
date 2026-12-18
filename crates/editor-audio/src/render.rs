//! Готовый файл: сведение проекта на диск.

use crate::mix::{Mixer, SourceBank};
use crate::wav::{SampleFormat, WavWriter};
use mixpilot_editor_core::{Project, Time};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

/// Что и как записать.
#[derive(Debug, Clone)]
pub struct RenderSpec {
    pub path: PathBuf,
    pub sample_rate: u32,
    /// 1 — моно (полусумма каналов), 2 — стерео.
    pub channels: u16,
    pub format: SampleFormat,
    /// Отрезок проекта, который попадает в файл.
    pub from: Time,
    pub to: Time,
}

impl RenderSpec {
    /// Весь проект от начала до конца последнего элемента и хвоста ревербератора после него,
    /// стерео 24 бита на частоте проекта.
    pub fn whole_project(project: &Project, path: PathBuf) -> RenderSpec {
        RenderSpec {
            path,
            sample_rate: project.sample_rate,
            channels: 2,
            format: SampleFormat::Pcm24,
            from: Time::ZERO,
            to: project.sound_end(),
        }
    }
}

/// Что получилось в файле.
#[derive(Debug, Clone, PartialEq)]
pub struct RenderReport {
    pub frames: u64,
    /// Наибольший по модулю сэмпл до записи в файл.
    pub peak: f32,
    /// Сколько сэмплов вышло за полную шкалу. В файле 16 и 24 бита они срезаны.
    pub over: u64,
}

#[derive(Debug)]
pub enum RenderError {
    /// Отрезок пустой: в проекте нет звука или конец левее начала.
    Empty,
    Io(PathBuf, io::Error),
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RenderError::Empty => f.write_str("в проекте нет звука, который можно записать в файл"),
            RenderError::Io(path, e) => write!(f, "{}: {e}", path.display()),
        }
    }
}

impl std::error::Error for RenderError {}

/// Кадров за один проход.
const BLOCK: usize = 8192;

/// Свести проект в файл WAV. `progress` получает готовую долю в тысячных, `cancel` прерывает
/// работу (тогда возвращается `None`). Файл появляется под своим именем только целиком
/// записанным: недописанный остаётся под временным именем и удаляется.
pub fn render_to_file(
    project: &Project,
    bank: &SourceBank,
    spec: &RenderSpec,
    progress: &AtomicU32,
    cancel: &AtomicBool,
) -> Result<Option<RenderReport>, RenderError> {
    let rate = spec.sample_rate.max(1);
    // те же границы кадров, что у сведения: последний неполный кадр проекта в файл попадает
    let first = spec.from.max(Time::ZERO).to_frames_ceil(rate);
    let last = spec.to.to_frames_ceil(rate);
    if last <= first {
        return Err(RenderError::Empty);
    }
    let total = (last - first) as u64;
    let channels = spec.channels.clamp(1, 2);

    let mut tmp = spec.path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let io_err = |path: &Path| {
        let path = path.to_path_buf();
        move |e| RenderError::Io(path, e)
    };
    let result = (|| {
        let mut writer = WavWriter::create(&tmp, rate, channels, spec.format).map_err(io_err(&tmp))?;
        let mut mixer = Mixer::new(rate);
        let mut stereo = vec![0.0f32; BLOCK * 2];
        let mut mono = vec![0.0f32; BLOCK];
        let (mut done, mut peak, mut over) = (0u64, 0.0f32, 0u64);
        while done < total {
            if cancel.load(Relaxed) {
                return Ok(None);
            }
            let n = (total - done).min(BLOCK as u64) as usize;
            let block = &mut stereo[..n * 2];
            mixer.render(project, bank, first + done as i64, block);
            let written: &[f32] = if channels == 1 {
                for (m, pair) in mono.iter_mut().zip(block.chunks_exact(2)) {
                    *m = (pair[0] + pair[1]) * 0.5;
                }
                &mono[..n]
            } else {
                block
            };
            for &sample in written {
                let level = sample.abs();
                peak = peak.max(level);
                if level > 1.0 {
                    over += 1;
                }
            }
            writer.write(written).map_err(io_err(&tmp))?;
            done += n as u64;
            progress.store((done * 1000 / total) as u32, Relaxed);
        }
        let frames = writer.finish().map_err(io_err(&tmp))?;
        Ok(Some(RenderReport { frames, peak, over }))
    })();
    match result {
        Ok(Some(report)) => {
            fs::rename(&tmp, &spec.path).map_err(io_err(&spec.path))?;
            Ok(Some(report))
        }
        other => {
            let _ = fs::remove_file(&tmp);
            other
        }
    }
}
