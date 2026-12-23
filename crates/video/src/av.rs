//! Кадры из AVFoundation: `AVAssetReader` читает файл, системный декодер расшифровывает H.264, та же
//! система переводит цвет в RGB и уменьшает кадр. Окну остаётся переставить байты из BGRA в RGBA.
//!
//! Читатель AVFoundation открывает только файлы на этом Mac, не адреса `http://`. Он идёт вперёд и
//! назад не возвращается, поэтому на каждую перемотку заводится новый: файл уже разобран, и это
//! занимает миллисекунды.

use crate::{fit, rgba_from_bgra, Frame, Source};
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::AnyObject;
use objc2_av_foundation::{
    AVAssetReader, AVAssetReaderStatus, AVAssetReaderTrackOutput, AVAssetTrack, AVMediaTypeVideo, AVURLAsset,
};
use objc2_core_foundation::CFString;
use objc2_core_media::{kCMTimePositiveInfinity, CMTime, CMTimeRange};
use objc2_core_video::{
    kCVPixelBufferHeightKey, kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferWidthKey,
    kCVPixelFormatType_32BGRA, kCVReturnSuccess, CVPixelBuffer, CVPixelBufferGetBaseAddress,
    CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight, CVPixelBufferGetPixelFormatType,
    CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferUnlockBaseAddress,
};
use objc2_foundation::{NSDictionary, NSError, NSNumber, NSString, NSURL};
use std::path::Path;

/// Насколько раньше нужного времени читать после перемотки, с. Кадр, который начался чуть раньше и
/// ещё на экране, читатель к своему отрезку не относит, а он-то и нужен.
const EARLIER: f64 = 0.2;
/// Долей в секунде у времени, которое просим: в такую сетку точно ложатся 24, 25, 30, 50 и 60 кадров.
const TIMESCALE: i32 = 90_000;

type Settings = NSDictionary<NSString, AnyObject>;

pub struct AvSource {
    asset: Retained<AVURLAsset>,
    track: Retained<AVAssetTrack>,
    /// В каком виде отдавать кадры: цвет и размер.
    settings: Retained<Settings>,
    size: (u32, u32),
    duration: Option<f64>,
    reading: Reading,
}

/// Чтение от одной перемотки до следующей.
struct Reading {
    reader: Retained<AVAssetReader>,
    output: Retained<AVAssetReaderTrackOutput>,
}

impl Drop for Reading {
    fn drop(&mut self) {
        // SAFETY: читатель жив; остановить можно и того, кто дочитал.
        unsafe { self.reader.cancelReading() };
    }
}

/// Ошибка системы словами: что делали и что она ответила.
fn failed(what: &str, error: Option<Retained<NSError>>) -> String {
    match error {
        Some(error) => format!(
            "{what}: {} (ошибка {})",
            error.localizedDescription(),
            error.code()
        ),
        None => what.to_string(),
    }
}

/// Ключ настроек кадра. Строки CoreFoundation и Foundation — одни и те же предметы.
fn key(name: &'static CFString) -> &'static NSString {
    // SAFETY: CFString и NSString взаимозаменяемы без преобразования (toll-free bridging), строка
    // живёт до конца программы.
    unsafe { &*std::ptr::from_ref(name).cast() }
}

/// Кадры в BGRA размером `size`.
fn settings(size: (u32, u32)) -> Retained<Settings> {
    // SAFETY: ключи — постоянные строки системы.
    let keys = unsafe {
        [
            key(kCVPixelBufferPixelFormatTypeKey),
            key(kCVPixelBufferWidthKey),
            key(kCVPixelBufferHeightKey),
        ]
    };
    let values =
        [kCVPixelFormatType_32BGRA, size.0, size.1].map(|value| NSNumber::new_u32(value).into_super());
    NSDictionary::from_retained_objects(&keys, &values.map(|value| value.into_super().into()))
}

impl AvSource {
    /// Открыть видео из файла. Кадры крупнее `largest` уменьшает система.
    pub fn open(path: &str, largest: (u32, u32)) -> Result<AvSource, String> {
        if !Path::new(path).is_file() {
            return Err(format!("на диске нет файла {path}"));
        }
        // SAFETY: предметы AVFoundation живут, пока их держат, и все вызовы идут из одного потока —
        // того, где живёт источник.
        autoreleasepool(|_| unsafe {
            let url = NSURL::fileURLWithPath(&NSString::from_str(path));
            let asset = AVURLAsset::URLAssetWithURL_options(&url, None);
            let video = AVMediaTypeVideo.ok_or("в этой macOS нет AVFoundation")?;
            // замена этому вызову отвечает потом, а здесь ждать можно: файл рядом, поток — видео
            #[allow(deprecated)]
            let tracks = asset.tracksWithMediaType(video);
            let track = tracks.firstObject().ok_or("в файле нет видео")?;
            let natural = track.naturalSize();
            let size = fit(
                (natural.width.round() as u32, natural.height.round() as u32),
                largest,
            );
            if size.0 == 0 || size.1 == 0 {
                return Err("размер кадра: пусто".into());
            }
            let settings = settings(size);
            let duration = asset.duration().seconds();
            let reading = read(&asset, &track, &settings, 0.0)?;
            Ok(AvSource {
                asset,
                track,
                settings,
                size,
                duration: duration.is_finite().then_some(duration),
                reading,
            })
        })
    }
}

/// Начать читать кадры с времени `from`.
///
/// # Safety
/// Дорожка — из этого же файла.
unsafe fn read(
    asset: &AVURLAsset,
    track: &AVAssetTrack,
    settings: &Settings,
    from: f64,
) -> Result<Reading, String> {
    // SAFETY: настройки читателя задаются до начала чтения, вызовы из одного потока.
    unsafe {
        let reader = AVAssetReader::assetReaderWithAsset_error(asset)
            .map_err(|error| failed("видео не открылось", Some(error)))?;
        let output =
            AVAssetReaderTrackOutput::assetReaderTrackOutputWithTrack_outputSettings(track, Some(settings));
        // кадр переводим в свою память сразу, запасная копия от системы не нужна
        output.setAlwaysCopiesSampleData(false);
        if !reader.canAddOutput(&output) {
            return Err("нет декодера для этого видео (нужен H.264)".into());
        }
        reader.addOutput(&output);
        reader.setTimeRange(CMTimeRange {
            start: CMTime::with_seconds(from.max(0.0), TIMESCALE),
            duration: kCMTimePositiveInfinity,
        });
        if !reader.startReading() {
            return Err(failed(
                "нет декодера для этого видео (нужен H.264)",
                reader.error(),
            ));
        }
        Ok(Reading { reader, output })
    }
}

/// Точки кадра в RGBA: ширина, высота и сами точки.
fn pixels(image: &CVPixelBuffer) -> Result<(u32, u32, Vec<u8>), String> {
    if CVPixelBufferGetPixelFormatType(image) != kCVPixelFormatType_32BGRA {
        return Err("кадр пришёл в непонятном виде".into());
    }
    let (width, height) = (CVPixelBufferGetWidth(image), CVPixelBufferGetHeight(image));
    // SAFETY: замок снимается ниже, с теми же флагами.
    if unsafe { CVPixelBufferLockBaseAddress(image, CVPixelBufferLockFlags::ReadOnly) } != kCVReturnSuccess {
        return Err("кадр не читается из памяти".into());
    }
    let data = CVPixelBufferGetBaseAddress(image).cast::<u8>().cast_const();
    let stride = CVPixelBufferGetBytesPerRow(image);
    let whole = !data.is_null() && width > 0 && stride >= width * 4;
    let mut rgba = vec![0; width * height * 4];
    if whole {
        for (y, row) in rgba.chunks_exact_mut(width * 4).enumerate() {
            // SAFETY: в запертом кадре `height` строк по `stride` байт, строка не короче `width` точек.
            let line = unsafe { std::slice::from_raw_parts(data.add(y * stride), width * 4) };
            rgba_from_bgra(row, line);
        }
    }
    // SAFETY: замок поставлен выше.
    unsafe { CVPixelBufferUnlockBaseAddress(image, CVPixelBufferLockFlags::ReadOnly) };
    if !whole {
        return Err(format!("кадр: строка {stride} байт на {width}×{height} точек"));
    }
    Ok((width as u32, height as u32, rgba))
}

impl Source for AvSource {
    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn duration(&self) -> Option<f64> {
        self.duration
    }

    fn seek(&mut self, time: f64) -> Result<(), String> {
        // SAFETY: дорожка и файл свои.
        self.reading =
            autoreleasepool(|_| unsafe { read(&self.asset, &self.track, &self.settings, time - EARLIER) })?;
        Ok(())
    }

    fn next(&mut self) -> Result<Option<Frame>, String> {
        let Reading { reader, output } = &self.reading;
        // SAFETY: читатель и его выход живы, вызовы из одного потока.
        autoreleasepool(|_| unsafe {
            loop {
                let Some(sample) = output.copyNextSampleBuffer() else {
                    return match reader.status() {
                        AVAssetReaderStatus::Failed => Err(failed("кадр не расшифровался", reader.error())),
                        _ => Ok(None),
                    };
                };
                let time = sample.presentation_time_stamp().seconds();
                // отметка в потоке без картинки: читаем дальше
                let (Some(image), true) = (sample.image_buffer(), time.is_finite()) else {
                    continue;
                };
                let (width, height, rgba) = pixels(&image)?;
                return Ok(Some(Frame {
                    time,
                    width,
                    height,
                    rgba,
                }));
            }
        })
    }
}
