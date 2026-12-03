//! Кадры из Windows Media Foundation: Source Reader читает файл или адрес `http://`, системный
//! декодер расшифровывает H.264, обработчик видео той же системы переводит цвет в RGB и уменьшает
//! кадр. Окну остаётся переставить байты из BGRA в RGBA. Если перевести цвет система не может
//! (так бывает в Wine), кадр приходит в YUV, и цвет считает [`crate::yuv`].
//!
//! Библиотеки Media Foundation программа берёт сама, когда открывает первое видео, а не при
//! запуске: в Windows N без Media Feature Pack их нет, и окно должно открываться и там — только
//! без видео.

use crate::yuv::{self, Matrix, Planes};
use crate::{fit, Frame, Source};
use std::ffi::c_void;
use std::sync::OnceLock;
use windows::core::{s, w, Interface, GUID, HRESULT, HSTRING, PCSTR, PCWSTR};
use windows::Win32::Foundation::{E_POINTER, HMODULE};
use windows::Win32::Media::MediaFoundation::{
    IMF2DBuffer, IMFAttributes, IMFMediaBuffer, IMFMediaType, IMFSample, IMFSourceReader, MFMediaType_Video,
    MFNominalRange_0_255, MFVideoFormat_I420, MFVideoFormat_NV12, MFVideoFormat_RGB32,
    MFVideoInterlace_Progressive, MFVideoTransferMatrix_BT601, MFVideoTransferMatrix_BT709, MFSTARTUP_FULL,
    MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE,
    MF_MT_MINIMUM_DISPLAY_APERTURE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE, MF_MT_VIDEO_NOMINAL_RANGE,
    MF_MT_YUV_MATRIX, MF_PD_DURATION, MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED,
    MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READER_ALL_STREAMS,
    MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
    MF_SOURCE_READER_MEDIASOURCE, MF_VERSION,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
/// Время Media Foundation — в сотнях наносекунд.
const TICKS: f64 = 10_000_000.0;
/// Почему видео нет, если нет самой Media Foundation.
const NO_MEDIA_FOUNDATION: &str =
    "в этой Windows нет Media Foundation (в выпусках Windows N её ставит Media Feature Pack)";

/// Функции Media Foundation из системных библиотек `mfplat.dll` и `mfreadwrite.dll`.
struct Api {
    startup: unsafe extern "system" fn(u32, u32) -> HRESULT,
    shutdown: unsafe extern "system" fn() -> HRESULT,
    create_attributes: unsafe extern "system" fn(*mut *mut c_void, u32) -> HRESULT,
    create_media_type: unsafe extern "system" fn(*mut *mut c_void) -> HRESULT,
    create_reader: unsafe extern "system" fn(PCWSTR, *mut c_void, *mut *mut c_void) -> HRESULT,
}

/// Media Foundation этой Windows: библиотеки загружаются при первом видео и остаются до конца.
fn api() -> Result<&'static Api, String> {
    static API: OnceLock<Result<Api, String>> = OnceLock::new();
    API.get_or_init(|| unsafe { load() })
        .as_ref()
        .map_err(Clone::clone)
}

unsafe fn load() -> Result<Api, String> {
    let library = |name: PCWSTR| {
        unsafe { LoadLibraryExW(name, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
            .map_err(|_| NO_MEDIA_FOUNDATION.to_string())
    };
    let plat = library(w!("mfplat.dll"))?;
    let read = library(w!("mfreadwrite.dll"))?;
    unsafe {
        Ok(Api {
            startup: function(plat, s!("MFStartup"))?,
            shutdown: function(plat, s!("MFShutdown"))?,
            create_attributes: function(plat, s!("MFCreateAttributes"))?,
            create_media_type: function(plat, s!("MFCreateMediaType"))?,
            create_reader: function(read, s!("MFCreateSourceReaderFromURL"))?,
        })
    }
}

/// Функция `name` библиотеки `module`. `F` — указатель на функцию с её подписью.
unsafe fn function<F: Copy>(module: HMODULE, name: PCSTR) -> Result<F, String> {
    let Some(found) = (unsafe { GetProcAddress(module, name) }) else {
        let name = unsafe { String::from_utf8_lossy(name.as_bytes()).into_owned() };
        return Err(format!("в Media Foundation этой Windows нет {name}"));
    };
    assert_eq!(size_of::<F>(), size_of_val(&found), "указатель на функцию");
    Ok(unsafe { std::mem::transmute_copy::<_, F>(&found) })
}

/// Новый объект COM от функции Media Foundation; пустой указатель вместо объекта — тоже ошибка.
unsafe fn take<T: Interface>(result: HRESULT, raw: *mut c_void) -> windows::core::Result<T> {
    result.ok()?;
    if raw.is_null() {
        return Err(E_POINTER.into());
    }
    Ok(unsafe { T::from_raw(raw) })
}

impl Api {
    unsafe fn attributes(&self, size: u32) -> windows::core::Result<IMFAttributes> {
        let mut raw = std::ptr::null_mut();
        unsafe { take((self.create_attributes)(&mut raw, size), raw) }
    }

    unsafe fn media_type(&self) -> windows::core::Result<IMFMediaType> {
        let mut raw = std::ptr::null_mut();
        unsafe { take((self.create_media_type)(&mut raw), raw) }
    }

    unsafe fn reader(&self, url: &str, attributes: &IMFAttributes) -> windows::core::Result<IMFSourceReader> {
        let url = HSTRING::from(url);
        let mut raw = std::ptr::null_mut();
        unsafe {
            take(
                (self.create_reader)(PCWSTR(url.as_ptr()), attributes.as_raw(), &mut raw),
                raw,
            )
        }
    }
}

/// COM и Media Foundation на этом потоке; снимаются, когда источника больше нет.
struct Started {
    api: &'static Api,
}

impl Started {
    fn new() -> Result<Started, String> {
        let api = api()?;
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED)
                .ok()
                .map_err(failed("COM не запустился"))?;
            if let Err(e) = (api.startup)(MF_VERSION, MFSTARTUP_FULL).ok() {
                CoUninitialize();
                return Err(failed("Media Foundation не запустилась")(e));
            }
        }
        Ok(Started { api })
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        unsafe {
            let _ = (self.api.shutdown)();
            CoUninitialize();
        }
    }
}

/// В каком виде кадры приходят от читателя.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Pixels {
    /// BGRX, цвет перевела система.
    Rgb32,
    /// YUV 4:2:0, цвет переводим сами.
    Yuv(Planes),
}

/// Раскладка кадра в буфере декодера.
#[derive(Debug, Clone, Copy)]
struct Layout {
    pixels: Pixels,
    /// Строк в буфере.
    rows: u32,
    /// Шаг строки, байт; меньше нуля — строки снизу вверх (бывает у RGB).
    stride: i32,
    /// Видимая часть кадра: левый верхний угол, ширина, высота.
    visible: (u32, u32, u32, u32),
    matrix: Matrix,
    full_range: bool,
}

pub struct MfSource {
    // порядок полей — порядок освобождения: сначала читатель, потом Media Foundation
    reader: IMFSourceReader,
    layout: Layout,
    duration: Option<f64>,
    _started: Started,
}

fn failed(what: &str) -> impl Fn(windows::core::Error) -> String + '_ {
    move |e| {
        let why = e.message();
        let code = e.code().0 as u32;
        if why.trim().is_empty() {
            format!("{what} (ошибка {code:#010x})")
        } else {
            format!("{what}: {} (ошибка {code:#010x})", why.trim())
        }
    }
}

fn unpack(size: u64) -> (u32, u32) {
    ((size >> 32) as u32, size as u32)
}

fn pack((w, h): (u32, u32)) -> u64 {
    (u64::from(w) << 32) | u64::from(h)
}

/// Формат кадров, который просим у читателя: `subtype`, а для RGB — размер `size` и остальное
/// как у самого видео.
unsafe fn output_type(
    api: &Api,
    native: &IMFMediaType,
    subtype: &GUID,
    size: Option<(u32, u32)>,
) -> windows::core::Result<IMFMediaType> {
    unsafe {
        let output = api.media_type()?;
        output.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        output.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        if let Some(size) = size {
            output.SetUINT64(&MF_MT_FRAME_SIZE, pack(size))?;
            // частота кадров и форма точки — как у видео, кадр целиком, не через строку
            for key in [MF_MT_FRAME_RATE, MF_MT_PIXEL_ASPECT_RATIO] {
                if let Ok(value) = native.GetUINT64(&key) {
                    output.SetUINT64(&key, value)?;
                }
            }
            output.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        }
        Ok(output)
    }
}

impl MfSource {
    /// Открыть видео. Кадры крупнее `largest` уменьшает обработчик видео Windows.
    pub fn open(url: &str, largest: (u32, u32)) -> Result<MfSource, String> {
        let started = Started::new()?;
        let api = started.api;
        unsafe {
            let attributes = api.attributes(1).map_err(failed("атрибуты"))?;
            attributes
                .SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)
                .map_err(failed("обработка видео"))?;
            let reader = api
                .reader(url, &attributes)
                .map_err(failed("видео не открылось"))?;
            reader
                .SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)
                .map_err(failed("дорожки"))?;
            reader
                .SetStreamSelection(VIDEO, true)
                .map_err(failed("в файле нет видео"))?;
            let native = reader
                .GetNativeMediaType(VIDEO, 0)
                .map_err(failed("формат видео"))?;
            let size = unpack(
                native
                    .GetUINT64(&MF_MT_FRAME_SIZE)
                    .map_err(failed("размер кадра"))?,
            );
            let smaller = fit(size, largest);
            // по очереди: RGB уменьшенный, RGB как есть, YUV двух раскладок
            let mut attempts = vec![(MFVideoFormat_RGB32, Some(smaller))];
            if smaller != size {
                attempts.push((MFVideoFormat_RGB32, Some(size)));
            }
            attempts.push((MFVideoFormat_NV12, None));
            attempts.push((MFVideoFormat_I420, None));
            let mut refused = None;
            for (subtype, size) in attempts {
                let set = output_type(api, &native, &subtype, size)
                    .and_then(|output| reader.SetCurrentMediaType(VIDEO, None, &output));
                match set {
                    Ok(()) => {
                        refused = None;
                        break;
                    }
                    Err(e) => refused = Some(e),
                }
            }
            if let Some(e) = refused {
                return Err(failed("нет декодера для этого видео (нужен H.264)")(
                    e,
                ));
            }
            let duration = reader
                .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
                .ok()
                .and_then(|value: PROPVARIANT| u64::try_from(&value).ok())
                .map(|ticks| ticks as f64 / TICKS);
            let layout = layout(&reader)?;
            Ok(MfSource {
                reader,
                layout,
                duration,
                _started: started,
            })
        }
    }

    /// Точки видимой части кадра в RGBA.
    fn pixels(&self, buffer: &IMFMediaBuffer) -> Result<Vec<u8>, String> {
        let layout = self.layout;
        unsafe {
            if let Ok(plane) = buffer.cast::<IMF2DBuffer>() {
                let mut scan0 = std::ptr::null_mut();
                let mut pitch = 0i32;
                plane.Lock2D(&mut scan0, &mut pitch).map_err(failed("кадр"))?;
                let length = plane.GetContiguousLength().unwrap_or(0) as usize;
                let rgba = convert(scan0, pitch, length, &layout);
                let _ = plane.Unlock2D();
                rgba
            } else {
                let mut data = std::ptr::null_mut();
                let mut length = 0u32;
                buffer
                    .Lock(&mut data, None, Some(&mut length as *mut u32))
                    .map_err(failed("кадр"))?;
                // строки снизу вверх: верхняя строка картинки — последняя в буфере
                let rows = layout.rows as usize;
                let scan0 = if layout.stride < 0 {
                    data.add(layout.stride.unsigned_abs() as usize * rows.saturating_sub(1))
                } else {
                    data
                };
                let rgba = convert(scan0, layout.stride, length as usize, &layout);
                let _ = buffer.Unlock();
                rgba
            }
        }
    }
}

/// Раскладка кадров, которые отдаёт читатель сейчас.
fn layout(reader: &IMFSourceReader) -> Result<Layout, String> {
    unsafe {
        let current = reader
            .GetCurrentMediaType(VIDEO)
            .map_err(failed("формат кадра"))?;
        let subtype = current.GetGUID(&MF_MT_SUBTYPE).map_err(failed("формат кадра"))?;
        let pixels = if subtype == MFVideoFormat_RGB32 {
            Pixels::Rgb32
        } else if subtype == MFVideoFormat_NV12 {
            Pixels::Yuv(Planes::Nv12)
        } else if subtype == MFVideoFormat_I420 {
            Pixels::Yuv(Planes::I420)
        } else {
            return Err(format!("непонятный формат кадра {subtype:?}"));
        };
        let (width, rows) = unpack(
            current
                .GetUINT64(&MF_MT_FRAME_SIZE)
                .map_err(failed("размер кадра"))?,
        );
        if width == 0 || rows == 0 {
            return Err("размер кадра: пусто".into());
        }
        let bytes = if pixels == Pixels::Rgb32 { 4 } else { 1 };
        let stride = current
            .GetUINT32(&MF_MT_DEFAULT_STRIDE)
            .map(|stride| stride as i32)
            .unwrap_or((width * bytes) as i32);
        // видимая часть: у декодера H.264 кадр 1080 строк лежит в буфере на 1088
        let mut visible = (0, 0, width, rows);
        let mut area = [0u8; 16];
        if current
            .GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut area, None)
            .is_ok()
        {
            let x = i16::from_le_bytes([area[2], area[3]]).max(0) as u32;
            let y = i16::from_le_bytes([area[6], area[7]]).max(0) as u32;
            let w = i32::from_le_bytes(area[8..12].try_into().unwrap_or_default()).max(0) as u32;
            let h = i32::from_le_bytes(area[12..16].try_into().unwrap_or_default()).max(0) as u32;
            if w > 0 && h > 0 && x + w <= width && y + h <= rows {
                visible = (x, y, w, h);
            }
        }
        let matrix = match current.GetUINT32(&MF_MT_YUV_MATRIX) {
            Ok(m) if m == MFVideoTransferMatrix_BT601.0 as u32 => Matrix::Bt601,
            Ok(m) if m == MFVideoTransferMatrix_BT709.0 as u32 => Matrix::Bt709,
            _ if visible.3 >= 720 => Matrix::Bt709,
            _ => Matrix::Bt601,
        };
        let full_range =
            current.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE).ok() == Some(MFNominalRange_0_255.0 as u32);
        Ok(Layout {
            pixels,
            rows,
            stride,
            visible,
            matrix,
            full_range,
        })
    }
}

/// Перевести кадр из буфера (`scan0` — верхняя строка, `pitch` — шаг строки, `length` — сколько
/// байт доступно от начала буфера) в RGBA видимой части.
///
/// # Safety
/// `scan0` указывает внутрь заблокированного буфера декодера.
unsafe fn convert(scan0: *const u8, pitch: i32, length: usize, layout: &Layout) -> Result<Vec<u8>, String> {
    let (x0, y0, w, h) = layout.visible;
    let (x0, y0, w, h) = (x0 as usize, y0 as usize, w as usize, h as usize);
    let rows = layout.rows as usize;
    let row = pitch.unsigned_abs() as usize;
    match layout.pixels {
        Pixels::Rgb32 => {
            if row < (x0 + w) * 4 || y0 + h > rows || (length != 0 && row * rows > length) {
                return Err(format!(
                    "кадр: строка {pitch} байт, {length} байт на {w}×{h} точек"
                ));
            }
            let mut rgba = vec![0u8; w * h * 4];
            for (y, out) in rgba.chunks_exact_mut(w * 4).enumerate() {
                let line = unsafe {
                    std::slice::from_raw_parts(
                        scan0.offset((y0 + y) as isize * pitch as isize).add(x0 * 4),
                        w * 4,
                    )
                };
                for (dst, src) in out.chunks_exact_mut(4).zip(line.chunks_exact(4)) {
                    dst[0] = src[2];
                    dst[1] = src[1];
                    dst[2] = src[0];
                    dst[3] = 255;
                }
            }
            Ok(rgba)
        }
        Pixels::Yuv(planes) => {
            let yuv_layout = yuv::Layout {
                planes,
                stride: row,
                rows,
                visible: (x0, y0, w, h),
                matrix: layout.matrix,
                full_range: layout.full_range,
            };
            if pitch <= 0 || (length != 0 && yuv_layout.bytes() > length) {
                return Err(format!(
                    "кадр YUV: строка {pitch} байт, {length} байт на {w}×{h} точек"
                ));
            }
            let data = unsafe { std::slice::from_raw_parts(scan0, yuv_layout.bytes()) };
            yuv::to_rgba(data, &yuv_layout).ok_or_else(|| format!("кадр YUV: {w}×{h} не помещается в буфер"))
        }
    }
}

impl Source for MfSource {
    fn size(&self) -> (u32, u32) {
        (self.layout.visible.2, self.layout.visible.3)
    }

    fn duration(&self) -> Option<f64> {
        self.duration
    }

    fn seek(&mut self, time: f64) -> Result<(), String> {
        let position = PROPVARIANT::from((time.max(0.0) * TICKS) as i64);
        unsafe { self.reader.SetCurrentPosition(&GUID::zeroed(), &position) }
            .map_err(failed("перемотка видео"))
    }

    fn next(&mut self) -> Result<Option<Frame>, String> {
        loop {
            let mut flags = 0u32;
            let mut time = 0i64;
            let mut sample: Option<IMFSample> = None;
            unsafe {
                self.reader.ReadSample(
                    VIDEO,
                    0,
                    None,
                    Some(&mut flags as *mut u32),
                    Some(&mut time as *mut i64),
                    Some(&mut sample as *mut Option<IMFSample>),
                )
            }
            .map_err(failed("кадр не расшифровался"))?;
            if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                self.layout = layout(&self.reader)?;
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Ok(None);
            }
            // пропуск в потоке: кадра нет, читаем дальше
            let Some(sample) = sample else { continue };
            let buffer = unsafe { sample.ConvertToContiguousBuffer() }.map_err(failed("кадр"))?;
            let rgba = self.pixels(&buffer)?;
            let (width, height) = self.size();
            return Ok(Some(Frame {
                time: time as f64 / TICKS,
                width,
                height,
                rgba,
            }));
        }
    }
}
