//! Выход на звуковую карту.
//!
//! На Windows и macOS звук идёт в устройство вывода, выбранное в системе (через библиотеку cpal,
//! обычный вывод системы). Если устройства нет или оно не открылось, а также на других системах,
//! работает «карта без звука»: она забирает звук в том же темпе, что и настоящая, так что курсор
//! едет и всё проверяется, только ничего не слышно.

use crate::playback::{AudioCallback, Output};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Имя «карты без звука» для показа.
pub const NULL_NAME: &str = "Без звука";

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
    /// Почему вместо настоящей карты выбрана «карта без звука».
    pub note: Option<String>,
    kind: Kind,
}

/// «Карта без звука» на частоте `rate`. `note` — почему не настоящая.
pub fn silent(rate: u32, note: Option<String>) -> OutputConfig {
    OutputConfig {
        rate: rate.max(1),
        channels: 2,
        name: NULL_NAME.into(),
        note,
        kind: Kind::Null,
    }
}

/// Настройки выхода по умолчанию: устройство, выбранное в системе, иначе «карта без звука».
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

/// Открыть выход: с этого момента карта просит звук у `callback`.
pub fn start(config: OutputConfig, callback: AudioCallback) -> Result<Box<dyn Output>, String> {
    match config.kind {
        Kind::Null => Ok(Box::new(NullOutput::start(config.rate, config.note, callback)?)),
        #[cfg(any(windows, target_os = "macos"))]
        Kind::Cpal { device, format } => cpal_out::start(
            device,
            format,
            config.rate,
            config.channels,
            config.name,
            callback,
        ),
    }
}

/// Карта без звука: поток забирает блоки в темпе настоящей карты.
struct NullOutput {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    rate: u32,
    note: Option<String>,
}

impl NullOutput {
    fn start(rate: u32, note: Option<String>, mut callback: AudioCallback) -> Result<NullOutput, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();
        // блок в сотую долю секунды, как у обычной карты
        let block = (rate as usize / 100).max(1);
        let thread = std::thread::Builder::new()
            .name("mixpilot-editor-null-audio".into())
            .spawn(move || {
                let mut buf = vec![0.0f32; block * 2];
                let mut started = Instant::now();
                let mut pulled = 0u64;
                while !stop_flag.load(Relaxed) {
                    callback.fill(&mut buf, 2);
                    pulled += block as u64;
                    let deadline = started + Duration::from_nanos(pulled * 1_000_000_000 / rate as u64);
                    let now = Instant::now();
                    if now > deadline + Duration::from_millis(500) {
                        // компьютер спал или был занят: пропущенное пачкой не догоняем
                        started = now;
                        pulled = 0;
                    }
                    // ждём своего срока; когда карту закрывают, поток будят сразу
                    loop {
                        let now = Instant::now();
                        if now >= deadline || stop_flag.load(Relaxed) {
                            break;
                        }
                        std::thread::park_timeout(deadline - now);
                    }
                }
            })
            .map_err(|e| format!("не запустился поток карты без звука: {e}"))?;
        Ok(NullOutput {
            stop,
            thread: Some(thread),
            rate,
            note,
        })
    }
}

impl Output for NullOutput {
    fn name(&self) -> &str {
        NULL_NAME
    }

    fn rate(&self) -> u32 {
        self.rate
    }

    fn problem(&self) -> Option<String> {
        self.note.clone()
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
    use crate::clock::{frames_nanos, CardClock};
    use crate::playback::{AudioCallback, Output};
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{
        BufferSize, ErrorKind, FromSample, OutputCallbackInfo, SampleFormat, SizedSample, StreamConfig,
    };
    use std::sync::{Arc, Mutex};

    /// Кадров за один проход; блок карты длиннее делится на части.
    const CHUNK: usize = 8192;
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

    struct CpalOutput {
        /// Пока поток жив, карта открыта и просит звук.
        _stream: cpal::Stream,
        name: String,
        rate: u32,
        problem: Arc<Mutex<Option<String>>>,
    }

    impl Output for CpalOutput {
        fn name(&self) -> &str {
            &self.name
        }

        fn rate(&self) -> u32 {
            self.rate
        }

        fn problem(&self) -> Option<String> {
            self.problem.lock().ok().and_then(|p| p.clone())
        }
    }

    pub fn start(
        device: cpal::Device,
        format: SampleFormat,
        rate: u32,
        channels: u16,
        name: String,
        callback: AudioCallback,
    ) -> Result<Box<dyn Output>, String> {
        let config = StreamConfig {
            channels,
            sample_rate: rate,
            buffer_size: BufferSize::Default,
        };
        let problem = Arc::new(Mutex::new(None));
        let p = problem.clone();
        let built = match format {
            SampleFormat::I16 => build::<i16>(&device, config, callback, p),
            SampleFormat::I24 => build::<cpal::I24>(&device, config, callback, p),
            SampleFormat::I32 => build::<i32>(&device, config, callback, p),
            SampleFormat::F32 => build::<f32>(&device, config, callback, p),
            SampleFormat::F64 => build::<f64>(&device, config, callback, p),
            SampleFormat::U8 => build::<u8>(&device, config, callback, p),
            SampleFormat::U16 => build::<u16>(&device, config, callback, p),
            other => return Err(format!("«{name}»: формат сэмплов {other} Studio не умеет")),
        };
        let stream =
            built.map_err(|e| format!("«{name}»: звуковая карта не открылась ({:?}: {e})", e.kind()))?;
        stream
            .play()
            .map_err(|e| format!("«{name}»: звуковая карта не запустилась ({:?}: {e})", e.kind()))?;
        Ok(Box::new(CpalOutput {
            _stream: stream,
            name,
            rate,
            problem,
        }))
    }

    fn build<T>(
        device: &cpal::Device,
        config: StreamConfig,
        mut callback: AudioCallback,
        problem: Arc<Mutex<Option<String>>>,
    ) -> Result<cpal::Stream, cpal::Error>
    where
        T: SizedSample + FromSample<f32> + Send + 'static,
    {
        let clock = Arc::new(CardClock::new());
        let card_clock = clock.clone();
        let rate = config.sample_rate;
        let channels = (config.channels as usize).max(1);
        let mut scratch = vec![0.0f32; CHUNK * channels];
        let data = move |data: &mut [T], info: &OutputCallbackInfo| {
            let time = info.timestamp();
            let mut heard_at = card_clock.heard_at(
                time.callback.as_nanos(),
                time.playback.as_nanos(),
                frames_nanos((data.len() / channels) as u64, rate),
            );
            for part in data.chunks_mut(CHUNK * channels) {
                let buf = &mut scratch[..part.len()];
                callback.fill_heard_at(buf, channels, heard_at);
                heard_at += frames_nanos((part.len() / channels) as u64, rate);
                for (sample, &value) in part.iter_mut().zip(buf.iter()) {
                    *sample = T::from_sample(value);
                }
            }
        };
        let error = move |error: cpal::Error| match error.kind() {
            // провал в звуке, отказ в приоритете или смена маршрута: поток жив, играем дальше
            ErrorKind::Xrun | ErrorKind::RealtimeDenied | ErrorKind::DeviceChanged => {}
            kind => {
                if let Ok(mut slot) = problem.lock() {
                    *slot = Some(format!("{kind:?}: {error}"));
                }
            }
        };
        let stream = device.build_output_stream(config, data, error, None)?;
        clock.set(stream.now().as_nanos());
        Ok(stream)
    }
}
