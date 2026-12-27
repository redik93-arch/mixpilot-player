//! Файл со звуком, который читается подряд, от начала до конца.

use crate::sys;
use std::ffi::{c_char, c_int, c_void, CString};
use std::fmt;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::ptr::NonNull;

/// Почему звук не прочитался.
#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    /// Файл не похож ни на звук, ни на видео.
    NotSound,
    /// Файл понятен, но звука в нём нет: видео без звука, картинка.
    NoSound,
    /// Звук сжат тем, чего Studio не знает. Внутри — как этот способ называет FFmpeg, если знает.
    NoDecoder(String),
    /// Покупка с защитой от копирования.
    Protected,
    /// Звук есть, но не распаковывается.
    Damaged,
    NoMemory,
    /// Распаковку остановили.
    Stopped,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => match e.kind() {
                io::ErrorKind::NotFound => f.write_str("файла нет на месте"),
                io::ErrorKind::PermissionDenied => f.write_str("нет доступа к файлу"),
                io::ErrorKind::StorageFull => f.write_str("на диске кончилось место"),
                _ => write!(f, "{e}"),
            },
            Error::NotSound => f.write_str("это не звук и не видео, или файл испорчен"),
            Error::NoSound => f.write_str("в файле нет звука"),
            Error::NoDecoder(codec) if codec.is_empty() => {
                f.write_str("звук в файле сжат способом, которого Studio не знает")
            }
            Error::NoDecoder(codec) => {
                write!(f, "звук в файле сжат способом «{codec}», а его Studio не знает")
            }
            Error::Protected => {
                f.write_str("файл защищён от копирования: его открывает только магазин, где он куплен")
            }
            Error::Damaged => f.write_str("звук в файле испорчен и не читается"),
            Error::NoMemory => f.write_str("не хватило памяти"),
            Error::Stopped => f.write_str("распаковка остановлена"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

/// Какой в файле звук.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    /// Каким звук отдаётся: частота, каналы, сколько битов в сэмпле.
    pub rate: u32,
    pub channels: u16,
    pub bits: u16,
    /// Каким он лежит в файле. Отличается, когда каналов больше двух (они сведены в стерео) или частота
    /// выше 192 кГц.
    pub file_rate: u32,
    pub file_channels: u16,
    /// Кадров по заголовку файла: настоящая длина видна, только когда он прочитан.
    pub frames: Option<u64>,
    /// Как файл и способ сжатия называет FFmpeg: «mp3», «aac».
    pub container: String,
    pub codec: String,
}

impl Info {
    /// Байтов в одном кадре: по сэмплу на канал.
    pub fn frame_bytes(&self) -> u64 {
        u64::from(self.channels) * u64::from(self.bits / 8)
    }
}

/// Кусок звука: кадры подряд, в каждом по сэмплу на канал. Целые числа — те же, что в файле.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Samples<'a> {
    I16(&'a [i16]),
    /// 24 бита в старших разрядах.
    I24(&'a [i32]),
    F32(&'a [f32]),
}

/// То, из чего прослойка читает байты.
struct Source {
    file: File,
    size: u64,
    /// Докуда файл прочитан.
    at: u64,
    error: Option<io::Error>,
}

/// Файл, открытый на чтение звука.
pub struct Sound {
    raw: NonNull<sys::MpSound>,
    /// Живёт столько же, сколько `raw`: прослойка помнит его адрес.
    source: NonNull<Source>,
    info: Info,
    samples: i32,
}

// SAFETY: прослойка ничего не держит за потоком, который открыл файл, а `&mut self` у чтения не даёт
// двум потокам звать её сразу
unsafe impl Send for Sound {}

extern "C" fn read(file: *mut c_void, buffer: *mut u8, size: c_int) -> c_int {
    // SAFETY: `file` — это `Source`, который `Sound` держит живым; `buffer` на `size` байтов дал FFmpeg
    let (source, buffer) = unsafe {
        (
            &mut *file.cast::<Source>(),
            std::slice::from_raw_parts_mut(buffer, usize::try_from(size).unwrap_or(0)),
        )
    };
    loop {
        match source.file.read(buffer) {
            Ok(got) => {
                source.at += got as u64;
                return got as c_int;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => {
                source.error = Some(e);
                return -1;
            }
        }
    }
}

extern "C" fn seek(file: *mut c_void, offset: i64) -> i64 {
    // SAFETY: как в `read`
    let source = unsafe { &mut *file.cast::<Source>() };
    // испорченный файл просит место далеко за своим концом: дальше конца всё равно читать нечего, а
    // система на такую просьбу ответила бы ошибкой диска
    let offset = u64::try_from(offset).unwrap_or(0).min(source.size);
    match source.file.seek(SeekFrom::Start(offset)) {
        Ok(at) => {
            source.at = at;
            at as i64
        }
        Err(e) => {
            source.error = Some(e);
            -1
        }
    }
}

extern "C" fn size(file: *mut c_void) -> i64 {
    // SAFETY: как в `read`
    unsafe { (*file.cast::<Source>()).size as i64 }
}

fn text(chars: &[c_char]) -> String {
    let bytes: Vec<u8> = chars.iter().map(|c| *c as u8).take_while(|b| *b != 0).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

impl Sound {
    pub fn open(path: &Path) -> Result<Sound, Error> {
        let file = File::open(path)?;
        let meta = file.metadata()?;
        if meta.is_dir() {
            return Err(Error::NotSound);
        }
        // по расширению узнаются форматы без подписи в начале файла
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let name = CString::new(name.as_bytes()).unwrap_or_default();
        let source = NonNull::from(Box::leak(Box::new(Source {
            file,
            size: meta.len(),
            at: 0,
            error: None,
        })));
        let mut raw = std::ptr::null_mut();
        let mut info = sys::MpInfo {
            rate: 0,
            channels: 0,
            samples: 0,
            file_rate: 0,
            file_channels: 0,
            frames: 0,
            container: [0; 32],
            codec: [0; 32],
        };
        // SAFETY: `source` живёт, пока жив `Sound`, имя кончается нулём, `raw` и `info` — свои
        let code = unsafe {
            sys::mp_sound_open(
                source.as_ptr().cast(),
                read,
                seek,
                size,
                name.as_ptr(),
                &mut raw,
                &mut info,
            )
        };
        let Some(raw) = NonNull::new(raw).filter(|_| code == sys::OK) else {
            // SAFETY: прослойка файл уже закрыла, адреса `source` больше никто не помнит
            let mut source = unsafe { Box::from_raw(source.as_ptr()) };
            return Err(why(code, source.error.take(), text(&info.codec)));
        };
        let samples = info.samples;
        Ok(Sound {
            raw,
            source,
            samples,
            info: Info {
                rate: info.rate as u32,
                channels: info.channels as u16,
                bits: match samples {
                    sys::S16 => 16,
                    sys::S24 => 24,
                    _ => 32,
                },
                file_rate: info.file_rate as u32,
                file_channels: info.file_channels as u16,
                frames: u64::try_from(info.frames).ok(),
                container: text(&info.container),
                codec: text(&info.codec),
            },
        })
    }

    pub fn info(&self) -> &Info {
        &self.info
    }

    /// Следующий кусок. `None` — звук кончился.
    pub fn read_next(&mut self) -> Result<Option<Samples<'_>>, Error> {
        let mut data = std::ptr::null();
        // SAFETY: `raw` открыт, `&mut self` — другого вызова в это время нет
        let frames = unsafe { sys::mp_sound_next(self.raw.as_ptr(), &mut data) };
        if frames < 0 {
            // SAFETY: `source` жив, прослойка его сейчас не трогает
            let error = unsafe { self.source.as_mut().error.take() };
            return Err(why(-frames, error, self.info.codec.clone()));
        }
        if frames == 0 || data.is_null() {
            return Ok(None);
        }
        let count = frames as usize * usize::from(self.info.channels);
        // SAFETY: прослойка отдала `frames` кадров такого вида; память выровнена и живёт до следующего
        // вызова, а его не будет, пока жив ответ: он держит `&mut self`
        Ok(Some(unsafe {
            match self.samples {
                sys::S16 => Samples::I16(std::slice::from_raw_parts(data.cast(), count)),
                sys::S24 => Samples::I24(std::slice::from_raw_parts(data.cast(), count)),
                _ => Samples::F32(std::slice::from_raw_parts(data.cast(), count)),
            }
        }))
    }

    /// Какая доля файла прочитана, от 0 до 1.
    pub fn share(&self) -> f32 {
        // SAFETY: `source` жив, а прослойка трогает его только внутри вызовов с `&mut self`
        let source = unsafe { self.source.as_ref() };
        if source.size == 0 {
            return 0.0;
        }
        (source.at as f64 / source.size as f64).min(1.0) as f32
    }

    /// Сколько кадров тишины встало на место испорченных кусков файла.
    pub fn damaged(&self) -> u64 {
        // SAFETY: `raw` открыт
        unsafe { sys::mp_sound_damaged(self.raw.as_ptr()) }.max(0) as u64
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        // SAFETY: сначала закрывается прослойка, потом то, из чего она читала
        unsafe {
            sys::mp_sound_close(self.raw.as_ptr());
            drop(Box::from_raw(self.source.as_ptr()));
        }
    }
}

fn why(code: c_int, error: Option<io::Error>, codec: String) -> Error {
    match code {
        sys::NOT_SOUND => Error::NotSound,
        sys::NO_SOUND => Error::NoSound,
        sys::NO_DECODER => Error::NoDecoder(codec),
        sys::PROTECTED => Error::Protected,
        sys::NO_MEMORY => Error::NoMemory,
        sys::READ_FAILED => Error::Io(error.unwrap_or_else(|| io::Error::other("файл не читается"))),
        _ => Error::Damaged,
    }
}
