//! Звуковые карты, в которые плеер умеет играть.
//!
//! - `asio`, `wasapi` — настоящие драйверы Windows через библиотеку cpal (см. `cpal_backend`);
//! - `coreaudio` — звук macOS (см. `coreaudio`);
//! - `null` — карта без звука. С часами она ведёт себя как настоящая (для разработки и проверки
//!   приложения без пульта), а в ручном режиме считает звук только по команде `render` и
//!   сообщает уровни по выходам: так тесты проверяют плеер целиком, до сэмпла.

use crate::mixdown::{Mixdown, Source};
use crate::protocol::OpenRequest;
use crate::Msg;
use mixpilot_console::{Console, CHANNELS};
use mixpilot_engine::wav::WavWriter;
use mixpilot_engine::{new_engine, Controller};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering::Relaxed};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Самая длинная команда `render`: час звука на 48 кГц.
const MAX_RENDER_FRAMES: u64 = 48_000 * 3600;

/// Общие часы плеера: звуковой поток отмечает по ним, когда блок прозвучит, управляющий поток
/// по ним же считает, какая позиция слышна сейчас.
#[derive(Debug, Clone, Copy)]
pub struct Clock(Instant);

impl Clock {
    pub fn new() -> Clock {
        Clock(Instant::now())
    }

    pub fn now_ns(&self) -> u64 {
        self.0.elapsed().as_nanos() as u64
    }
}

/// Что звуковой поток рассказывает о себе. Только атомарные счётчики.
#[derive(Debug, Default)]
pub struct AudioStats {
    /// Сколько раз драйвер просил звук.
    pub callbacks: AtomicU64,
    /// Сколько раз драйвер пришёл за звуком заметно позже срока.
    pub late: AtomicU64,
    /// Сколько раз драйвер сам сообщил о провале (xrun).
    pub xruns: AtomicU64,
    /// Самый длинный промежуток между запросами с прошлого чтения, микросекунды.
    pub max_gap_us: AtomicU64,
    /// Размер последнего блока, кадры.
    pub block: AtomicU32,
    /// Задержка от запроса до выхода звуковой карты, микросекунды.
    pub latency_us: AtomicU64,
    /// Самый долгий расчёт одного блока с прошлого чтения, микросекунды.
    pub render_max_us: AtomicU64,
    /// Сколько блоков считалось дольше трёх четвертей своей длины: процессор не успевает,
    /// и при малейшей помехе драйвер останется без звука.
    pub slow: AtomicU64,
    /// Какой приоритет звуковой поток получил у Windows (`ThreadPriority`).
    pub thread: AtomicU8,
}

/// Приоритет звукового потока. Поток WASAPI создаёт библиотека cpal с обычным приоритетом, и
/// тогда браузер с видео, сервер и любая фоновая работа отнимают у него время: блок не готов к
/// сроку — в колонках щелчок. Поэтому поток просит у Windows приоритет звука, как браузер.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ThreadPriority {
    /// Поток не наш (драйвер ASIO, карта без звука) или звук ещё ни разу не просили.
    Unknown = 0,
    /// Планировщик мультимедиа Windows (MMCSS), задача «Pro Audio» — как у звукового потока
    /// браузера.
    ProAudio = 1,
    /// MMCSS отказал: самый высокий обычный приоритет потока (TIME_CRITICAL).
    TimeCritical = 2,
    /// Windows не дала ни того ни другого: поток с обычным приоритетом.
    Normal = 3,
    /// Звуковой поток macOS: реальное время, его даёт сама система.
    Realtime = 4,
}

impl ThreadPriority {
    pub fn from_u8(v: u8) -> ThreadPriority {
        match v {
            1 => ThreadPriority::ProAudio,
            2 => ThreadPriority::TimeCritical,
            3 => ThreadPriority::Normal,
            4 => ThreadPriority::Realtime,
            _ => ThreadPriority::Unknown,
        }
    }

    /// Имя в протоколе; `None` — сообщать нечего.
    pub fn name(self) -> Option<&'static str> {
        match self {
            ThreadPriority::Unknown => None,
            ThreadPriority::ProAudio => Some("pro-audio"),
            ThreadPriority::TimeCritical => Some("time-critical"),
            ThreadPriority::Normal => Some("normal"),
            ThreadPriority::Realtime => Some("realtime"),
        }
    }
}

impl AudioStats {
    /// Отметить запрос блока. `gap_limit_ns` — промежуток, после которого запрос считается
    /// опоздавшим.
    pub fn mark(&self, last_ns: &mut Option<u64>, now_ns: u64, frames: usize, gap_limit_ns: u64) {
        self.callbacks.fetch_add(1, Relaxed);
        self.block.store(frames as u32, Relaxed);
        if let Some(prev) = *last_ns {
            let gap = now_ns.saturating_sub(prev);
            self.max_gap_us.fetch_max(gap / 1000, Relaxed);
            if gap > gap_limit_ns {
                self.late.fetch_add(1, Relaxed);
            }
        }
        *last_ns = Some(now_ns);
    }

    /// Отметить, сколько считался блок длиной `block_ns`.
    pub fn rendered(&self, spent_ns: u64, block_ns: u64) {
        self.render_max_us.fetch_max(spent_ns / 1000, Relaxed);
        if spent_ns.saturating_mul(4) > block_ns.saturating_mul(3) {
            self.slow.fetch_add(1, Relaxed);
        }
    }
}

#[cfg(test)]
mod stats_tests {
    use super::*;

    #[test]
    fn long_render_counts_as_slow() {
        let stats = AudioStats::default();
        // блок 10 мс: 7 мс — в срок, 8 мс — дольше трёх четвертей
        stats.rendered(7_000_000, 10_000_000);
        assert_eq!(stats.slow.load(Relaxed), 0);
        stats.rendered(8_000_000, 10_000_000);
        stats.rendered(2_000_000, 10_000_000);
        assert_eq!(stats.slow.load(Relaxed), 1);
        assert_eq!(stats.render_max_us.load(Relaxed), 8_000);
    }

    #[test]
    fn priority_names() {
        for p in [
            ThreadPriority::Unknown,
            ThreadPriority::ProAudio,
            ThreadPriority::TimeCritical,
            ThreadPriority::Normal,
            ThreadPriority::Realtime,
        ] {
            assert_eq!(ThreadPriority::from_u8(p as u8), p);
        }
        assert_eq!(ThreadPriority::ProAudio.name(), Some("pro-audio"));
        assert_eq!(ThreadPriority::Unknown.name(), None);
    }
}

/// С чем в итоге открылась звуковая карта.
#[derive(Debug, Clone)]
pub struct OpenInfo {
    pub host: String,
    pub device: String,
    /// Выходов, в которые играет плеер; с пультом — каналов пульта.
    pub outs: usize,
    /// Выходов у самой карты.
    pub device_outs: usize,
    pub rate: u32,
    pub buffer: Option<u32>,
    pub format: String,
    pub manual: bool,
    /// Дорожки идут на каналы пульта, в карту — его стерео-мастер (домашний режим).
    pub console: bool,
}

/// Звуковая карта перестала работать: её нужно открывать заново.
#[derive(Debug)]
pub struct DeviceLost {
    /// Номер открытия карты, к которому относится сообщение.
    pub serial: u64,
    pub code: &'static str,
    pub message: String,
}

pub struct RenderReport {
    pub frames: u64,
    /// Наибольший по модулю сэмпл в каждом выходе.
    pub peak: Vec<f32>,
    /// Среднеквадратичный уровень в каждом выходе.
    pub rms: Vec<f64>,
}

pub trait Device {
    /// Посчитать `frames` кадров (только ручной режим карты без звука).
    fn render(&mut self, _frames: u64) -> Result<RenderReport, String> {
        Err("команда render работает только с картой null в ручном режиме (manual)".into())
    }

    /// Закрыть карту. Текст — что при этом пошло не так.
    fn close(self: Box<Self>) -> Option<String> {
        None
    }

    /// Зовётся на каждом тике управляющего потока: не пора ли закрыть карту и открыть другую.
    /// `Some((код, текст))` — пора (код и текст уходят в событие `device` `lost`).
    fn check(&mut self) -> Option<(&'static str, String)> {
        None
    }
}

pub struct Opened {
    pub device: Box<dyn Device>,
    pub controller: Controller,
    pub info: OpenInfo,
    pub stats: Arc<AudioStats>,
}

#[derive(Debug)]
pub struct OpenError {
    pub code: &'static str,
    pub message: String,
    /// Какие карты есть (когда не нашлась нужная).
    pub devices: Vec<String>,
}

impl OpenError {
    pub fn new(code: &'static str, message: impl Into<String>) -> OpenError {
        OpenError {
            code,
            message: message.into(),
            devices: Vec::new(),
        }
    }
}

/// Строка списка звуковых карт.
#[derive(Debug)]
pub struct DeviceEntry {
    pub host: &'static str,
    pub name: String,
    pub outs: usize,
    pub rate: u32,
    pub format: String,
}

/// Хосты этой сборки.
pub fn hosts() -> Vec<&'static str> {
    let mut list = Vec::new();
    if cfg!(all(windows, feature = "asio")) {
        list.push("asio");
    }
    if cfg!(windows) {
        list.push("wasapi");
    }
    if cfg!(target_os = "macos") {
        list.push("coreaudio");
    }
    list.push("null");
    list
}

/// Перечислить звуковые карты. Вторая часть — что не удалось узнать.
pub fn list() -> (Vec<DeviceEntry>, Vec<String>) {
    #[allow(unused_mut)]
    let (mut devices, mut problems) = (Vec::new(), Vec::new());
    #[cfg(windows)]
    crate::cpal_backend::list(&mut devices, &mut problems);
    #[cfg(target_os = "macos")]
    crate::coreaudio::list(&mut devices, &mut problems);
    devices.push(DeviceEntry {
        host: "null",
        name: NULL_NAME.into(),
        outs: 64,
        rate: 48_000,
        format: "f32".into(),
    });
    (devices, problems)
}

/// Звуковое ядро для карты: дорожки прямо в выходы или, если дан пульт, через него в стерео.
/// Второе число — сколько выходов у ядра (с пультом — каналов пульта).
pub fn source(rate: u32, outs: usize, console: Option<Console>) -> (Source, Controller, usize) {
    match console {
        Some(console) => {
            let (engine, controller) = new_engine(rate, CHANNELS);
            (
                Source::Console(Box::new(Mixdown::new(engine, console))),
                controller,
                CHANNELS,
            )
        }
        None => {
            let (engine, controller) = new_engine(rate, outs);
            (Source::Direct(Box::new(engine)), controller, outs)
        }
    }
}

/// Открыть карту. `console` — пульт домашнего режима (тогда `req.outs` не важен: дорожки идут
/// на его 24 канала, а в карту уходит стерео).
pub fn open(
    req: &OpenRequest,
    clock: Clock,
    events: &Sender<Msg>,
    serial: u64,
    console: Option<Console>,
) -> Result<Opened, OpenError> {
    if console.is_none() && (req.outs == 0 || req.outs > 64) {
        return Err(OpenError::new(
            "bad-request",
            format!("выходов должно быть от 1 до 64, а не {}", req.outs),
        ));
    }
    if !(8_000..=192_000).contains(&req.rate) {
        return Err(OpenError::new(
            "bad-request",
            format!("частота {} Гц не годится", req.rate),
        ));
    }
    match req.host.as_str() {
        "null" => open_null(req, clock, console),
        #[cfg(windows)]
        "asio" | "wasapi" => crate::cpal_backend::open(req, clock, events, serial, console),
        #[cfg(target_os = "macos")]
        crate::coreaudio::HOST => crate::coreaudio::open(req, clock, console),
        other => {
            let _ = (events, serial, console);
            Err(OpenError::new(
                "no-host",
                format!(
                    "в этой сборке нет звукового хоста «{other}»; есть: {}",
                    hosts().join(", ")
                ),
            ))
        }
    }
}

const NULL_NAME: &str = "Без звука";

fn open_null(req: &OpenRequest, clock: Clock, console: Option<Console>) -> Result<Opened, OpenError> {
    let with_console = console.is_some();
    let (source, controller, outs) = source(req.rate, req.outs, console);
    let device_outs = source.outs();
    let stats = Arc::new(AudioStats::default());
    let block = req
        .buffer
        .unwrap_or(if req.manual { 512 } else { 480 })
        .clamp(1, 16_384) as usize;
    let info = OpenInfo {
        host: "null".into(),
        device: NULL_NAME.into(),
        outs,
        device_outs,
        rate: req.rate,
        buffer: Some(block as u32),
        format: "f32".into(),
        manual: req.manual,
        console: with_console,
    };
    let device: Box<dyn Device> = if req.manual {
        let record = match &req.record {
            Some(path) => Some(
                WavWriter::create(path, req.rate, device_outs as u16).map_err(|e| {
                    OpenError::new(
                        "record",
                        format!("не удалось создать файл записи {}: {e}", path.display()),
                    )
                })?,
            ),
            None => None,
        };
        Box::new(ManualDevice {
            source,
            buf: vec![0.0; block * device_outs],
            block,
            rate: req.rate,
            rendered: 0,
            record,
            record_error: None,
            stats: stats.clone(),
        })
    } else {
        if req.record.is_some() {
            return Err(OpenError::new(
                "bad-request",
                "запись (record) работает только в ручном режиме (manual)",
            ));
        }
        Box::new(TimerDevice::start(source, block, req.rate, clock, stats.clone())?)
    };
    Ok(Opened {
        device,
        controller,
        info,
        stats,
    })
}

/// Карта без звука и без часов: звук считается, когда попросят.
struct ManualDevice {
    source: Source,
    buf: Vec<f32>,
    block: usize,
    rate: u32,
    rendered: u64,
    record: Option<WavWriter>,
    record_error: Option<String>,
    stats: Arc<AudioStats>,
}

impl Device for ManualDevice {
    fn render(&mut self, frames: u64) -> Result<RenderReport, String> {
        if frames > MAX_RENDER_FRAMES {
            return Err(format!(
                "за один раз считается не больше {MAX_RENDER_FRAMES} кадров"
            ));
        }
        let outs = self.source.outs();
        let mut peak = vec![0.0f32; outs];
        let mut squares = vec![0.0f64; outs];
        let mut left = frames;
        loop {
            // пустой блок тоже нужен: с ним ядро принимает команды, не двигаясь с места
            let n = left.min(self.block as u64) as usize;
            let virtual_ns = (self.rendered as u128 * 1_000_000_000 / self.rate as u128) as u64;
            let buf = &mut self.buf[..n * outs];
            self.source.render(buf, virtual_ns);
            for frame in buf.chunks_exact(outs) {
                for (out, &sample) in frame.iter().enumerate() {
                    peak[out] = peak[out].max(sample.abs());
                    squares[out] += sample as f64 * sample as f64;
                }
            }
            if n > 0 {
                self.stats.callbacks.fetch_add(1, Relaxed);
                self.stats.block.store(n as u32, Relaxed);
                if let Some(writer) = &mut self.record {
                    if let Err(e) = writer.write(buf) {
                        self.record_error = Some(format!("запись в файл оборвалась: {e}"));
                        self.record = None;
                    }
                }
            }
            self.rendered += n as u64;
            left -= n as u64;
            if left == 0 {
                break;
            }
        }
        if let Some(error) = self.record_error.take() {
            return Err(error);
        }
        let rms = squares
            .iter()
            .map(|s| {
                if frames > 0 {
                    (s / frames as f64).sqrt()
                } else {
                    0.0
                }
            })
            .collect();
        Ok(RenderReport { frames, peak, rms })
    }

    fn close(self: Box<Self>) -> Option<String> {
        let this = *self;
        match this.record {
            Some(writer) => writer
                .finish()
                .err()
                .map(|e| format!("файл записи не дописан: {e}")),
            None => None,
        }
    }
}

/// Карта без звука с часами: поток забирает блоки в том же темпе, что и драйвер.
struct TimerDevice {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl TimerDevice {
    fn start(
        mut source: Source,
        block: usize,
        rate: u32,
        clock: Clock,
        stats: Arc<AudioStats>,
    ) -> Result<TimerDevice, OpenError> {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();
        let block_ns = block as u64 * 1_000_000_000 / rate as u64;
        let thread = std::thread::Builder::new()
            .name("mixpilot-null-audio".into())
            .spawn(move || {
                let mut buf = vec![0.0f32; block * source.outs()];
                let mut started = Instant::now();
                let mut rendered = 0u64;
                let mut last_ns = None;
                while !stop_flag.load(Relaxed) {
                    let now_ns = clock.now_ns();
                    stats.mark(&mut last_ns, now_ns, block, block_ns * 3 + 20_000_000);
                    // задержки нет: блок «звучит» сразу
                    source.render(&mut buf, now_ns);
                    stats.rendered(clock.now_ns().saturating_sub(now_ns), block_ns);
                    rendered += block as u64;
                    let deadline = started + Duration::from_nanos(rendered * 1_000_000_000 / rate as u64);
                    let now = Instant::now();
                    if deadline > now {
                        std::thread::sleep(deadline - now);
                    } else if now - deadline > Duration::from_millis(500) {
                        // компьютер спал или был занят: не догоняем пропущенное пачкой блоков
                        started = now;
                        rendered = 0;
                    }
                }
            })
            .map_err(|e| OpenError::new("device", format!("не запустился поток карты без звука: {e}")))?;
        Ok(TimerDevice {
            stop,
            thread: Some(thread),
        })
    }
}

impl Device for TimerDevice {}

impl Drop for TimerDevice {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
