//! Настоящие звуковые карты Windows через библиотеку cpal: ASIO (сборка с ключом `asio`) и WASAPI.
//!
//! Звуковой обработчик только просит у ядра очередной блок и переводит его в формат драйвера.
//! В нём нет ожиданий, выделения памяти и обращений к диску.
//!
//! Поток WASAPI заводит сама cpal, с обычным приоритетом. Поэтому при первом запросе звука
//! обработчик просит для своего потока приоритет звука у планировщика мультимедиа Windows
//! (MMCSS, задача «Pro Audio»), как звуковой поток браузера. Поток ASIO принадлежит драйверу,
//! его не трогаем.
//!
//! Карта WASAPI «по умолчанию» (имя карты не задано) — это та карта, которую Windows выбрала по
//! умолчанию в момент открытия, конкретное устройство. Устройство cpal «по умолчанию», которое
//! само идёт за выбором Windows, не берём: его поток подписывается на уведомления Windows о
//! картах и открывается через ActivateAudioInterfaceAsync, и после того как карту выдернули
//! (6.12.2026, MixPilot 0.10.1) все следующие открытия в том же процессе падали с
//! RPC_E_CHANGED_MODE («Изменение режима для потока после его установки невозможно»), так что
//! звук не возвращался до перезапуска. За сменой карты по умолчанию следит сам плеер: раз в
//! секунду спрашивает Windows, какая карта сейчас по умолчанию (`CpalDevice::check`), и, если
//! другая, сообщает о потере карты — приложение открывает её заново, уже новую.

use crate::device::{
    AudioStats, Clock, Device, DeviceEntry, DeviceLost, OpenError, OpenInfo, Opened, ThreadPriority,
};
use crate::mixdown::Source;
use crate::protocol::OpenRequest;
use crate::Msg;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    BufferSize, DeviceId, ErrorKind, FromSample, OutputCallbackInfo, SampleFormat, SizedSample, StreamConfig,
};
use mixpilot_console::Console;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Столько кадров сводится за один проход; блок драйвера длиннее делится на части.
const CHUNK: usize = 4096;
/// Так часто плеер спрашивает Windows, какая карта сейчас по умолчанию.
const DEFAULT_CHECK_EVERY: Duration = Duration::from_secs(1);

struct CpalDevice {
    /// Пока поток жив, драйвер открыт и просит звук.
    _stream: cpal::Stream,
    /// Карта открыта как карта по умолчанию: за выбором Windows следим сами.
    follow: Option<FollowDefault>,
}

/// Какая карта была по умолчанию, когда её открыли, и когда об этом спрашивали в последний раз.
struct FollowDefault {
    id: DeviceId,
    checked: Instant,
}

impl Device for CpalDevice {
    fn check(&mut self) -> Option<(&'static str, String)> {
        let follow = self.follow.as_mut()?;
        if follow.checked.elapsed() < DEFAULT_CHECK_EVERY {
            return None;
        }
        follow.checked = Instant::now();
        let now = cpal::default_host().default_output_device();
        match now.as_ref().map(|d| d.id()) {
            Some(Ok(id)) if id == follow.id => None,
            // имя не прочиталось — ещё не повод бросать карту, которая играет
            Some(Err(_)) => None,
            Some(Ok(_)) => {
                let name = now.as_ref().map(device_name).unwrap_or_default();
                Some((
                    "default-changed",
                    format!("Windows выбрала по умолчанию другую карту: «{name}»"),
                ))
            }
            None => Some((
                "unplugged",
                "у Windows не осталось ни одной карты для звука: карту выдернули или выключили".into(),
            )),
        }
    }
}

/// Карта, которую Windows сейчас выбрала по умолчанию, — как конкретное устройство (см. начало
/// файла), и её номер у Windows.
fn default_endpoint(host: &cpal::Host) -> Option<(cpal::Device, DeviceId)> {
    let id = host.default_output_device()?.id().ok()?;
    let device = host.device_by_id(&id)?;
    Some((device, id))
}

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
    let mut follow = None;
    if wanted.is_empty() && req.host != "asio" {
        if let Some((device, id)) = default_endpoint(&host) {
            chosen = Some((device_name(&device), device));
            follow = Some(FollowDefault {
                id,
                checked: Instant::now(),
            });
        }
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
    let b = Boost::new(req.host == "wasapi");
    let built = match format {
        SampleFormat::I16 => build::<i16>(&device, config, source, clock, s, e, b),
        SampleFormat::I24 => build::<cpal::I24>(&device, config, source, clock, s, e, b),
        SampleFormat::I32 => build::<i32>(&device, config, source, clock, s, e, b),
        SampleFormat::F32 => build::<f32>(&device, config, source, clock, s, e, b),
        SampleFormat::F64 => build::<f64>(&device, config, source, clock, s, e, b),
        SampleFormat::U8 => build::<u8>(&device, config, source, clock, s, e, b),
        SampleFormat::U16 => build::<u16>(&device, config, source, clock, s, e, b),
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
        device: Box::new(CpalDevice {
            _stream: stream,
            follow,
        }),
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
    mut boost: Boost,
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
        boost.ensure(&data_stats);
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
        data_stats.rendered(clock.now_ns().saturating_sub(now_ns), block_ns);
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

/// Приоритет звука для потока, в котором зовут обработчик: просим один раз, при первом запросе
/// звука. Регистрацию в MMCSS Windows снимает, когда поток кончается: cpal уничтожает обработчик
/// (а с ним и `Boost`) в том же потоке.
struct Boost {
    wanted: bool,
    _mmcss: Option<Mmcss>,
}

impl Boost {
    fn new(wanted: bool) -> Boost {
        Boost { wanted, _mmcss: None }
    }

    fn ensure(&mut self, stats: &AudioStats) {
        if !self.wanted {
            return;
        }
        self.wanted = false;
        let (mmcss, priority) = boost_current_thread();
        self._mmcss = mmcss;
        stats.thread.store(priority as u8, Relaxed);
    }
}

/// Поток зарегистрирован в MMCSS; при уничтожении регистрация снимается.
struct Mmcss(windows_sys::Win32::Foundation::HANDLE);

// SAFETY: ручка MMCSS — просто номер регистрации. Её получают и отдают обратно в звуковом потоке
// (см. `Boost`), а `Send` нужен только потому, что cpal переносит обработчик в этот поток.
unsafe impl Send for Mmcss {}

impl Drop for Mmcss {
    fn drop(&mut self) {
        // SAFETY: ручку вернул AvSetMmThreadCharacteristicsW, и отдаём её ровно один раз.
        unsafe {
            windows_sys::Win32::System::Threading::AvRevertMmThreadCharacteristics(self.0);
        }
    }
}

/// Попросить приоритет звука для текущего потока: задача MMCSS «Pro Audio» (её же берёт
/// звуковой поток браузера), а если MMCSS откажет — TIME_CRITICAL.
fn boost_current_thread() -> (Option<Mmcss>, ThreadPriority) {
    use windows_sys::Win32::System::Threading::{
        AvSetMmThreadCharacteristicsW, AvSetMmThreadPriority, GetCurrentThread, SetThreadPriority,
        AVRT_PRIORITY_HIGH, THREAD_PRIORITY_TIME_CRITICAL,
    };
    let mut task_index = 0u32;
    // SAFETY: имя задачи — строка с нулём в конце, task_index — локальная переменная.
    let handle = unsafe { AvSetMmThreadCharacteristicsW(windows_sys::w!("Pro Audio"), &mut task_index) };
    if !handle.is_null() {
        // SAFETY: ручка только что получена и ещё не отдана.
        unsafe { AvSetMmThreadPriority(handle, AVRT_PRIORITY_HIGH) };
        return (Some(Mmcss(handle)), ThreadPriority::ProAudio);
    }
    // SAFETY: GetCurrentThread — псевдоручка текущего потока, закрывать её не нужно.
    if unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) } != 0 {
        return (None, ThreadPriority::TimeCritical);
    }
    (None, ThreadPriority::Normal)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_thread_gets_a_priority() {
        let got = std::thread::spawn(|| {
            let stats = AudioStats::default();
            let mut boost = Boost::new(true);
            boost.ensure(&stats);
            let first = stats.thread.load(Relaxed);
            // второй запрос звука ничего не меняет
            stats.thread.store(0, Relaxed);
            boost.ensure(&stats);
            (first, stats.thread.load(Relaxed))
        })
        .join()
        .unwrap();
        let first = ThreadPriority::from_u8(got.0);
        assert!(
            matches!(first, ThreadPriority::ProAudio | ThreadPriority::TimeCritical),
            "{first:?}"
        );
        assert_eq!(got.1, 0);

        let stats = AudioStats::default();
        Boost::new(false).ensure(&stats);
        assert_eq!(stats.thread.load(Relaxed), 0, "поток ASIO не трогаем");
    }
}
