//! Настоящие звуковые карты Windows через библиотеку cpal: ASIO (сборка с ключом `asio`) и WASAPI.
//!
//! Звуковой обработчик только просит у ядра очередной блок и переводит его в формат драйвера.
//! В нём нет ожиданий, выделения памяти и обращений к диску.

use crate::device::{AudioStats, Clock, Device, DeviceEntry, DeviceLost, OpenError, OpenInfo, Opened};
use crate::mixdown::Source;
use crate::protocol::OpenRequest;
use crate::Msg;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, ErrorKind, FromSample, OutputCallbackInfo, SampleFormat, SizedSample, StreamConfig};
use mixpilot_console::Console;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::Sender;
use std::sync::Arc;

/// Столько кадров сводится за один проход; блок драйвера длиннее делится на части.
const CHUNK: usize = 4096;

struct CpalDevice {
    /// Пока поток жив, драйвер открыт и просит звук.
    _stream: cpal::Stream,
}

impl Device for CpalDevice {}

fn host(name: &str) -> Result<cpal::Host, OpenError> {
    if name == "asio" {
        #[cfg(feature = "asio")]
        {
            return cpal::host_from_id(cpal::HostId::Asio)
                .map_err(|e| OpenError::new("no-host", format!("хост ASIO не открылся: {e}")));
        }
        #[cfg(not(feature = "asio"))]
        {
            return Err(OpenError::new(
                "no-host",
                "эта сборка плеера без ASIO (собрана без SDK Steinberg); есть wasapi и null",
            ));
        }
    }
    Ok(cpal::default_host())
}

fn device_name(device: &cpal::Device) -> String {
    device
        .description()
        .map(|d| d.name().to_string())
        .unwrap_or_else(|e| format!("<имя не получено: {e}>"))
}

/// Перечислить выходы всех хостов. Драйверы ASIO при этом ненадолго загружаются по очереди,
/// поэтому вызывать это можно только пока своя карта закрыта.
pub fn list(devices: &mut Vec<DeviceEntry>, problems: &mut Vec<String>) {
    let mut hosts: Vec<&'static str> = vec!["wasapi"];
    if cfg!(feature = "asio") {
        hosts.insert(0, "asio");
    }
    for host_name in hosts {
        let host = match host(host_name) {
            Ok(host) => host,
            Err(e) => {
                problems.push(format!("{host_name}: {}", e.message));
                continue;
            }
        };
        let outputs = match host.output_devices() {
            Ok(outputs) => outputs,
            Err(e) => {
                problems.push(format!("{host_name}: не удалось перечислить устройства: {e}"));
                continue;
            }
        };
        for device in outputs {
            let name = device_name(&device);
            match device.default_output_config() {
                Ok(config) => devices.push(DeviceEntry {
                    host: host_name,
                    name,
                    outs: config.channels() as usize,
                    rate: config.sample_rate(),
                    format: config.sample_format().to_string(),
                }),
                Err(e) => problems.push(format!(
                    "{host_name}: «{name}»: настройки выхода не получены: {e}"
                )),
            }
        }
    }
}

pub fn open(
    req: &OpenRequest,
    clock: Clock,
    events: &Sender<Msg>,
    serial: u64,
    console: Option<Console>,
) -> Result<Opened, OpenError> {
    let host = host(&req.host)?;
    let wanted = req.device.as_deref().unwrap_or("").trim().to_lowercase();

    // Перебор останавливается на первой подходящей карте: драйверы ASIO, которые стоят в списке
    // после неё, не загружаются.
    let mut seen = Vec::new();
    let mut chosen = None;
    if wanted.is_empty() && req.host != "asio" {
        chosen = host.default_output_device().map(|d| (device_name(&d), d));
    }
    if chosen.is_none() {
        let outputs = host
            .output_devices()
            .map_err(|e| OpenError::new("device", format!("не удалось перечислить звуковые карты: {e}")))?;
        for device in outputs {
            let name = device_name(&device);
            if name.to_lowercase().contains(&wanted) {
                chosen = Some((name, device));
                break;
            }
            seen.push(name);
        }
    }
    let Some((name, device)) = chosen else {
        return Err(OpenError {
            code: "not-found",
            message: format!(
                "звуковая карта «{}» не найдена: пульт выключен, не подключён кабелем USB или драйвер занят другой программой",
                req.device.as_deref().unwrap_or("")
            ),
            devices: seen,
        });
    };

    let default = device
        .default_output_config()
        .map_err(|e| open_error(&name, "настройки выхода не получены", &e))?;
    let format = default.sample_format();
    let device_outs = default.channels() as usize;
    let with_console = console.is_some();
    // Пульт отдаёт стерео. WASAPI в общем режиме сам сводит его в формат системы (каналы и
    // частоту: cpal открывает поток с AUTOCONVERTPCM), ASIO — только в свои выходы.
    let channels = match (with_console, req.host.as_str()) {
        (true, "wasapi") => 2,
        (true, _) => device_outs.min(2),
        (false, _) => device_outs.min(req.outs),
    };
    let config = StreamConfig {
        channels: channels as u16,
        sample_rate: req.rate,
        buffer_size: req.buffer.map(BufferSize::Fixed).unwrap_or(BufferSize::Default),
    };

    let (source, controller, outs) = crate::device::source(req.rate, channels, console);
    let stats = Arc::new(AudioStats::default());
    let (s, e) = (stats.clone(), (events.clone(), serial));
    let built = match format {
        SampleFormat::I16 => build::<i16>(&device, config, source, clock, s, e),
        SampleFormat::I24 => build::<cpal::I24>(&device, config, source, clock, s, e),
        SampleFormat::I32 => build::<i32>(&device, config, source, clock, s, e),
        SampleFormat::F32 => build::<f32>(&device, config, source, clock, s, e),
        SampleFormat::F64 => build::<f64>(&device, config, source, clock, s, e),
        SampleFormat::U8 => build::<u8>(&device, config, source, clock, s, e),
        SampleFormat::U16 => build::<u16>(&device, config, source, clock, s, e),
        other => {
            return Err(OpenError::new(
                "config",
                format!("«{name}»: формат сэмплов {other} плеер не умеет"),
            ))
        }
    };
    let stream = built.map_err(|e| open_error(&name, "поток не открылся", &e))?;
    stream
        .play()
        .map_err(|e| open_error(&name, "поток не запустился", &e))?;
    let buffer = stream.buffer_size().ok().or(req.buffer);

    let info = OpenInfo {
        host: req.host.clone(),
        device: name,
        outs,
        device_outs,
        rate: req.rate,
        buffer,
        format: format.to_string(),
        manual: false,
        console: with_console,
    };
    Ok(Opened {
        device: Box::new(CpalDevice { _stream: stream }),
        controller,
        info,
        stats,
    })
}

fn open_error(name: &str, what: &str, error: &cpal::Error) -> OpenError {
    let (code, hint) = match error.kind() {
        ErrorKind::DeviceBusy => ("busy", ": драйвер занят другой программой (закрой REAPER)"),
        ErrorKind::DeviceNotAvailable => ("not-found", ": устройство отключено"),
        ErrorKind::UnsupportedConfig => (
            "config",
            ": драйвер не принимает такие частоту, число выходов или буфер",
        ),
        ErrorKind::PermissionDenied => ("device", ": Windows не даёт доступ к устройству"),
        _ => ("device", ""),
    };
    OpenError::new(
        code,
        format!("«{name}»: {what}{hint} ({:?}: {error})", error.kind()),
    )
}

fn build<T>(
    device: &cpal::Device,
    config: StreamConfig,
    mut source: Source,
    clock: Clock,
    stats: Arc<AudioStats>,
    (events, serial): (Sender<Msg>, u64),
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample + FromSample<f32> + Send + 'static,
{
    let channels = (config.channels as usize).max(1);
    let outs = source.outs().min(channels);
    let rate = config.sample_rate.max(1) as u64;
    let mut scratch = vec![0.0f32; CHUNK * source.outs()];
    let mut last_ns = None;
    let data_stats = stats.clone();

    let data = move |data: &mut [T], info: &OutputCallbackInfo| {
        let now_ns = clock.now_ns();
        let timestamp = info.timestamp();
        let delay_ns = timestamp
            .playback
            .saturating_duration_since(timestamp.callback)
            .as_nanos() as u64;
        let frames = data.len() / channels;
        let block_ns = frames as u64 * 1_000_000_000 / rate;
        data_stats.mark(&mut last_ns, now_ns, frames, block_ns * 2 + 2_000_000);
        data_stats.latency_us.store(delay_ns / 1000, Relaxed);

        let mut playback_ns = now_ns + delay_ns;
        let source_outs = source.outs();
        for part in data.chunks_mut(CHUNK * channels) {
            let part_frames = part.len() / channels;
            let mixed = &mut scratch[..part_frames * source_outs];
            source.render(mixed, playback_ns);
            for (frame, from) in part
                .chunks_exact_mut(channels)
                .zip(mixed.chunks_exact(source_outs))
            {
                for (sample, &value) in frame.iter_mut().zip(&from[..outs]) {
                    *sample = T::from_sample(value);
                }
                for sample in &mut frame[outs..] {
                    *sample = T::EQUILIBRIUM;
                }
            }
            playback_ns += part_frames as u64 * 1_000_000_000 / rate;
        }
    };

    let error = move |error: cpal::Error| match error.kind() {
        // провал в звуке: поток жив, только считаем
        ErrorKind::Xrun => {
            stats.xruns.fetch_add(1, Relaxed);
        }
        // Windows не дала потоку приоритет реального времени или переключила маршрут: играем дальше
        ErrorKind::RealtimeDenied | ErrorKind::DeviceChanged => {}
        kind => {
            let code = match kind {
                ErrorKind::DeviceNotAvailable => "unplugged",
                ErrorKind::StreamInvalidated => "reset",
                _ => "device",
            };
            let message = format!("{kind:?}: {error}");
            let _ = events.send(Msg::Device(DeviceLost {
                serial,
                code,
                message,
            }));
        }
    };

    device.build_output_stream(config, data, error, None)
}
