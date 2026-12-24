//! Записи WAV на диске: чтение с любого места и запись готового файла.
//!
//! Редактор не держит запись в памяти: час стерео занимает больше гигабайта. Файл открыт, и из
//! него читается только тот кусок, который сейчас нужен ленте или звуку. Читать можно из
//! нескольких потоков сразу: у каждого чтения своё место в файле.
//!
//! Понимает PCM 8/16/24/32 бит, float 32/64 бит, обычный заголовок, WAVE_FORMAT_EXTENSIBLE и
//! RF64 (файлы больше 4 ГБ).

use std::fmt;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum WavError {
    Io(io::Error),
    Format(String),
}

impl fmt::Display for WavError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WavError::Io(e) => write!(f, "{e}"),
            WavError::Format(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for WavError {}

impl From<io::Error> for WavError {
    fn from(e: io::Error) -> Self {
        WavError::Io(e)
    }
}

fn bad(msg: impl Into<String>) -> WavError {
    WavError::Format(msg.into())
}

/// Что написано в заголовке файла.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WavInfo {
    pub sample_rate: u32,
    pub channels: u16,
    /// Байтов на один сэмпл одного канала.
    pub bytes_per_sample: u16,
    pub float: bool,
    /// Длина в кадрах (сэмплах на канал).
    pub frames: u64,
    data_offset: u64,
}

impl WavInfo {
    pub fn bits(&self) -> u16 {
        self.bytes_per_sample * 8
    }

    fn block(&self) -> usize {
        self.bytes_per_sample as usize * self.channels as usize
    }
}

fn parse<R: Read + Seek>(r: &mut R) -> Result<WavInfo, WavError> {
    let mut riff = [0u8; 12];
    r.read_exact(&mut riff)
        .map_err(|_| bad("файл короче заголовка WAV"))?;
    let rf64 = &riff[0..4] == b"RF64" || &riff[0..4] == b"BW64";
    if (!rf64 && &riff[0..4] != b"RIFF") || &riff[8..12] != b"WAVE" {
        return Err(bad("это не WAV: нет подписи RIFF/WAVE"));
    }
    // (тег формата, каналов, частота, байтов в кадре)
    let mut fmt: Option<(u16, u16, u32, u16)> = None;
    // длина звука из блока ds64: в RF64 она не помещается в обычное поле
    let mut long_data: Option<u64> = None;
    loop {
        let mut head = [0u8; 8];
        if r.read_exact(&mut head).is_err() {
            return Err(bad("в файле нет блока data"));
        }
        let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as u64;
        match &head[0..4] {
            b"ds64" => {
                if size < 16 {
                    return Err(bad("блок ds64 короче 16 байт"));
                }
                let mut body = [0u8; 16];
                r.read_exact(&mut body)?;
                long_data = Some(u64::from_le_bytes(body[8..16].try_into().expect("8 байт")));
                r.seek(SeekFrom::Current((size - 16 + (size & 1)) as i64))?;
            }
            b"fmt " => {
                if size < 16 {
                    return Err(bad("блок fmt короче 16 байт"));
                }
                let mut body = [0u8; 40];
                let take = size.min(40) as usize;
                r.read_exact(&mut body[..take])?;
                let mut tag = u16::from_le_bytes([body[0], body[1]]);
                let channels = u16::from_le_bytes([body[2], body[3]]);
                let rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
                let block_align = u16::from_le_bytes([body[12], body[13]]);
                if tag == 0xFFFE && take >= 26 {
                    // WAVE_FORMAT_EXTENSIBLE: настоящий тег — первые два байта SubFormat
                    tag = u16::from_le_bytes([body[24], body[25]]);
                }
                fmt = Some((tag, channels, rate, block_align));
                let rest = size - take as u64 + (size & 1);
                r.seek(SeekFrom::Current(rest as i64))?;
            }
            b"data" => {
                let (tag, channels, rate, block_align) =
                    fmt.ok_or_else(|| bad("блок data стоит раньше блока fmt"))?;
                if channels == 0 || block_align == 0 || rate == 0 {
                    return Err(bad("в заголовке нулевое число каналов, частота или размер кадра"));
                }
                if block_align % channels != 0 {
                    return Err(bad("размер кадра не делится на число каналов"));
                }
                let bytes_per_sample = block_align / channels;
                let float = match (tag, bytes_per_sample) {
                    (1, 1..=4) => false,
                    (3, 4) | (3, 8) => true,
                    _ => {
                        return Err(bad(format!(
                            "формат не поддержан: тег {tag}, {} бит",
                            bytes_per_sample * 8
                        )))
                    }
                };
                let data_offset = r.stream_position()?;
                let file_len = r.seek(SeekFrom::End(0))?;
                let available = file_len.saturating_sub(data_offset);
                let declared = match long_data {
                    Some(long) if rf64 && size == 0xFFFF_FFFF => long,
                    _ => size,
                };
                // 0 и 0xFFFFFFFF пишут программы, которые не дописали заголовок: берём до конца файла
                let len = if declared == 0 || declared == 0xFFFF_FFFF || declared > available {
                    available
                } else {
                    declared
                };
                return Ok(WavInfo {
                    sample_rate: rate,
                    channels,
                    bytes_per_sample,
                    float,
                    frames: len / block_align as u64,
                    data_offset,
                });
            }
            _ => {
                r.seek(SeekFrom::Current((size + (size & 1)) as i64))?;
            }
        }
    }
}

#[inline]
fn decode(b: &[u8], float: bool) -> f32 {
    match (float, b.len()) {
        (false, 1) => (b[0] as f32 - 128.0) / 128.0,
        (false, 2) => i16::from_le_bytes([b[0], b[1]]) as f32 / 32_768.0,
        (false, 3) => {
            let v = ((b[2] as i8 as i32) << 16) | ((b[1] as i32) << 8) | b[0] as i32;
            v as f32 / 8_388_608.0
        }
        (false, 4) => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2_147_483_648.0,
        (true, 4) => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        (true, 8) => f64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as f32,
        _ => 0.0,
    }
}

/// Чтение с заданного места, не трогая общее положение в файле.
#[cfg(unix)]
fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, buf, offset)
}

#[cfg(windows)]
fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(file, buf, offset)
}

fn read_full_at(file: &File, mut buf: &mut [u8], mut offset: u64) -> io::Result<usize> {
    let mut done = 0;
    while !buf.is_empty() {
        match read_at(file, buf, offset) {
            Ok(0) => break,
            Ok(n) => {
                done += n;
                offset += n as u64;
                buf = &mut buf[n..];
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(done)
}

/// Открытая запись.
#[derive(Debug)]
pub struct WavFile {
    file: File,
    info: WavInfo,
    path: PathBuf,
}

impl WavFile {
    pub fn open(path: &Path) -> Result<WavFile, WavError> {
        let file = File::open(path)?;
        let info = parse(&mut BufReader::new(&file))?;
        Ok(WavFile {
            file,
            info,
            path: path.to_path_buf(),
        })
    }

    pub fn info(&self) -> WavInfo {
        self.info
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Прочитать кадры начиная с `frame`: в `out` сэмплы подряд, в каждом кадре по одному на
    /// канал файла. Что выходит за конец файла, заполняется тишиной. Возвращает, сколько кадров
    /// пришло из файла. `scratch` — рабочая память вызывающего, чтобы не выделять её каждый раз.
    pub fn read(&self, frame: u64, out: &mut [f32], scratch: &mut Vec<u8>) -> io::Result<usize> {
        let channels = self.info.channels as usize;
        let block = self.info.block();
        let wanted = out.len() / channels;
        let have = self.info.frames.saturating_sub(frame).min(wanted as u64) as usize;
        scratch.resize(have * block, 0);
        let got = if have > 0 {
            let offset = self.info.data_offset + frame * block as u64;
            read_full_at(&self.file, scratch, offset)? / block
        } else {
            0
        };
        let width = self.info.bytes_per_sample as usize;
        for (sample, bytes) in out.iter_mut().zip(scratch[..got * block].chunks_exact(width)) {
            *sample = decode(bytes, self.info.float);
        }
        out[got * channels..].fill(0.0);
        Ok(got)
    }
}

/// В каком виде писать сэмплы готового файла.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleFormat {
    /// 16 бит с дизерингом: обычный файл для проигрывателей.
    Pcm16,
    /// 24 бита.
    Pcm24,
    /// 32 бита с плавающей точкой: без округления и без ограничения по уровню.
    Float32,
}

impl SampleFormat {
    pub fn bytes(self) -> u16 {
        match self {
            SampleFormat::Pcm16 => 2,
            SampleFormat::Pcm24 => 3,
            SampleFormat::Float32 => 4,
        }
    }
}

/// Запись WAV.
pub struct WavWriter {
    file: BufWriter<File>,
    format: SampleFormat,
    channels: u16,
    samples: u64,
    /// Состояние генератора дизеринга. Зерно постоянное: один и тот же проект всегда даёт
    /// один и тот же файл, байт в байт.
    dither: u32,
}

/// Длина заголовка, который пишет [`WavWriter`]: дальше идут сэмплы.
const HEADER: u64 = 44;

impl WavWriter {
    pub fn create(
        path: &Path,
        sample_rate: u32,
        channels: u16,
        format: SampleFormat,
    ) -> io::Result<WavWriter> {
        WavWriter::begin(File::create(path)?, sample_rate, channels, format)
    }

    /// То же, но только если такого файла ещё нет: запись со входа ничего не затирает.
    pub fn create_new(
        path: &Path,
        sample_rate: u32,
        channels: u16,
        format: SampleFormat,
    ) -> io::Result<WavWriter> {
        let file = File::options().write(true).create_new(true).open(path)?;
        WavWriter::begin(file, sample_rate, channels, format)
    }

    fn begin(file: File, sample_rate: u32, channels: u16, format: SampleFormat) -> io::Result<WavWriter> {
        let channels = channels.max(1);
        let mut file = BufWriter::new(file);
        let block_align = channels * format.bytes();
        file.write_all(b"RIFF\0\0\0\0WAVEfmt ")?;
        file.write_all(&16u32.to_le_bytes())?;
        let tag: u16 = if format == SampleFormat::Float32 { 3 } else { 1 };
        file.write_all(&tag.to_le_bytes())?;
        file.write_all(&channels.to_le_bytes())?;
        file.write_all(&sample_rate.to_le_bytes())?;
        file.write_all(&(sample_rate * block_align as u32).to_le_bytes())?;
        file.write_all(&block_align.to_le_bytes())?;
        file.write_all(&(format.bytes() * 8).to_le_bytes())?;
        file.write_all(b"data\0\0\0\0")?;
        Ok(WavWriter {
            file,
            format,
            channels,
            samples: 0,
            dither: 0x9E37_79B9,
        })
    }

    /// Случайное число от 0 до 1.
    #[inline]
    fn noise(&mut self) -> f32 {
        self.dither ^= self.dither << 13;
        self.dither ^= self.dither >> 17;
        self.dither ^= self.dither << 5;
        (self.dither >> 8) as f32 / 16_777_216.0
    }

    /// Дописать кадры: сэмплы подряд, в каждом кадре по одному на канал.
    pub fn write(&mut self, interleaved: &[f32]) -> io::Result<()> {
        match self.format {
            SampleFormat::Float32 => {
                for sample in interleaved {
                    self.file.write_all(&sample.to_le_bytes())?;
                }
            }
            SampleFormat::Pcm24 => {
                for sample in interleaved {
                    let v = (sample * 8_388_608.0).round().clamp(-8_388_608.0, 8_388_607.0) as i32;
                    self.file.write_all(&v.to_le_bytes()[..3])?;
                }
            }
            SampleFormat::Pcm16 => {
                for sample in interleaved {
                    // треугольный дизеринг в один шаг квантования: ошибка округления становится ровным шумом
                    let tpdf = self.noise() - self.noise();
                    let v = (sample * 32_768.0 + tpdf).round().clamp(-32_768.0, 32_767.0) as i16;
                    self.file.write_all(&v.to_le_bytes())?;
                }
            }
        }
        self.samples += interleaved.len() as u64;
        Ok(())
    }

    /// Дописать размеры в заголовок и закрыть файл. Возвращает число кадров.
    pub fn finish(self) -> io::Result<u64> {
        let (frames, file) = self.close()?;
        file.sync_all()?;
        Ok(frames)
    }

    /// То же, но не дожидаясь, пока диск запишет всё: файл уже можно читать. Возвращает число
    /// кадров и сам файл: `sync_all` долгой записи занимает секунды.
    pub fn close(mut self) -> io::Result<(u64, File)> {
        self.file.flush()?;
        let mut file = self.file.into_inner().map_err(|e| e.into_error())?;
        write_sizes(&mut file, self.samples * self.format.bytes() as u64)?;
        Ok((self.samples / self.channels as u64, file))
    }

    /// Дописать на диск всё, что есть, вместе с размерами в заголовке, и писать дальше: если
    /// программа оборвётся, файл останется целым до этого места.
    pub fn checkpoint(&mut self) -> io::Result<()> {
        self.file.flush()?;
        let file = self.file.get_mut();
        write_sizes(file, self.samples * self.format.bytes() as u64)?;
        file.seek(SeekFrom::End(0))?;
        Ok(())
    }

    /// Закрыть файл, запись в который сорвалась (кончилось место на диске): остаются целые кадры,
    /// которые до диска дошли. Возвращает их число.
    pub fn salvage(self) -> io::Result<u64> {
        let block = u64::from(self.channels) * u64::from(self.format.bytes());
        // то, что не записалось, осталось в памяти, и второй раз его не пишут
        let (mut file, _) = self.file.into_parts();
        let frames = file.metadata()?.len().saturating_sub(HEADER) / block;
        file.set_len(HEADER + frames * block)?;
        write_sizes(&mut file, frames * block)?;
        Ok(frames)
    }
}

/// Записать в заголовок, сколько в файле байтов звука.
fn write_sizes(file: &mut File, bytes: u64) -> io::Result<()> {
    // файл длиннее 4 ГБ в заголовок не помещается: пишем 0xFFFFFFFF, читатели берут до конца файла
    let data = u32::try_from(bytes).unwrap_or(u32::MAX);
    let riff = data.saturating_add(HEADER as u32 - 8);
    file.seek(SeekFrom::Start(4))?;
    file.write_all(&riff.to_le_bytes())?;
    file.seek(SeekFrom::Start(HEADER - 4))?;
    file.write_all(&data.to_le_bytes())
}
