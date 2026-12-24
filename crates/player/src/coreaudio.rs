//! Звук на macOS: CoreAudio через системный блок вывода AUHAL (AudioUnit «HALOutput»).
//!
//! Пульт дома отдаёт стерео с частотой песни, а карта работает на своей: у наушников Bluetooth это
//! бывает 44,1 кГц, и другой у них нет. AUHAL пересчитывает частоту сам, как WASAPI в Windows,
//! поэтому дома плеер настройки карты не трогает. На стенде дорожки идут прямо в выходы карты
//! пульта: там частота карты ставится такой же, как у песни, и пересчёта нет.
//!
//! Карта «по умолчанию» (имя не задано) — это та карта, которую macOS выбрала по умолчанию в момент
//! открытия, конкретное устройство, как и в Windows (см. `cpal_backend`). За тем, что выбор
//! сменился, карту выдернули или у неё сменилась частота, следит сам плеер (`Output::check`):
//! приложение узнаёт о потере карты и открывает её заново.
//!
//! Звуковой поток macOS заводит сама и сразу с приоритетом реального времени: просить его не нужно.

use crate::device::{AudioStats, Clock, Device, DeviceEntry, OpenError, OpenInfo, Opened, ThreadPriority};
use crate::mixdown::Source;
use crate::protocol::OpenRequest;
use coreaudio::audio_unit::audio_format::LinearPcmFlags;
use coreaudio::audio_unit::macos_helpers::{get_device_name, set_device_sample_rate};
use coreaudio::audio_unit::render_callback::{data::Interleaved, Args};
use coreaudio::audio_unit::{AudioUnit, Element, IOType, SampleFormat, Scope, StreamFormat};
use mixpilot_console::Console;
use objc2_audio_toolbox::{
    kAudioOutputUnitProperty_CurrentDevice, kAudioUnitProperty_Latency,
    kAudioUnitProperty_MaximumFramesPerSlice, kAudioUnitProperty_RenderQuality,
};
use objc2_core_audio::{
    kAudioDeviceProcessorOverload, kAudioDevicePropertyBufferFrameSize,
    kAudioDevicePropertyBufferFrameSizeRange, kAudioDevicePropertyDeviceIsAlive, kAudioDevicePropertyLatency,
    kAudioDevicePropertyNominalSampleRate, kAudioDevicePropertyStreamConfiguration,
    kAudioDevicePropertyStreams, kAudioHardwarePropertyDefaultOutputDevice, kAudioHardwarePropertyDevices,
    kAudioHardwarePropertyRunLoop, kAudioObjectPropertyElementMain, kAudioObjectPropertyManufacturer,
    kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyScopeOutput, kAudioObjectSystemObject,
    kAudioStreamPropertyLatency, AudioConvertHostTimeToNanos, AudioDeviceID, AudioGetCurrentHostTime,
    AudioObjectAddPropertyListener, AudioObjectGetPropertyData, AudioObjectGetPropertyDataSize,
    AudioObjectID, AudioObjectPropertyAddress, AudioObjectRemovePropertyListener, AudioObjectSetPropertyData,
};
use objc2_core_audio_types::{AudioBufferList, AudioTimeStamp, AudioTimeStampFlags, AudioValueRange};
use objc2_core_foundation::{CFRetained, CFString};
use std::any::Any;
use std::ffi::c_void;
use std::mem::{size_of, MaybeUninit};
use std::ptr::{null, NonNull};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

/// Имя хоста в протоколе.
pub const HOST: &str = "coreaudio";

/// Столько кадров сводится за один проход; блок карты длиннее делится на части.
const CHUNK: usize = 4096;
/// Так часто плеер спрашивает macOS, на месте ли карта, даже если уведомлений не было.
const CHECK_EVERY: Duration = Duration::from_secs(1);
/// Больше кадров за один вызов система у нас не попросит.
const MOST_FRAMES: u32 = 8192;
/// Блок карты дома, если его не назвали. Сама macOS 27 просит у динамиков MacBook Air по 40 мс, и поворот
/// ручки пульта слышно с заметным опозданием.
const HOME_BLOCK: u32 = 512;

const SYSTEM: AudioObjectID = kAudioObjectSystemObject as AudioObjectID;

struct Output {
    /// Пока блок вывода жив, карта открыта и просит звук; при уничтожении он останавливается сам.
    _unit: AudioUnit,
    id: AudioDeviceID,
    name: String,
    /// Карта открыта как карта по умолчанию: за выбором macOS следим сами.
    follow: bool,
    /// Частота карты, с которой её открыли.
    rate: f64,
    /// Сколько раз macOS сообщила о переменах с картой.
    changes: Arc<AtomicU64>,
    changes_seen: u64,
    checked: Instant,
    _listeners: Vec<Listener>,
}

impl Device for Output {
    fn check(&mut self) -> Option<(&'static str, String)> {
        let changes = self.changes.load(Relaxed);
        if changes == self.changes_seen && self.checked.elapsed() < CHECK_EVERY {
            return None;
        }
        self.changes_seen = changes;
        self.checked = Instant::now();
        let name = &self.name;
        // карта, которой больше нет, на вопрос не отвечает
        if property::<u32>(
            self.id,
            kAudioDevicePropertyDeviceIsAlive,
            kAudioObjectPropertyScopeGlobal,
        )
        .unwrap_or(0)
            == 0
        {
            return Some(("unplugged", format!("карту «{name}» выдернули или выключили")));
        }
        if self.follow {
            match default_output() {
                Some(id) if id == self.id => {}
                Some(id) => {
                    let now = device_name(id);
                    return Some((
                        "default-changed",
                        format!("macOS выбрала по умолчанию другую карту: «{now}»"),
                    ));
                }
                None => {
                    return Some((
                        "unplugged",
                        "у macOS не осталось ни одной карты для звука: карту выдернули или выключили".into(),
                    ))
                }
            }
        }
        // наушники с микрофоном на звонке, другая программа, «Настройка Audio-MIDI»
        match nominal_rate(self.id) {
            Some(rate) if (rate - self.rate).abs() >= 1.0 => Some((
                "reset",
                format!(
                    "у карты «{name}» сменилась частота: была {}, стала {rate} Гц",
                    self.rate
                ),
            )),
            _ => None,
        }
    }
}

fn address(selector: u32, scope: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: scope,
        mElement: kAudioObjectPropertyElementMain,
    }
}

/// Свойство устройства, потока или всей системы: число или структура.
fn property<T: Copy>(object: AudioObjectID, selector: u32, scope: u32) -> Option<T> {
    let address = address(selector, scope);
    let mut size = size_of::<T>() as u32;
    let mut value = MaybeUninit::<T>::uninit();
    // SAFETY: адреса ведут на локальные переменные, size — размер места под ответ.
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&address),
            0,
            null(),
            NonNull::from(&mut size),
            NonNull::from(&mut value).cast(),
        )
    };
    // SAFETY: ответ записан целиком: ошибки нет и размер тот же.
    (status == 0 && size as usize == size_of::<T>()).then(|| unsafe { value.assume_init() })
}

/// Свойство неизвестной заранее длины. Память выровнена, как для самых больших чисел CoreAudio.
fn property_bytes(object: AudioObjectID, selector: u32, scope: u32) -> Option<(Vec<u64>, usize)> {
    let address = address(selector, scope);
    let mut size = 0u32;
    // SAFETY: адреса ведут на локальные переменные.
    let status = unsafe {
        AudioObjectGetPropertyDataSize(
            object,
            NonNull::from(&address),
            0,
            null(),
            NonNull::from(&mut size),
        )
    };
    if status != 0 {
        return None;
    }
    let mut bytes = vec![0u64; (size as usize).div_ceil(size_of::<u64>()).max(1)];
    // SAFETY: места в bytes не меньше, чем size байт.
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&address),
            0,
            null(),
            NonNull::from(&mut size),
            NonNull::from(&mut bytes[0]).cast(),
        )
    };
    (status == 0).then_some((bytes, size as usize))
}

/// Номера устройств или потоков.
fn ids(object: AudioObjectID, selector: u32, scope: u32) -> Vec<AudioObjectID> {
    let Some((bytes, size)) = property_bytes(object, selector, scope) else {
        return Vec::new();
    };
    let count = size / size_of::<AudioObjectID>();
    // SAFETY: в bytes лежит count номеров подряд, выравнивание с запасом.
    unsafe { std::slice::from_raw_parts(bytes.as_ptr().cast::<AudioObjectID>(), count) }.to_vec()
}

/// Сколько выходов у карты; 0 — это вход (микрофон) или карты нет.
fn outputs(id: AudioDeviceID) -> usize {
    let Some((bytes, size)) = property_bytes(
        id,
        kAudioDevicePropertyStreamConfiguration,
        kAudioObjectPropertyScopeOutput,
    ) else {
        return 0;
    };
    if size < size_of::<u32>() {
        return 0;
    }
    let list = bytes.as_ptr().cast::<AudioBufferList>();
    // SAFETY: CoreAudio записала AudioBufferList и за ним остальные AudioBuffer; указатель на
    // первый берём без ссылки на весь массив (в описании типа он длиной 1).
    unsafe {
        let count = (*list).mNumberBuffers as usize;
        let first = (&raw const (*list).mBuffers).cast::<objc2_core_audio_types::AudioBuffer>();
        (0..count).map(|i| (*first.add(i)).mNumberChannels as usize).sum()
    }
}

fn nominal_rate(id: AudioDeviceID) -> Option<f64> {
    property(
        id,
        kAudioDevicePropertyNominalSampleRate,
        kAudioObjectPropertyScopeGlobal,
    )
}

/// Карта, которую macOS сейчас выбрала по умолчанию.
fn default_output() -> Option<AudioDeviceID> {
    property::<AudioDeviceID>(
        SYSTEM,
        kAudioHardwarePropertyDefaultOutputDevice,
        kAudioObjectPropertyScopeGlobal,
    )
    .filter(|&id| id != 0)
}

fn device_name(id: AudioDeviceID) -> String {
    get_device_name(id).unwrap_or_else(|e| format!("<имя не получено: {e}>"))
}

/// Кто сделал карту: так она назвалась сама.
fn maker(id: AudioDeviceID) -> Option<String> {
    let text = property::<*const CFString>(
        id,
        kAudioObjectPropertyManufacturer,
        kAudioObjectPropertyScopeGlobal,
    )?;
    // SAFETY: CoreAudio отдаёт строку насовсем, отпустить её должен тот, кто спросил.
    let text = unsafe { CFRetained::from_raw(NonNull::new(text.cast_mut())?) };
    Some(text.to_string())
}

/// Карты, у которых есть выходы.
fn cards() -> Vec<AudioDeviceID> {
    ids(
        SYSTEM,
        kAudioHardwarePropertyDevices,
        kAudioObjectPropertyScopeGlobal,
    )
    .into_iter()
    .filter(|&id| outputs(id) > 0)
    .collect()
}

/// Уведомления CoreAudio приходят в её собственном потоке: главный поток плеера занят своим делом,
/// и без этого имена и списки карт могли бы остаться старыми.
fn own_notifications() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let address = address(kAudioHardwarePropertyRunLoop, kAudioObjectPropertyScopeGlobal);
        let run_loop: *const c_void = null();
        // SAFETY: значение свойства — указатель на CFRunLoop, пустой значит «свой поток».
        unsafe {
            AudioObjectSetPropertyData(
                SYSTEM,
                NonNull::from(&address),
                0,
                null(),
                size_of::<*const c_void>() as u32,
                NonNull::from(&run_loop).cast(),
            );
        }
    });
}

/// Подписка на свойство: каждое уведомление прибавляет единицу к счётчику.
struct Listener {
    object: AudioObjectID,
    address: AudioObjectPropertyAddress,
    counter: *mut c_void,
    /// Хозяин счётчика: живёт, пока жива подписка.
    owner: Arc<dyn Any + Send + Sync>,
}

/// CoreAudio зовёт это из своего потока, для перегрузки — из звукового: только счётчик.
unsafe extern "C-unwind" fn count_one(
    _object: AudioObjectID,
    _count: u32,
    _addresses: NonNull<AudioObjectPropertyAddress>,
    counter: *mut c_void,
) -> i32 {
    // SAFETY: counter — счётчик из `Listener`, его хозяин живёт дольше подписки.
    unsafe { &*counter.cast::<AtomicU64>() }.fetch_add(1, Relaxed);
    0
}

impl Listener {
    /// `counter` — какой счётчик у `owner` увеличивать.
    fn new<T: Any + Send + Sync>(
        object: AudioObjectID,
        selector: u32,
        owner: &Arc<T>,
        counter: fn(&T) -> &AtomicU64,
    ) -> Option<Listener> {
        let address = address(selector, kAudioObjectPropertyScopeGlobal);
        let counter = std::ptr::from_ref(counter(owner)).cast_mut().cast::<c_void>();
        // SAFETY: функция и счётчик живут, пока жива подписка (см. Drop).
        let status = unsafe {
            AudioObjectAddPropertyListener(object, NonNull::from(&address), Some(count_one), counter)
        };
        (status == 0).then(|| Listener {
            object,
            address,
            counter,
            owner: owner.clone(),
        })
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        // SAFETY: те же объект, адрес, функция и счётчик, что при подписке.
        let status = unsafe {
            AudioObjectRemovePropertyListener(
                self.object,
                NonNull::from(&self.address),
                Some(count_one),
                self.counter,
            )
        };
        if status != 0 {
            // подписка могла остаться: счётчик ей ещё нужен
            std::mem::forget(self.owner.clone());
        }
    }
}

/// Перечислить карты с выходами.
pub fn list(devices: &mut Vec<DeviceEntry>, _problems: &mut Vec<String>) {
    own_notifications();
    for id in cards() {
        devices.push(DeviceEntry {
            host: HOST,
            name: device_name(id),
            outs: outputs(id),
            rate: nominal_rate(id).unwrap_or(0.0) as u32,
            format: "f32".into(),
        });
    }
}

/// Карта по имени (по части имени, без учёта регистра) или та, что выбрана в macOS.
/// Второе — открыта ли она как карта по умолчанию.
fn choose(wanted: Option<&str>) -> Result<(AudioDeviceID, bool), OpenError> {
    let name = wanted.unwrap_or("").trim();
    if name.is_empty() {
        if let Some(id) = default_output().filter(|&id| outputs(id) > 0) {
            return Ok((id, true));
        }
    }
    let wanted = name.to_lowercase();
    // У пульта на Mac нет драйвера, который назвал бы его «Soundcraft USB Audio», как на Windows: он
    // называется сам и может назвать одну модель. Тогда его выдаёт она или изготовитель.
    let words = [wanted.as_str(), "ui24"];
    let words = &words[..if wanted == "soundcraft" { 2 } else { 1 }];
    let fits = |text: &str| {
        let text = text.to_lowercase();
        words.iter().any(|word| text.contains(word))
    };
    let cards: Vec<_> = cards().into_iter().map(|id| (id, device_name(id))).collect();
    let named = cards.iter().find(|(_, card)| fits(card));
    let made = || {
        cards
            .iter()
            .find(|(id, _)| maker(*id).is_some_and(|maker| fits(&maker)))
    };
    if let Some((id, _)) = named.or_else(made) {
        return Ok((*id, false));
    }
    Err(OpenError {
        code: "not-found",
        message: if name.is_empty() {
            "у macOS нет ни одного устройства вывода звука".into()
        } else {
            format!("звуковая карта «{name}» не найдена: пульт выключен или не подключён кабелем USB")
        },
        devices: cards.into_iter().map(|(_, card)| card).collect(),
    })
}

pub fn open(req: &OpenRequest, clock: Clock, console: Option<Console>) -> Result<Opened, OpenError> {
    own_notifications();
    let with_console = console.is_some();
    let (id, follow) = choose(req.device.as_deref())?;
    let name = device_name(id);
    let device_outs = outputs(id);
    // пульт отдаёт стерео; у карты с одним выходом (гарнитура) левый и правый складываются
    let channels = if with_console {
        device_outs.min(2)
    } else {
        device_outs.min(req.outs)
    };
    if !with_console {
        set_device_sample_rate(id, f64::from(req.rate))
            .map_err(|e| failed(&name, &format!("карта не приняла частоту {} Гц", req.rate), &e))?;
    }

    let mut unit = AudioUnit::new_uninitialized(IOType::HalOutput)
        .map_err(|e| failed(&name, "нет системного вывода звука", &e))?;
    unit.set_property(
        kAudioOutputUnitProperty_CurrentDevice,
        Scope::Global,
        Element::Output,
        Some(&id),
    )
    .map_err(|e| failed(&name, "карта не открылась", &e))?;
    let format = StreamFormat {
        sample_rate: f64::from(req.rate),
        sample_format: SampleFormat::F32,
        flags: LinearPcmFlags::IS_FLOAT | LinearPcmFlags::IS_PACKED,
        channels: channels as u32,
    };
    unit.set_stream_format(format, Scope::Input, Element::Output)
        .map_err(|e| failed(&name, "формат звука не принят", &e))?;
    // лучший пересчёт частоты; не умеет — играет со своим
    let _ = unit.set_property(
        kAudioUnitProperty_RenderQuality,
        Scope::Global,
        Element::Output,
        Some(&127u32),
    );
    let _ = unit.set_property(
        kAudioUnitProperty_MaximumFramesPerSlice,
        Scope::Global,
        Element::Output,
        Some(&MOST_FRAMES),
    );

    let device_rate = nominal_rate(id).unwrap_or(f64::from(req.rate));
    if let Some(frames) = req.buffer.or(with_console.then_some(HOME_BLOCK)) {
        set_buffer(
            &mut unit,
            id,
            f64::from(frames) * device_rate / f64::from(req.rate),
        );
    }
    // блок карты, пересчитанный в кадры песни
    let buffer = unit
        .get_property::<u32>(
            kAudioDevicePropertyBufferFrameSize,
            Scope::Global,
            Element::Output,
        )
        .ok()
        .map(|frames| (f64::from(frames) * f64::from(req.rate) / device_rate).round() as u32);
    let latency_ns = latency_ns(&unit, id, device_rate);

    let (source, controller, outs) = crate::device::source(req.rate, channels, console);
    let stats = Arc::new(AudioStats::default());
    let mut feed = Feed {
        scratch: vec![0.0; CHUNK * source.outs()],
        source,
        clock,
        stats: stats.clone(),
        channels,
        rate: u64::from(req.rate.max(1)),
        latency_ns,
        block_ns: u64::from(buffer.unwrap_or(0)) * 1_000_000_000 / u64::from(req.rate.max(1)),
        last_ns: None,
        last_host: 0,
        into_block_ns: 0,
    };
    unit.set_render_callback(move |args: Args<Interleaved<f32>>| {
        feed.fill(args.data.buffer, &args.time_stamp);
        Ok(())
    })
    .map_err(|e| failed(&name, "вывод звука не настроился", &e))?;

    let changes = Arc::new(AtomicU64::new(0));
    let mut listeners = Vec::new();
    for (object, selector) in [
        (id, kAudioDevicePropertyDeviceIsAlive),
        (id, kAudioDevicePropertyNominalSampleRate),
        (SYSTEM, kAudioHardwarePropertyDefaultOutputDevice),
    ] {
        listeners.extend(Listener::new(object, selector, &changes, |changes| changes));
    }
    // провалы звука macOS замечает сама
    listeners.extend(Listener::new(
        id,
        kAudioDeviceProcessorOverload,
        &stats,
        |stats| &stats.xruns,
    ));

    unit.initialize()
        .map_err(|e| failed(&name, "вывод звука не настроился", &e))?;
    unit.start()
        .map_err(|e| failed(&name, "поток не запустился", &e))?;

    let info = OpenInfo {
        host: HOST.into(),
        device: name.clone(),
        outs,
        device_outs,
        rate: req.rate,
        buffer,
        format: "f32".into(),
        manual: false,
        console: with_console,
    };
    Ok(Opened {
        device: Box::new(Output {
            _unit: unit,
            id,
            name,
            follow,
            rate: nominal_rate(id).unwrap_or(device_rate),
            changes,
            changes_seen: 0,
            checked: Instant::now(),
            _listeners: listeners,
        }),
        controller,
        info,
        stats,
    })
}

/// Длина блока карты в её кадрах, в пределах того, что карта умеет.
fn set_buffer(unit: &mut AudioUnit, id: AudioDeviceID, frames: f64) {
    let mut frames = frames.round().clamp(1.0, f64::from(MOST_FRAMES));
    if let Some(range) = property::<AudioValueRange>(
        id,
        kAudioDevicePropertyBufferFrameSizeRange,
        kAudioObjectPropertyScopeGlobal,
    ) {
        frames = frames.min(range.mMaximum).max(range.mMinimum);
    }
    let _ = unit.set_property(
        kAudioDevicePropertyBufferFrameSize,
        Scope::Global,
        Element::Output,
        Some(&(frames as u32)),
    );
}

/// Сколько звук идёт от карты до динамика: у наушников Bluetooth это десятые доли секунды.
fn latency_ns(unit: &AudioUnit, id: AudioDeviceID, rate: f64) -> u64 {
    let own: f64 = unit
        .get_property(kAudioUnitProperty_Latency, Scope::Global, Element::Output)
        .unwrap_or(0.0);
    let device: u32 = property(id, kAudioDevicePropertyLatency, kAudioObjectPropertyScopeOutput).unwrap_or(0);
    let stream: u32 = ids(id, kAudioDevicePropertyStreams, kAudioObjectPropertyScopeOutput)
        .first()
        .and_then(|&stream| {
            property(
                stream,
                kAudioStreamPropertyLatency,
                kAudioObjectPropertyScopeGlobal,
            )
        })
        .unwrap_or(0);
    let seconds = own + (f64::from(device) + f64::from(stream)) / rate.max(1.0);
    (seconds.clamp(0.0, 5.0) * 1e9) as u64
}

/// Отдаёт карте очередной блок. Живёт в звуковом потоке: ни ожиданий, ни выделения памяти.
struct Feed {
    source: Source,
    scratch: Vec<f32>,
    clock: Clock,
    stats: Arc<AudioStats>,
    /// Каналов в блоке карты.
    channels: usize,
    rate: u64,
    latency_ns: u64,
    /// Блок карты; при пересчёте частоты система просит его и частями.
    block_ns: u64,
    last_ns: Option<u64>,
    /// Время выхода блока у системы и сколько из этого блока уже отдано.
    last_host: u64,
    into_block_ns: u64,
}

impl Feed {
    fn fill(&mut self, data: &mut [f32], time: &AudioTimeStamp) {
        let stats = &self.stats;
        stats.thread.store(ThreadPriority::Realtime as u8, Relaxed);
        let now_ns = self.clock.now_ns();
        let frames = data.len() / self.channels;
        let part_ns = |frames: usize| frames as u64 * 1_000_000_000 / self.rate;
        let length_ns = part_ns(frames);

        // когда первый кадр блока выйдет из карты: время считает система
        let ahead_ns = if time.mFlags.contains(AudioTimeStampFlags::HostTimeValid) {
            if time.mHostTime == self.last_host {
                // вторая часть того же блока
            } else {
                self.last_host = time.mHostTime;
                self.into_block_ns = 0;
            }
            // SAFETY: обычные вызовы без указателей.
            let ticks = time
                .mHostTime
                .saturating_sub(unsafe { AudioGetCurrentHostTime() });
            let ahead = unsafe { AudioConvertHostTimeToNanos(ticks) } + self.into_block_ns;
            self.into_block_ns += length_ns;
            ahead
        } else {
            self.block_ns
        };
        // система ошиблась на секунды — не верим
        let delay_ns = ahead_ns.min(1_000_000_000) + self.latency_ns;

        stats.mark(
            &mut self.last_ns,
            now_ns,
            frames,
            length_ns.max(self.block_ns) * 2 + 2_000_000,
        );
        stats.latency_us.store(delay_ns / 1000, Relaxed);

        let mut playback_ns = now_ns + delay_ns;
        let outs = self.source.outs();
        let mono = self.channels == 1 && outs == 2;
        for part in data.chunks_mut(CHUNK * self.channels) {
            let part_frames = part.len() / self.channels;
            let mixed = &mut self.scratch[..part_frames * outs];
            self.source.render(mixed, playback_ns);
            if outs == self.channels {
                part.copy_from_slice(mixed);
            } else if mono {
                for (sample, from) in part.iter_mut().zip(mixed.chunks_exact(2)) {
                    *sample = (from[0] + from[1]) * 0.5;
                }
            } else {
                for (frame, from) in part.chunks_exact_mut(self.channels).zip(mixed.chunks_exact(outs)) {
                    for (i, sample) in frame.iter_mut().enumerate() {
                        *sample = from.get(i).copied().unwrap_or(0.0);
                    }
                }
            }
            playback_ns += part_ns(part_frames);
        }
        stats.rendered(self.clock.now_ns().saturating_sub(now_ns), length_ns);
    }
}

fn failed(name: &str, what: &str, error: &coreaudio::Error) -> OpenError {
    let status = error.as_os_status();
    let code = four_chars(status);
    let (kind, hint) = match code.as_deref() {
        // kAudioDevicePermissionsError: карту держит другая программа
        Some("!hog") => ("busy", ": карту заняла другая программа (закрой её)"),
        // kAudioHardwareBadDeviceError, kAudioHardwareBadObjectError
        Some("!dev" | "!obj") => ("not-found", ": устройство отключено"),
        // kAudioDeviceUnsupportedFormatError
        Some("!dat") => ("config", ": карта не принимает такие частоту или число выходов"),
        _ if matches!(error, coreaudio::Error::UnsupportedSampleRate) => {
            ("config", ": такой частоты у карты нет")
        }
        _ => ("device", ""),
    };
    let number = code.unwrap_or_else(|| status.to_string());
    OpenError::new(kind, format!("«{name}»: {what}{hint} ({number}: {error})"))
}

/// Код ошибки CoreAudio четырьмя буквами («!hog»), если это они.
fn four_chars(status: i32) -> Option<String> {
    let bytes = status.to_be_bytes();
    bytes
        .iter()
        .all(|b| (0x20..0x7f).contains(b))
        .then(|| bytes.iter().map(|&b| b as char).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use mixpilot_console::new_console;

    fn request(rate: u32, device: Option<&str>) -> OpenRequest {
        let mut req: OpenRequest = serde_json::from_str("{}").unwrap();
        req.host = HOST.into();
        req.rate = rate;
        req.outs = 2;
        req.device = device.map(str::to_string);
        req
    }

    #[test]
    fn error_codes_read_as_letters() {
        assert_eq!(four_chars(0x2168_6f67).as_deref(), Some("!hog"));
        assert_eq!(four_chars(-50), None);
    }

    #[test]
    fn a_missing_card_is_named_and_the_others_are_listed() {
        let e = open(
            &request(48_000, Some("нет такой карты")),
            Clock::new(),
            Some(new_console(48_000).0),
        )
        .err()
        .expect("такой карты быть не может");
        assert_eq!(e.code, "not-found");
        assert!(e.message.contains("нет такой карты"), "{}", e.message);
        assert_eq!(e.devices.len(), cards().len());
    }

    /// Тишина в карту по умолчанию: карта просит звук в темпе песни, и на своей частоте, и на
    /// чужой, которую пересчитывает система. В сборочной машине без звука проверять нечего.
    #[test]
    fn the_default_card_asks_for_sound_at_the_rate_of_the_song() {
        let Some(id) = default_output() else {
            println!("звуковой карты нет, проверять нечего");
            return;
        };
        let before = nominal_rate(id);
        for rate in [48_000u32, 44_100, 32_000] {
            let mut opened = open(&request(rate, None), Clock::new(), Some(new_console(rate).0))
                .unwrap_or_else(|e| panic!("{rate} Гц: {}: {}", e.code, e.message));
            assert_eq!((opened.info.host.as_str(), opened.info.rate), (HOST, rate));
            assert!(opened.info.console && opened.info.outs == mixpilot_console::CHANNELS);
            let count = || {
                let stats = &opened.stats;
                (stats.callbacks.load(Relaxed), Instant::now())
            };
            std::thread::sleep(Duration::from_millis(300));
            let (first, from) = count();
            std::thread::sleep(Duration::from_millis(1000));
            let (last, to) = count();
            assert!(last > first, "{rate} Гц: карта не просит звук");
            let buffer = f64::from(opened.info.buffer.expect("длина блока известна"));
            let per_second = (last - first) as f64 / (to - from).as_secs_f64();
            println!(
                "{rate} Гц: блок {buffer} кадров, {per_second:.1} запросов в секунду, задержка {} мкс",
                opened.stats.latency_us.load(Relaxed)
            );
            assert!(
                buffer / f64::from(rate) < 0.02,
                "{rate} Гц: блок {buffer} кадров, ручки пульта слышно с опозданием"
            );
            // система просит блок целиком или двумя частями
            let expected = f64::from(rate) / buffer;
            assert!(
                per_second > expected * 0.8 && per_second < expected * 2.6,
                "{rate} Гц: {per_second} запросов в секунду, ждали около {expected}"
            );
            assert_eq!(opened.stats.thread.load(Relaxed), ThreadPriority::Realtime as u8);
            assert_eq!(opened.device.check(), None, "{rate} Гц: карта на месте");
        }
        assert_eq!(nominal_rate(id), before, "дома частоту карты не меняем");
    }
}
