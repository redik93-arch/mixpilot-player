//! Вход звуковой карты: микрофон, инструмент, пульт.
//!
//! Карта присылает звук блоками по несколько миллисекунд в своём потоке, где нельзя ни ждать, ни
//! писать на диск. Обработчик только запоминает уровень каналов, а когда идёт запись — складывает
//! звук в очередь вместе с моментом, в который он записан. Файлы пишет другой поток (`record`):
//! пока диск занят, в очереди помещается несколько секунд звука.
//!
//! На Windows и macOS вход открывается через библиотеку cpal, обычным способом системы: другие
//! программы при этом продолжают слышать тот же микрофон. Звук берётся в том виде, в каком его
//! даёт система: на частоте устройства, со всеми его каналами.

use crate::clock;
use crate::record::{self, Control, Live, Recorded, Recording, Take, TakeError};
use rtrb::{Consumer, Producer, RingBuffer};
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Сколько секунд звука ждёт в очереди, пока диск занят.
const QUEUE_SECS: usize = 5;
/// Самая длинная очередь, сэмплов: у карты на десятки каналов пять секунд заняли бы сотни
/// мегабайт.
const QUEUE_MAX: usize = 4_000_000;
/// Сколько блоков звука помещается в очередь: карта присылает их не чаще тысячи в секунду.
const QUEUE_BLOCKS: usize = 8192;
/// Сколько ждать последний блок после остановки записи: он ещё в пути от карты.
const LAST_BLOCK: Duration = Duration::from_millis(500);
/// Сколько ждать от открытого входа первый звук: беспроводной микрофон просыпается пару секунд.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
const FIRST_BLOCK: Duration = Duration::from_secs(5);
/// Дольше этого вход не молчит: звук приходит и тогда, когда в комнате тихо. Замолчал — устройства
/// больше нет, даже если система об этом не сказала.
const STALLED: Duration = Duration::from_secs(3);

/// Вход, который можно выбрать.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputDevice {
    /// По нему вход открывают снова: имена у двух одинаковых микрофонов совпадают.
    pub id: String,
    pub name: String,
    pub channels: u16,
    /// Этот вход выбран в системе.
    pub default: bool,
}

/// Почему вход не работает.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputError {
    /// Система не даёт программе звук с микрофона.
    Denied,
    /// Входов в системе нет.
    Missing,
    /// Выбранный вход отключили.
    Gone,
    /// Вход занят другой программой.
    Busy,
    /// Не вышло по другой причине: что ответила система.
    Failed(String),
}

impl fmt::Display for InputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InputError::Denied if cfg!(target_os = "macos") => f.write_str(
                "macOS не даёт MixPilot Studio звук с микрофона. Разрешите: Системные настройки → \
                 Конфиденциальность и безопасность → Микрофон",
            ),
            InputError::Denied => f.write_str(
                "Windows не даёт программам звук с микрофона. Разрешите: Параметры → \
                 Конфиденциальность → Микрофон → доступ для классических приложений",
            ),
            InputError::Missing => f.write_str("вход не найден: подключите микрофон или звуковую карту"),
            InputError::Gone => f.write_str("вход отключён"),
            InputError::Busy => f.write_str("вход занят другой программой"),
            InputError::Failed(why) => write!(f, "вход не открылся: {why}"),
        }
    }
}

impl std::error::Error for InputError {}

/// Разрешила ли система программе слушать микрофон.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Granted,
    /// Программа ещё не спрашивала: система покажет вопрос после [`Inputs::ask`].
    NotAsked,
    Denied,
}

/// Откуда берутся входы: у программы — из системы, у тестов — свои.
pub trait Inputs: Send + Sync {
    /// Входы, которые сейчас подключены.
    fn devices(&self) -> Result<Vec<InputDevice>, InputError>;

    /// Открыть вход `id`, а без него — тот, который выбран в системе.
    fn open(&self, id: Option<&str>) -> Result<Input, InputError>;

    /// Можно ли слушать микрофон. Windows отвечает на это только при открытии входа.
    fn access(&self) -> Access {
        Access::Granted
    }

    /// Попросить систему спросить у человека разрешение. Ответ видно в [`Inputs::access`].
    fn ask(&self) {}
}

/// Входы системы.
pub struct SystemInputs;

impl Inputs for SystemInputs {
    #[cfg(any(windows, target_os = "macos"))]
    fn devices(&self) -> Result<Vec<InputDevice>, InputError> {
        cpal_in::devices()
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    fn devices(&self) -> Result<Vec<InputDevice>, InputError> {
        Ok(Vec::new())
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn open(&self, id: Option<&str>) -> Result<Input, InputError> {
        cpal_in::open(id)
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    fn open(&self, _: Option<&str>) -> Result<Input, InputError> {
        Err(InputError::Missing)
    }

    #[cfg(target_os = "macos")]
    fn access(&self) -> Access {
        permission::access()
    }

    #[cfg(target_os = "macos")]
    fn ask(&self) {
        permission::ask();
    }
}

/// Блок звука в очереди записи.
#[derive(Clone, Copy)]
pub(crate) struct Block {
    /// Номер записи, для которой звук пришёл.
    pub number: u64,
    pub frames: usize,
    /// Когда записан первый кадр, по общим часам звука.
    pub captured: u64,
    /// Сколько кадров перед этим блоком не поместилось в очередь.
    pub lost: u64,
    /// Карта сообщила, что часть звука пропала.
    pub broken: bool,
}

/// Очередь от обработчика карты к потоку записи. Сначала в неё кладут сэмплы блока, потом его
/// описание: у каждого описания сэмплы уже на месте.
pub(crate) struct Queue {
    pub samples: Consumer<f32>,
    pub blocks: Consumer<Block>,
}

pub(crate) struct Shared {
    /// Самый громкий пик каждого канала с прошлого опроса: биты числа. У неотрицательных чисел
    /// они растут вместе с самим числом.
    peaks: Vec<AtomicU32>,
    /// Номер записи, которой нужен звук; ноль — никакой.
    pub wanted: AtomicU64,
    /// Когда пришёл последний блок, по общим часам звука; ноль — не было ни одного.
    arrived: AtomicU64,
    broken: AtomicBool,
    pub control: Mutex<Control>,
    pub wake: Condvar,
    pub live: Mutex<Live>,
    problem: Mutex<Option<InputError>>,
}

impl Shared {
    pub fn problem(&self) -> Option<InputError> {
        self.problem.lock().ok().and_then(|slot| slot.clone())
    }
}

/// Открытый вход. Пока значение живо, карта присылает звук.
pub struct Input {
    name: String,
    rate: u32,
    channels: u16,
    shared: Arc<Shared>,
    /// Устройство: закрывается раньше, чем останавливается поток записи.
    device: Option<Box<dyn Send>>,
    writer: Option<JoinHandle<()>>,
    /// Сколько ждать последний блок после остановки записи.
    last_block: Duration,
}

impl Input {
    /// Вход без устройства: звук подаёт тот, у кого обработчик. Так входы проверяют тесты.
    pub fn new(name: &str, rate: u32, channels: u16) -> (Input, InputCallback) {
        let (rate, channels) = (rate.max(1), channels.max(1));
        let width = usize::from(channels);
        // не меньше секунды, даже если каналов очень много
        let frames = (rate as usize * QUEUE_SECS)
            .min(QUEUE_MAX / width)
            .max(rate as usize);
        let (samples_in, samples) = RingBuffer::new(frames * width);
        let (blocks_in, blocks) = RingBuffer::new(QUEUE_BLOCKS);
        let shared = Arc::new(Shared {
            peaks: (0..width).map(|_| AtomicU32::new(0)).collect(),
            wanted: AtomicU64::new(0),
            arrived: AtomicU64::new(0),
            broken: AtomicBool::new(false),
            control: Mutex::default(),
            wake: Condvar::new(),
            live: Mutex::default(),
            problem: Mutex::new(None),
        });
        let queue = Queue { samples, blocks };
        let writer_shared = shared.clone();
        let writer = std::thread::Builder::new()
            .name("mixpilot-editor-record".into())
            .spawn(move || record::run(writer_shared, queue, rate, width))
            .expect("поток записи запускается");
        let callback = InputCallback {
            samples: samples_in,
            blocks: blocks_in,
            shared: shared.clone(),
            channels: width,
            number: 0,
            lost: 0,
            broken: false,
        };
        (
            Input {
                name: name.to_string(),
                rate,
                channels,
                shared,
                device: None,
                writer: Some(writer),
                last_block: Duration::ZERO,
            },
            callback,
        )
    }

    /// Звук во вход подаёт открытое устройство `device`. Оно закроется вместе со входом, а конец
    /// записи дождётся блока, который ещё в пути.
    pub fn attach(&mut self, device: Box<dyn Send>) {
        self.device = Some(device);
        self.last_block = LAST_BLOCK;
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// Почему вход перестал работать.
    pub fn problem(&self) -> Option<InputError> {
        let stalled = || self.stalled(STALLED).then_some(InputError::Gone);
        self.shared.problem().or_else(stalled)
    }

    /// Открытое устройство не присылает звук дольше `limit`.
    fn stalled(&self, limit: Duration) -> bool {
        let last = self.shared.arrived.load(Relaxed);
        let silent = Duration::from_nanos(clock::now().saturating_sub(last));
        self.device.is_some() && last != 0 && silent > limit
    }

    /// Дождаться первого звука. До него вход ещё не работает: запись, которую начали бы сразу,
    /// осталась бы без первых слов.
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
    fn wait_for_sound(&self, limit: Duration) -> Result<(), InputError> {
        let asked = Instant::now();
        while self.shared.arrived.load(Relaxed) == 0 {
            if let Some(why) = self.shared.problem() {
                return Err(why);
            }
            if asked.elapsed() > limit {
                return Err(InputError::Failed("звук с него не приходит".into()));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    }

    /// Самый громкий пик каждого канала с прошлого раза, множитель.
    pub fn take_peaks(&self) -> Vec<f32> {
        self.shared
            .peaks
            .iter()
            .map(|peak| f32::from_bits(peak.swap(0, Relaxed)))
            .collect()
    }

    /// Начать запись: каждый `take` — свой файл со своими каналами входа. Файлы создаются сразу,
    /// и если хоть один не создался, запись не начинается.
    pub fn record(&mut self, takes: Vec<Take>) -> Result<(), TakeError> {
        record::start(&self.shared, self.rate, takes)
    }

    /// Что записано к этой минуте. `None` — запись не идёт.
    pub fn recording(&self) -> Option<Recording<'_>> {
        record::watch(&self.shared)
    }

    /// Остановить запись: дождаться звука, который ещё в пути от карты, и закрыть файлы. `None` —
    /// запись и не шла.
    pub fn finish(&mut self) -> Option<Recorded> {
        record::finish(&self.shared, self.last_block, || {
            self.writer.as_ref().is_some_and(|writer| !writer.is_finished())
        })
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        // сначала закрываем устройство: его обработчик больше ничего не пришлёт
        self.device = None;
        if let Ok(mut control) = self.shared.control.lock() {
            control.quit = true;
        }
        self.shared.wake.notify_all();
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

/// Обработчик звуковой карты: принимает звук со входа.
pub struct InputCallback {
    samples: Producer<f32>,
    blocks: Producer<Block>,
    shared: Arc<Shared>,
    channels: usize,
    /// Запись, для которой пришёл прошлый блок.
    number: u64,
    /// Сколько кадров с прошлого блока в очереди в неё не поместилось.
    lost: u64,
    broken: bool,
}

impl InputCallback {
    /// Пришёл звук: `samples` — кадры подряд, по сэмплу на канал входа, `captured` — когда записан
    /// первый кадр, по общим часам звука ([`crate::clock::now`]).
    pub fn feed(&mut self, samples: &[f32], captured: u64) {
        let frames = samples.len() / self.channels;
        if frames == 0 {
            return;
        }
        self.shared.arrived.store(clock::now(), Relaxed);
        let samples = &samples[..frames * self.channels];
        for (channel, slot) in self.shared.peaks.iter().enumerate() {
            let peak = samples[channel..]
                .iter()
                .step_by(self.channels)
                .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
            slot.fetch_max(peak.min(f32::MAX).to_bits(), Relaxed);
        }
        let number = self.shared.wanted.load(SeqCst);
        if number != self.number {
            // запись началась или кончилась: прошлые потери её не касаются
            (self.number, self.lost, self.broken) = (number, 0, false);
        }
        self.broken |= self.shared.broken.swap(false, Relaxed);
        if number == 0 {
            self.broken = false;
            return;
        }
        if self.samples.slots() < samples.len() || self.blocks.is_full() {
            self.lost += frames as u64;
            return;
        }
        let _ = self.samples.push_entire_slice(samples);
        let _ = self.blocks.push(Block {
            number,
            frames,
            captured,
            lost: std::mem::take(&mut self.lost),
            broken: std::mem::take(&mut self.broken),
        });
    }

    /// Кому карта жалуется: неполадки приходят отдельно от звука и часто из другого потока.
    pub fn troubles(&self) -> InputTroubles {
        InputTroubles(self.shared.clone())
    }
}

/// Неполадки входа.
#[derive(Clone)]
pub struct InputTroubles(Arc<Shared>);

impl InputTroubles {
    /// Часть звука перед следующим блоком пропала, а вход работает дальше.
    pub fn gap(&self) {
        self.0.broken.store(true, Relaxed);
    }

    /// Вход больше не работает. Причиной остаётся первая.
    pub fn fail(&self, why: InputError) {
        if let Ok(mut slot) = self.0.problem.lock() {
            slot.get_or_insert(why);
        }
        self.0.wake.notify_all();
    }
}

#[cfg(any(windows, target_os = "macos"))]
mod cpal_in {
    use super::{Input, InputCallback, InputDevice, InputError, FIRST_BLOCK};
    use crate::clock::{frames_nanos, CardClock};
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{
        BufferSize, ErrorKind, FromSample, InputCallbackInfo, Sample, SampleFormat, SizedSample, StreamConfig,
    };
    use std::sync::Arc;

    /// Кадров за один проход; блок карты длиннее делится на части.
    const CHUNK: usize = 8192;

    /// Что означает отказ системы.
    fn explain(error: &cpal::Error) -> InputError {
        let text = error.to_string();
        match error.kind() {
            ErrorKind::PermissionDenied => InputError::Denied,
            // E_ACCESSDENIED: Windows отвечает так, когда доступ к микрофону выключен в параметрах
            _ if cfg!(windows) && text.contains("-2147024891") => InputError::Denied,
            ErrorKind::DeviceNotAvailable => InputError::Gone,
            ErrorKind::DeviceBusy => InputError::Busy,
            kind => InputError::Failed(format!("{kind:?}: {text}")),
        }
    }

    pub fn devices() -> Result<Vec<InputDevice>, InputError> {
        let host = cpal::default_host();
        let chosen = host
            .default_input_device()
            .and_then(|device| device.id().ok())
            .map(|id| id.to_string());
        let found = host.input_devices().map_err(|e| explain(&e))?;
        let mut devices: Vec<InputDevice> = found
            .filter_map(|device| {
                // вход, о котором система ничего не говорит, выбрать нельзя
                let id = device.id().ok()?.to_string();
                let name = device.description().ok()?.name().to_string();
                let channels = device.default_input_config().ok()?.channels();
                Some(InputDevice {
                    default: chosen.as_ref() == Some(&id),
                    id,
                    name,
                    channels,
                })
            })
            .collect();
        devices.sort_by(|a, b| (!a.default, &a.name, &a.id).cmp(&(!b.default, &b.name, &b.id)));
        Ok(devices)
    }

    pub fn open(id: Option<&str>) -> Result<Input, InputError> {
        let host = cpal::default_host();
        let device = match id {
            Some(id) => id
                .parse()
                .ok()
                .and_then(|id| host.device_by_id(&id))
                .ok_or(InputError::Gone)?,
            // вход, выбранный в системе, открывается по имени, как всякий другой: иначе Windows
            // сообщит об ошибке, когда в системе выберут другой, хотя этот работает, и запись
            // оборвалась бы оттого, что воткнули наушники
            None => {
                let chosen = host.default_input_device().ok_or(InputError::Missing)?;
                let named = chosen.id().ok().and_then(|id| host.device_by_id(&id));
                named.unwrap_or(chosen)
            }
        };
        let name = device
            .description()
            .map(|d| d.name().to_string())
            .map_err(|e| explain(&e))?;
        let found = device.default_input_config().map_err(|e| explain(&e))?;
        let config = StreamConfig {
            channels: found.channels(),
            sample_rate: found.sample_rate(),
            // В Windows это только запас: блоки приходят как обычно, а если программу на миг
            // отвлекли, звук её дождётся. На Mac так меняется размер блока у самой карты.
            buffer_size: if cfg!(windows) {
                BufferSize::Fixed(found.sample_rate() / 5)
            } else {
                BufferSize::Default
            },
        };
        // Вход мог пропасть, пока его расспрашивали. Устройство без входа cpal на macOS 14.2 и новее
        // открыла бы на запись того, что идёт в колонки.
        if !device.supports_input() {
            return Err(InputError::Gone);
        }
        let (mut input, callback) = Input::new(&name, config.sample_rate, config.channels);
        let built = match found.sample_format() {
            SampleFormat::I16 => build::<i16>(&device, config, callback),
            SampleFormat::I24 => build::<cpal::I24>(&device, config, callback),
            SampleFormat::I32 => build::<i32>(&device, config, callback),
            SampleFormat::F32 => build::<f32>(&device, config, callback),
            SampleFormat::F64 => build::<f64>(&device, config, callback),
            SampleFormat::U8 => build::<u8>(&device, config, callback),
            SampleFormat::U16 => build::<u16>(&device, config, callback),
            other => {
                return Err(InputError::Failed(format!(
                    "формат сэмплов {other} Studio не умеет"
                )))
            }
        };
        let stream = built.map_err(|e| explain(&e))?;
        stream.play().map_err(|e| explain(&e))?;
        input.attach(Box::new(stream));
        input.wait_for_sound(FIRST_BLOCK)?;
        Ok(input)
    }

    fn build<T>(
        device: &cpal::Device,
        config: StreamConfig,
        mut callback: InputCallback,
    ) -> Result<cpal::Stream, cpal::Error>
    where
        T: SizedSample + Send + 'static,
        f32: FromSample<T>,
    {
        let troubles = callback.troubles();
        let clock = Arc::new(CardClock::new());
        let card_clock = clock.clone();
        let rate = config.sample_rate;
        let channels = usize::from(config.channels).max(1);
        let mut scratch = vec![0.0f32; CHUNK * channels];
        let data = move |data: &[T], info: &InputCallbackInfo| {
            let time = info.timestamp();
            let mut captured = card_clock.captured_at(
                time.callback.as_nanos(),
                time.capture.as_nanos(),
                frames_nanos((data.len() / channels) as u64, rate),
            );
            for part in data.chunks(CHUNK * channels) {
                let buf = &mut scratch[..part.len()];
                for (value, &sample) in buf.iter_mut().zip(part) {
                    *value = f32::from_sample(sample);
                }
                callback.feed(buf, captured);
                captured += frames_nanos((part.len() / channels) as u64, rate);
            }
        };
        let error = move |error: cpal::Error| match error.kind() {
            // пропуск в звуке: вход работает дальше, запись заполнит пропуск тишиной
            ErrorKind::Xrun => troubles.gap(),
            ErrorKind::RealtimeDenied | ErrorKind::DeviceChanged => {}
            _ => troubles.fail(match explain(&error) {
                // поток шёл и оборвался: устройство отключили или в системе выбрали другое
                InputError::Failed(_) => InputError::Gone,
                why => why,
            }),
        };
        let stream = device.build_input_stream(config, data, error, None)?;
        clock.set(stream.now().as_nanos());
        Ok(stream)
    }
}

/// Разрешение слушать микрофон: на Mac его даёт человек, и система спрашивает один раз.
#[cfg(target_os = "macos")]
mod permission {
    use super::Access;
    use block2::RcBlock;
    use objc2::runtime::Bool;
    use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio};

    pub fn access() -> Access {
        // SAFETY: строка с названием вида звука живёт всё время, что загружена AVFoundation
        let Some(audio) = (unsafe { AVMediaTypeAudio }) else {
            return Access::Granted;
        };
        // SAFETY: вопрос о состоянии, звать его можно из любого потока
        match unsafe { AVCaptureDevice::authorizationStatusForMediaType(audio) } {
            AVAuthorizationStatus::Authorized => Access::Granted,
            AVAuthorizationStatus::NotDetermined => Access::NotAsked,
            _ => Access::Denied,
        }
    }

    pub fn ask() {
        // SAFETY: см. выше
        let Some(audio) = (unsafe { AVMediaTypeAudio }) else {
            return;
        };
        // ответ не нужен: окно само смотрит, что изменилось
        let answered = RcBlock::new(|_: Bool| {});
        // SAFETY: блок ничего не держит, система копирует его себе
        unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(audio, &answered) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_level_of_every_channel_is_kept_until_it_is_asked_for() {
        let (input, mut callback) = Input::new("тест", 48_000, 3);
        callback.feed(&[0.1, -0.5, 0.0, -0.2, 0.25, 0.0], 1);
        callback.feed(&[0.05, 0.1, f32::NAN], 2);
        assert_eq!(input.take_peaks(), [0.2, 0.5, 0.0]);
        assert_eq!(input.take_peaks(), [0.0; 3], "пики отданы один раз");
        // бесконечность от сломанного драйвера уровень не портит: он остаётся числом
        callback.feed(&[f32::INFINITY, 0.0, 0.0], 3);
        assert_eq!(input.take_peaks()[0], f32::MAX);
        // обрывок кадра в счёт не идёт
        callback.feed(&[1.0, 1.0], 4);
        assert_eq!(input.take_peaks()[1], 0.0);
    }

    #[test]
    fn an_input_works_from_its_first_sound_until_it_falls_silent() {
        let (mut input, mut callback) = Input::new("тест", 48_000, 1);
        // устройство открыто, а звука с него нет
        let moment = Duration::from_millis(10);
        let nothing = InputError::Failed("звук с него не приходит".into());
        assert_eq!(input.wait_for_sound(moment), Err(nothing));
        let sound = std::thread::spawn(move || {
            std::thread::sleep(moment);
            callback.feed(&[0.0; 480], 1);
            callback
        });
        assert_eq!(input.wait_for_sound(Duration::from_secs(20)), Ok(()));
        let mut callback = sound.join().unwrap();

        // пока звук идёт, вход жив, даже если в нём тишина
        input.attach(Box::new(()));
        callback.feed(&[0.0; 480], 2);
        assert_eq!((input.problem(), input.stalled(STALLED)), (None, false));
        std::thread::sleep(2 * moment);
        assert!(input.stalled(moment), "устройство замолчало");
        // за вход без устройства отвечает тот, кто подаёт звук
        input.device = None;
        assert!(!input.stalled(moment));

        // о причине система сказала раньше первого звука
        let (input, callback) = Input::new("тест", 48_000, 1);
        callback.troubles().fail(InputError::Denied);
        assert_eq!(input.wait_for_sound(STALLED), Err(InputError::Denied));
    }

    #[test]
    fn the_queue_never_takes_hundreds_of_megabytes() {
        let (input, callback) = Input::new("пульт", 192_000, 64);
        assert_eq!((input.rate(), input.channels()), (192_000, 64));
        let samples = callback.samples.slots();
        assert!(samples * 4 <= 64 * 1024 * 1024, "{samples}");
        // и не меньше секунды звука
        assert!(samples >= 192_000 * 64);
    }

    #[test]
    fn sound_that_did_not_fit_the_queue_is_counted_and_becomes_silence() {
        let dir = std::env::temp_dir().join(format!("mixpilot-input-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (mut input, mut callback) = Input::new("тест", 1000, 1);
        // обработчик уже складывает звук в очередь, а поток записи ещё не проснулся
        input.shared.wanted.store(1, SeqCst);
        let second = [0.5f32; 1000];
        for n in 0..QUEUE_SECS as u64 + 2 {
            callback.feed(&second, 1 + n * 1_000_000_000);
        }
        let take = Take {
            path: dir.join("a.wav"),
            channels: vec![0],
        };
        input.record(vec![take.clone()]).unwrap();
        while input.recording().unwrap().frames() < 5000 {
            std::thread::sleep(Duration::from_millis(1));
        }
        callback.feed(&second, 1 + 7 * 1_000_000_000);
        let recorded = input.finish().unwrap();
        assert_eq!((recorded.lost, recorded.files[0].frames), (2000, 8000));
        let file = crate::WavFile::open(&take.path).unwrap();
        let mut samples = vec![0.0f32; 8000];
        file.read(0, &mut samples, &mut Vec::new()).unwrap();
        assert!(samples[..5000].iter().all(|&s| s == 0.5));
        assert!(
            samples[5000..7000].iter().all(|&s| s == 0.0),
            "вместо пропавшего — тишина"
        );
        assert!(samples[7000..].iter().all(|&s| s == 0.5));
        drop(file);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_refusal_says_what_to_do() {
        let denied = InputError::Denied.to_string();
        assert!(denied.contains("Микрофон"), "{denied}");
        assert!(InputError::Missing.to_string().contains("подключите"));
        assert!(InputError::Failed("код 5".into()).to_string().ends_with("код 5"));
    }
}
