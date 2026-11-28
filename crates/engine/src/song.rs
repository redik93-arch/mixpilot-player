//! Песня в памяти: дорожки, каждая играет в свой выход звуковой карты.
//!
//! Описание песни (`SongSpec`) приходит от приложения: оно само читает проект `.rpp` и знает,
//! какой файл в какой выход идёт. Здесь файлы читаются в память и раскладываются по времени.

use crate::wav::{self, WavError};
use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Больше дорожек, чем каналов у пульта, не бывает; запас нужен, чтобы в звуковом потоке
/// не выделять память.
pub const MAX_TRACKS: usize = 64;

/// Прочитанные каналы файлов: (файл, канал) → сэмплы.
type Loaded = HashMap<(PathBuf, usize), Arc<Vec<f32>>>;

/// Кусок файла на дорожке (в Reaper это «элемент»).
#[derive(Debug, Clone)]
pub struct ItemSpec {
    pub file: PathBuf,
    /// Канал внутри файла, с нуля. Стемы моно, поэтому обычно 0.
    pub channel: usize,
    /// Где элемент стоит на шкале песни, секунды.
    pub position: f64,
    /// С какого места файла он начинается, секунды.
    pub soffs: f64,
    /// Длина, секунды. `None` — до конца файла.
    pub length: Option<f64>,
    /// Громкость куска, дБ: в Reaper это громкость элемента. 0 — как в файле.
    pub gain_db: f32,
}

#[derive(Debug, Clone)]
pub struct TrackSpec {
    pub name: String,
    /// Выход звуковой карты, с нуля.
    pub out: usize,
    /// Начальный гейн дорожки, дБ.
    pub gain_db: f32,
    pub items: Vec<ItemSpec>,
}

#[derive(Debug, Clone, Default)]
pub struct SongSpec {
    pub tracks: Vec<TrackSpec>,
    /// Длина песни, секунды. Урок может быть длиннее звука (видео идёт дальше): тогда после
    /// последнего куска играет тишина. Песня не бывает короче своих кусков; `None` значит
    /// «до конца последнего куска».
    pub seconds: Option<f64>,
}

#[derive(Debug)]
pub enum LoadError {
    TooManyTracks(usize),
    File {
        file: PathBuf,
        error: WavError,
    },
    SampleRate {
        file: PathBuf,
        file_rate: u32,
        device_rate: u32,
    },
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::TooManyTracks(n) => {
                write!(f, "в песне {n} дорожек, плеер держит не больше {MAX_TRACKS}")
            }
            LoadError::File { file, error } => write!(f, "{}: {error}", file.display()),
            LoadError::SampleRate {
                file,
                file_rate,
                device_rate,
            } => write!(
                f,
                "{}: частота файла {file_rate} Гц, а звуковая карта работает на {device_rate} Гц",
                file.display()
            ),
        }
    }
}

impl std::error::Error for LoadError {}

/// Кусок звука на шкале песни. Данные общие: один файл может стоять на дорожке несколько раз.
#[derive(Debug, Clone)]
pub struct Clip {
    /// Первый кадр на шкале песни.
    pub start: u64,
    pub data: Arc<Vec<f32>>,
    /// С какого сэмпла `data` начинается кусок.
    pub offset: usize,
    pub len: usize,
    /// Громкость куска, линейный множитель. 1 — как в файле.
    pub gain: f32,
}

#[derive(Debug, Clone)]
pub struct Track {
    pub name: String,
    pub out: usize,
    /// Начальный гейн, линейный множитель.
    pub gain: f32,
    pub clips: Vec<Clip>,
}

#[derive(Debug, Clone)]
pub struct Song {
    pub sample_rate: u32,
    pub tracks: Vec<Track>,
    /// Длина песни в кадрах: конец самого позднего куска или больше, если так задано в описании.
    pub frames: u64,
}

pub fn db_to_gain(db: f32) -> f32 {
    if db <= -150.0 {
        0.0
    } else {
        10f32.powf(db / 20.0)
    }
}

impl Song {
    /// Сколько памяти занимает звук песни, байты. Общие куски считаются один раз.
    pub fn bytes(&self) -> u64 {
        let mut seen: Vec<*const Vec<f32>> = Vec::new();
        let mut total = 0u64;
        for clip in self.tracks.iter().flat_map(|t| t.clips.iter()) {
            let ptr = Arc::as_ptr(&clip.data);
            if !seen.contains(&ptr) {
                seen.push(ptr);
                total += (clip.data.len() * std::mem::size_of::<f32>()) as u64;
            }
        }
        total
    }

    /// Собрать песню из готовых дорожек (тесты, тестовые сигналы).
    pub fn from_tracks(sample_rate: u32, tracks: Vec<Track>) -> Song {
        let frames = tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .map(|c| c.start + c.len as u64)
            .max()
            .unwrap_or(0);
        Song {
            sample_rate,
            tracks,
            frames,
        }
    }

    /// Прочитать все файлы песни в память. Файлы читаются в несколько потоков, каждый один раз.
    /// `progress(готово, всего)` вызывается после каждого файла.
    pub fn load(
        spec: &SongSpec,
        sample_rate: u32,
        progress: &(dyn Fn(usize, usize) + Sync),
    ) -> Result<Song, LoadError> {
        if spec.tracks.len() > MAX_TRACKS {
            return Err(LoadError::TooManyTracks(spec.tracks.len()));
        }
        let mut keys: Vec<(PathBuf, usize)> = spec
            .tracks
            .iter()
            .flat_map(|t| t.items.iter())
            .map(|i| (i.file.clone(), i.channel))
            .collect();
        keys.sort();
        keys.dedup();

        let total = keys.len();
        let next = Mutex::new(0usize);
        let done = Mutex::new(0usize);
        let loaded: Mutex<Loaded> = Mutex::new(HashMap::new());
        let failure: Mutex<Option<LoadError>> = Mutex::new(None);
        let workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2)
            .clamp(1, 4)
            .min(total.max(1));

        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| loop {
                    let index = {
                        let mut n = next.lock().unwrap();
                        let i = *n;
                        *n += 1;
                        i
                    };
                    if index >= total || failure.lock().unwrap().is_some() {
                        break;
                    }
                    let (file, channel) = &keys[index];
                    match wav::read_channel(file, *channel) {
                        Ok((info, _)) if info.sample_rate != sample_rate => {
                            *failure.lock().unwrap() = Some(LoadError::SampleRate {
                                file: file.clone(),
                                file_rate: info.sample_rate,
                                device_rate: sample_rate,
                            });
                        }
                        Ok((_, samples)) => {
                            loaded
                                .lock()
                                .unwrap()
                                .insert((file.clone(), *channel), Arc::new(samples));
                            let mut d = done.lock().unwrap();
                            *d += 1;
                            progress(*d, total);
                        }
                        Err(error) => {
                            *failure.lock().unwrap() = Some(LoadError::File {
                                file: file.clone(),
                                error,
                            });
                        }
                    }
                });
            }
        });
        if let Some(error) = failure.into_inner().unwrap() {
            return Err(error);
        }
        let loaded = loaded.into_inner().unwrap();

        let rate = sample_rate as f64;
        let tracks = spec
            .tracks
            .iter()
            .map(|t| Track {
                name: t.name.clone(),
                out: t.out,
                gain: db_to_gain(t.gain_db),
                clips: t
                    .items
                    .iter()
                    .filter_map(|item| {
                        let data = loaded.get(&(item.file.clone(), item.channel))?.clone();
                        let offset = ((item.soffs.max(0.0) * rate).round() as usize).min(data.len());
                        let available = data.len() - offset;
                        let len = match item.length {
                            Some(seconds) => ((seconds.max(0.0) * rate).round() as usize).min(available),
                            None => available,
                        };
                        (len > 0).then(|| Clip {
                            start: (item.position.max(0.0) * rate).round() as u64,
                            data,
                            offset,
                            len,
                            gain: db_to_gain(item.gain_db),
                        })
                    })
                    .collect(),
            })
            .collect();
        let mut song = Song::from_tracks(sample_rate, tracks);
        if let Some(seconds) = spec.seconds {
            song.frames = song.frames.max((seconds.max(0.0) * rate).round() as u64);
        }
        Ok(song)
    }
}
