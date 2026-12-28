//! Рабочая копия: звук из файла, распакованный в обычный WAV.
//!
//! Целые числа переписываются теми же числами, поэтому звук без потерь (flac, alac) остаётся точным до
//! последнего бита. Звук с потерями распаковывается в числа с плавающей точкой и пишется ими же: пики
//! выше нуля, которые бывают у громких mp3, не срезаются, и их можно убрать громкостью.

use crate::{Error, Info, Samples, Sound};
use std::fs::File;
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::{Duration, Instant};

/// Что вышло из файла.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unpacked {
    pub info: Info,
    /// Кадров в рабочей копии.
    pub frames: u64,
    /// Сколько из них — тишина на месте испорченных кусков файла.
    pub damaged: u64,
}

/// Ход распаковки.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Progress {
    /// Файл открыт. Копия займёт на диске столько байтов, если его заголовок не врёт.
    Size(u64),
    /// Прочитана такая доля файла, от 0 до 1.
    Read(f32),
}

/// Как часто рассказывать о ходе.
const TOLD: Duration = Duration::from_millis(100);

/// Распаковать звук из `from` в новый файл `to` и рассказывать о ходе в `on`; `stop` стал `true` — вместо
/// ответа [`Error::Stopped`].
///
/// Что бы ни случилось, недописанный файл остаётся лежать: убрать его или назвать готовым — дело того,
/// кто просил.
pub fn unpack(
    from: &Path,
    to: &Path,
    stop: &AtomicBool,
    on: &mut dyn FnMut(Progress),
) -> Result<Unpacked, Error> {
    let mut sound = Sound::open(from)?;
    let info = sound.info().clone();
    if let Some(frames) = info.frames {
        on(Progress::Size(frames.saturating_mul(info.frame_bytes())));
    }
    let mut copy = Copy::create(to, &info)?;
    let mut told = Instant::now();
    while let Some(samples) = sound.read_next()? {
        copy.write(samples)?;
        if stop.load(SeqCst) {
            return Err(Error::Stopped);
        }
        if told.elapsed() >= TOLD {
            told = Instant::now();
            on(Progress::Read(sound.share()));
        }
    }
    let damaged = sound.damaged();
    let frames = copy.finish()?;
    Ok(Unpacked {
        info,
        frames,
        damaged,
    })
}

/// Длина заголовка: дальше идут сэмплы.
const HEADER: u64 = 44;
/// Длина звука, которая уже не помещается в заголовок. Так пишут её и другие программы, а читается она
/// как «до конца файла».
const TOO_LONG: u32 = u32::MAX;

/// Файл WAV, который пишется подряд.
struct Copy {
    file: BufWriter<File>,
    /// Байтов в одном кадре.
    frame: u64,
    /// Записано байтов звука.
    bytes: u64,
    buffer: Vec<u8>,
}

impl Copy {
    fn create(path: &Path, info: &Info) -> io::Result<Copy> {
        let frame = info.frame_bytes() as u16;
        // целые числа — формат 1, с плавающей точкой — 3
        let tag: u16 = if info.bits == 32 { 3 } else { 1 };
        let mut file = BufWriter::with_capacity(1 << 20, File::create(path)?);
        file.write_all(b"RIFF\0\0\0\0WAVEfmt ")?;
        file.write_all(&16u32.to_le_bytes())?;
        file.write_all(&tag.to_le_bytes())?;
        file.write_all(&info.channels.to_le_bytes())?;
        file.write_all(&info.rate.to_le_bytes())?;
        file.write_all(&(info.rate.saturating_mul(u32::from(frame))).to_le_bytes())?;
        file.write_all(&frame.to_le_bytes())?;
        file.write_all(&info.bits.to_le_bytes())?;
        file.write_all(b"data\0\0\0\0")?;
        Ok(Copy {
            file,
            frame: u64::from(frame),
            bytes: 0,
            buffer: Vec::new(),
        })
    }

    fn write(&mut self, samples: Samples) -> io::Result<()> {
        self.buffer.clear();
        match samples {
            Samples::I16(samples) => self
                .buffer
                .extend(samples.iter().flat_map(|sample| sample.to_le_bytes())),
            Samples::I24(samples) => {
                for sample in samples {
                    // 24 бита стоят в старших разрядах: младший байт пустой
                    self.buffer.extend_from_slice(&sample.to_le_bytes()[1..]);
                }
            }
            Samples::F32(samples) => self
                .buffer
                .extend(samples.iter().flat_map(|sample| sample.to_le_bytes())),
        }
        self.bytes += self.buffer.len() as u64;
        self.file.write_all(&self.buffer)
    }

    /// Дописать длину в заголовок и дождаться, пока файл ляжет на диск: после этого его не испортит и
    /// выключенный свет. Возвращает число кадров.
    fn finish(mut self) -> io::Result<u64> {
        let sound = u32::try_from(self.bytes).unwrap_or(TOO_LONG);
        let whole = u32::try_from(self.bytes + HEADER - 8).unwrap_or(TOO_LONG);
        self.file.seek(SeekFrom::Start(4))?;
        self.file.write_all(&whole.to_le_bytes())?;
        self.file.seek(SeekFrom::Start(HEADER - 4))?;
        self.file.write_all(&sound.to_le_bytes())?;
        self.file.flush()?;
        self.file.get_ref().sync_all()?;
        Ok(self.bytes / self.frame.max(1))
    }
}
