//! Звук тренажёра «Радиосистемы» на звуковую карту.
//!
//! На Windows и macOS звук идёт в устройство вывода, выбранное в системе (библиотека cpal, обычный
//! вывод системы), — туда же, куда играла страница тренажёра в браузере. Если устройства нет или
//! оно не открылось, а также на других системах, работает «карта без звука»: она забирает звук в
//! темпе настоящей, так что индикаторы живут и всё проверяется, только ничего не слышно.

use mixpilot_rf::sound::Engine;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Имя «карты без звука» для показа.
pub const NULL_NAME: &str = "без звука";

enum Kind {
    Null,
    #[cfg(any(windows, target_os = "macos"))]
    Cpal {
        device: cpal::Device,
        format: cpal::SampleFormat,
    },
}

/// С чем откроется выход.
pub struct OutputConfig {
    pub rate: u32,
    pub channels: u16,
    pub name: String,
    /// Почему вместо настоящей карты — «карта без звука».
    pub note: Option<String>,
    kind: Kind,
}

/// «Карта без звука» на частоте `rate`.
pub fn silent(rate: u32, note: Option<String>) -> OutputConfig {
    OutputConfig {
        rate: rate.max(1),
        channels: 2,
        name: NULL_NAME.into(),
        note,
        kind: Kind::Null,
    }
}

/// Устройство, выбранное в системе, иначе «карта без звука».
pub fn default_config() -> OutputConfig {
    #[cfg(any(windows, target_os = "macos"))]
    {
        cpal_out::default_config().unwrap_or_else(|why| silent(48_000, Some(why)))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        silent(48_000, None)
    }
}

/// Открытый выход: пока он жив, карта забирает звук у движка.
pub struct Output {
    pub name: String,
    pub rate: u32,
    pub note: Option<String>,
    _inner: Inner,
}

/// Что держит звук, пока выход жив: поток «карты без звука» или поток cpal. Их не читают — они
/// работают, пока не выброшены.
#[allow(dead_code)]
enum Inner {
    Null(NullOutput),
    #[cfg(any(windows, target_os = "macos"))]
    Cpal(cpal::Stream),
}

/// Открыть выход: с этого момента карта просит звук у `engine`.
pub fn start(config: OutputConfig, engine: Engine) -> Result<Output, String> {
    let OutputConfig {
        rate,
        channels,
        name,
        note,
        kind,
    } = config;
    let inner = match kind {
        Kind::Null => Inner::Null(NullOutput::start(rate, engine)?),
        #[cfg(any(windows, target_os = "macos"))]
        Kind::Cpal { device, format } => {
            Inner::Cpal(cpal_out::start(&device, format, rate, channels, &name, engine)?)
        }
    };
    let _ = channels;
    Ok(Output {
        name,
        rate,
        note,
        _inner: inner,
    })
}

/// Карта без звука: поток забирает блоки в темпе настоящей карты.
struct NullOutput {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl NullOutput {
    fn start(rate: u32, mut engine: Engine) -> Result<NullOutput, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        // блок в сотую долю секунды, как у обычной карты
        let block = (rate as usize / 100).max(1);
        let thread = std::thread::Builder::new()
            .name("mixpilot-rf-null-audio".into())
            .spawn(move || {
                let mut buf = vec![0.0f32; block * 2];
                let mut started = Instant::now();
                let mut pulled = 0u64;
                while !flag.load(Relaxed) {
                    engine.render(&mut buf, 2);
                    pulled += block as u64;
                    let deadline =
                        started + Duration::from_nanos(pulled * 1_000_000_000 / rate.max(1) as u64);
                    let now = Instant::now();
                    if now > deadline + Duration::from_millis(500) {
                        // компьютер спал или был занят: пропущенное пачкой не догоняем
                        started = now;
                        pulled = 0;
                    }
                    loop {
                        let now = Instant::now();
                        if now >= deadline || flag.load(Relaxed) {
                            break;
                        }
                        std::thread::park_timeout(deadline - now);
                    }
                }
            })
            .map_err(|e| format!("не запустился поток звука: {e}"))?;
        Ok(NullOutput {
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for NullOutput {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            let _ = thread.join();
        }
    }
}

#[cfg(any(windows, target_os = "macos"))]
mod cpal_out {
    use super::{Kind, OutputConfig};
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{BufferSize, FromSample, OutputCallbackInfo, SampleFormat, SizedSample, StreamConfig};
    use mixpilot_rf::sound::Engine;

    /// Кадров за один проход; блок карты длиннее делится на части.
    const CHUNK: usize = 4096;
    const NO_DEVICE: &str = if cfg!(target_os = "macos") {
        "в macOS не выбрано устройство вывода звука"
    } else {
        "в Windows не выбрано устройство вывода звука"
    };

    pub fn default_config() -> Result<OutputConfig, String> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| NO_DEVICE.to_string())?;
        let name = device
            .description()
            .map(|d| d.name().to_string())
            .unwrap_or_else(|e| format!("<имя не получено: {e}>"));
        let config = device
            .default_output_config()
            .map_err(|e| format!("«{name}»: настройки выхода не получены: {e}"))?;
        Ok(OutputConfig {
            rate: config.sample_rate(),
            channels: config.channels(),
            name,
            note: None,
            kind: Kind::Cpal {
                device,
                format: config.sample_format(),
            },
        })
    }

    pub fn start(
        device: &cpal::Device,
        format: SampleFormat,
        rate: u32,
        channels: u16,
        name: &str,
        engine: Engine,
    ) -> Result<cpal::Stream, String> {
        let config = StreamConfig {
            channels,
            sample_rate: rate,
            buffer_size: BufferSize::Default,
        };
        let built = match format {
            SampleFormat::I16 => build::<i16>(device, config, engine),
            SampleFormat::I24 => build::<cpal::I24>(device, config, engine),
            SampleFormat::I32 => build::<i32>(device, config, engine),
            SampleFormat::F32 => build::<f32>(device, config, engine),
            SampleFormat::F64 => build::<f64>(device, config, engine),
            SampleFormat::U8 => build::<u8>(device, config, engine),
            SampleFormat::U16 => build::<u16>(device, config, engine),
            other => return Err(format!("«{name}»: формат сэмплов {other} окно не умеет")),
        };
        let stream =
            built.map_err(|e| format!("«{name}»: звуковая карта не открылась ({:?}: {e})", e.kind()))?;
        stream
            .play()
            .map_err(|e| format!("«{name}»: звуковая карта не запустилась ({:?}: {e})", e.kind()))?;
        Ok(stream)
    }

    fn build<T>(
        device: &cpal::Device,
        config: StreamConfig,
        mut engine: Engine,
    ) -> Result<cpal::Stream, cpal::Error>
    where
        T: SizedSample + FromSample<f32> + Send + 'static,
    {
        let channels = (config.channels as usize).max(1);
        let mut scratch = vec![0.0f32; CHUNK * channels];
        let data = move |data: &mut [T], _: &OutputCallbackInfo| {
            for part in data.chunks_mut(CHUNK * channels) {
                let buf = &mut scratch[..part.len()];
                engine.render(buf, channels);
                for (sample, &value) in part.iter_mut().zip(buf.iter()) {
                    *sample = T::from_sample(value);
                }
            }
        };
        // провал в звуке или смена устройства: поток жив, играем дальше
        let error = |_: cpal::Error| {};
        device.build_output_stream(config, data, error, None)
    }
}
