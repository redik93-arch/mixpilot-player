//! Записи урока для звука тренажёра «Радиосистемы». Из каждой дорожки берётся только кусок, который
//! играет по кругу (запросом Range), WAV разбирается здесь же, частота пересчитывается под звуковую
//! карту. Нет записи или дорожка не читается — этот голос поёт синтезатор, как у страницы тренажёра.
//!
//! Какая запись, какой кусок и какие каналы — присылает программа MixPilot вместе с площадками
//! (`Pack::song`): в окне их нет.

use crate::http::{self, Address};
use mixpilot_editor_audio::resample::Kernel;
use mixpilot_rf::pack::Song as Recording;
use mixpilot_rf::sound::{fade_edges, peak, synth_voice, Music, Song};
use serde::Deserialize;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

/// Петля без записи урока: столько секунд поёт синтезатор.
const SYNTH_SECONDS: f64 = 30.0;
/// Заголовок WAV почти всегда умещается в начале файла.
const HEAD: u64 = 65_536;

/// Что загрузить: запись урока (если есть), певцы по порядку передатчиков и частота карты.
#[derive(Debug, Clone, PartialEq)]
pub struct SongAsk {
    pub recording: Option<Recording>,
    pub order: Vec<String>,
    pub rate: u32,
}

impl SongAsk {
    /// Длина петли, с.
    pub fn seconds(&self) -> f64 {
        self.recording
            .as_ref()
            .map(|r| (r.to_s - r.from_s).max(0.5))
            .unwrap_or(SYNTH_SECONDS)
    }
}

/// Готовые дорожки и что из них синтезатор.
#[derive(Clone)]
pub struct Loaded {
    pub song: Arc<Song>,
    /// Сколько голосов поёт синтезатор.
    pub synth: usize,
    /// Почему не вышло с записями (первая причина).
    pub detail: Option<String>,
}

impl PartialEq for Loaded {
    fn eq(&self, other: &Loaded) -> bool {
        Arc::ptr_eq(&self.song, &other.song) && self.synth == other.synth && self.detail == other.detail
    }
}

impl fmt::Debug for Loaded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Loaded")
            .field("rate", &self.song.rate)
            .field("voices", &self.song.voices.len())
            .field("music", &self.song.music.len())
            .field("synth", &self.synth)
            .field("detail", &self.detail)
            .finish()
    }
}

#[derive(Deserialize)]
struct LessonStems {
    #[serde(default)]
    stems: Vec<Stem>,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Stem {
    channel: u32,
    #[serde(default)]
    items: Vec<StemItem>,
}

/// Элемент дорожки урока: файл, где он стоит на ленте, с какого места файла и сколько.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StemItem {
    pub url: String,
    pub position: f64,
    #[serde(default)]
    pub soffs: f64,
    pub length: f64,
}

/// Дорожка канала: звук (моно, на частоте карты), `None` — в петле её нет, или почему не загрузилась.
type TrackResult = Result<Option<Vec<f32>>, String>;

/// Счёт загруженных дорожек. Дорожки грузятся каждая в своём потоке, а окну «готово N из M» нужно
/// по порядку. Поэтому счёт и сообщение о нём идут под одним замком: без него поток, досчитавший
/// до трёх, успевал сообщить раньше потока, досчитавшего до двух, и загрузка кончалась на «2 из 3».
struct Count<'a> {
    done: Mutex<u32>,
    total: u32,
    progress: &'a (dyn Fn(u32, u32) + Sync),
}

impl Count<'_> {
    /// Ещё одна дорожка готова.
    fn one_more(&self) {
        let mut done = self.done.lock().unwrap_or_else(PoisonError::into_inner);
        *done += 1;
        (self.progress)(*done, self.total);
    }
}

/// Загрузить голоса и фон. `progress(готово, всего)` — по мере дорожек. Не выходит с записями —
/// поёт синтезатор, поэтому ответ есть всегда.
pub fn load(address: &Address, ask: &SongAsk, progress: &(dyn Fn(u32, u32) + Sync)) -> Loaded {
    let rate = ask.rate.max(8_000);
    let seconds = ask.seconds();
    let mut detail: Option<String> = None;
    let mut by_channel: Vec<(u32, Option<Vec<f32>>)> = Vec::new();
    if let Some(rec) = &ask.recording {
        let stems = match lesson_stems(address, &rec.lesson) {
            Ok(stems) if stems.is_empty() => {
                detail = Some("в уроке нет дорожек".into());
                stems
            }
            Ok(stems) => stems,
            Err(why) => {
                detail = Some(why);
                Vec::new()
            }
        };
        let mut want: Vec<u32> = ask
            .order
            .iter()
            .filter_map(|p| rec.voices.get(p).copied())
            .collect();
        want.extend(rec.music.iter().map(|m| m.ch));
        // один канал — одна загрузка, даже если его поют двое
        let mut seen = std::collections::HashSet::new();
        want.retain(|ch| seen.insert(*ch));
        let total = want.len() as u32;
        let count = Count {
            done: Mutex::new(0),
            total,
            progress,
        };
        progress(0, total);
        let results: Vec<(u32, TrackResult)> = std::thread::scope(|scope| {
            let jobs: Vec<_> = want
                .iter()
                .map(|&ch| {
                    let stem = stems.iter().find(|s| s.channel == ch).cloned();
                    let count = &count;
                    scope.spawn(move || {
                        let track = match stem {
                            Some(stem) => track(address, &stem, rec.from_s, rec.to_s, rate),
                            None => Ok(None),
                        };
                        count.one_more();
                        (ch, track)
                    })
                })
                .collect();
            jobs.into_iter()
                .map(|job| job.join().unwrap_or((0, Err("дорожка не загрузилась".into()))))
                .collect()
        });
        for (ch, result) in results {
            let track = match result {
                Ok(track) => track,
                Err(why) => {
                    detail.get_or_insert(why);
                    None
                }
            };
            // тишина — тоже «нет записи»: голос споёт синтезатор
            by_channel.push((ch, track.filter(|t| peak(t) > 1e-4)));
        }
    }
    let take = |ch: u32| {
        by_channel
            .iter()
            .find(|(c, _)| *c == ch)
            .and_then(|(_, t)| t.clone())
    };
    let mut synth = 0;
    let voices = ask
        .order
        .iter()
        .enumerate()
        .map(|(i, performer)| {
            let recorded = ask
                .recording
                .as_ref()
                .and_then(|r| r.voices.get(performer))
                .and_then(|&ch| take(ch));
            recorded.unwrap_or_else(|| {
                synth += 1;
                synth_voice(rate, i, seconds)
            })
        })
        .collect();
    let music = ask
        .recording
        .as_ref()
        .map(|r| {
            r.music
                .iter()
                .filter_map(|m| {
                    take(m.ch).map(|data| Music {
                        data,
                        pan: m.pan as f32,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Loaded {
        song: Arc::new(Song {
            rate,
            order: ask.order.clone(),
            voices,
            music,
        }),
        synth,
        detail,
    }
}

/// Дорожки урока у программы.
fn lesson_stems(address: &Address, lesson: &str) -> Result<Vec<Stem>, String> {
    let response = http::get(address, &format!("/api/lesson/{lesson}"))
        .map_err(|_| "нет связи с программой MixPilot".to_string())?;
    if !response.ok() {
        return Err(response.error());
    }
    serde_json::from_slice::<LessonStems>(&response.body)
        .map(|l| l.stems)
        .map_err(|e| format!("непонятный ответ программы об уроке: {e}"))
}

/// Часть элемента дорожки, которая попадает в петлю `from`…`to`: откуда и докуда в файле, с, и где
/// она начинается в петле, с.
pub fn piece(item: &StemItem, from: f64, to: f64) -> Option<(f64, f64, f64)> {
    let a = from.max(item.position);
    let b = to.min(item.position + item.length);
    (b > a).then_some((
        a - item.position + item.soffs,
        b - item.position + item.soffs,
        a - from,
    ))
}

/// Дорожка целиком на длину петли: кусочки элементов на своих местах, края — короткие фейды против
/// щелчка. `None` — ни один элемент не попал в петлю.
fn track(address: &Address, stem: &Stem, from: f64, to: f64, rate: u32) -> Result<Option<Vec<f32>>, String> {
    let len = ((to - from) * rate as f64).round().max(1.0) as usize;
    let mut out = vec![0.0f32; len];
    let mut any = false;
    for item in &stem.items {
        let Some((src_a, src_b, at)) = piece(item, from, to) else {
            continue;
        };
        let broken = |e: std::io::Error| format!("запись урока не читается: {e}");
        let (head, total) = http::get_range(address, &item.url, 0, HEAD).map_err(broken)?;
        let wav = parse_head(&head, Some(total)).ok_or("запись урока — не WAV, который понимает окно")?;
        let block = wav.block_align as u64;
        let b0 = wav.data_start + (src_a * wav.rate as f64).floor().max(0.0) as u64 * block;
        let b1 = (wav.data_start + wav.data_len)
            .min(wav.data_start + (src_b * wav.rate as f64).ceil() as u64 * block);
        if b1 <= b0 {
            continue;
        }
        let data = if b1 <= head.len() as u64 {
            head[b0 as usize..b1 as usize].to_vec()
        } else {
            http::get_range(address, &item.url, b0, b1 - b0)
                .map_err(broken)?
                .0
        };
        let mono = resample(&decode_mono(&wav, &data), wav.rate, rate);
        place(&mut out, (at * rate as f64).round() as usize, &mono);
        any = true;
    }
    if !any {
        return Ok(None);
    }
    fade_edges(&mut out, rate, 0.03);
    Ok(Some(out))
}

/// Заголовок WAV: формат звука и где лежат сами сэмплы.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WavHead {
    pub channels: u16,
    pub rate: u32,
    pub block_align: u16,
    pub float: bool,
    pub data_start: u64,
    pub data_len: u64,
}

/// Разобрать начало WAV. `file_size` — длина всего файла, если известна (тогда блок data с нулевой
/// или испорченной длиной идёт до конца файла).
pub fn parse_head(b: &[u8], file_size: Option<u64>) -> Option<WavHead> {
    if b.len() < 12 || &b[8..12] != b"WAVE" || !(&b[0..4] == b"RIFF" || &b[0..4] == b"RF64") {
        return None;
    }
    let u16_at = |o: usize| u16::from_le_bytes([b[o], b[o + 1]]);
    let u32_at = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
    let mut o = 12usize;
    let mut fmt: Option<(u16, u16, u32, u16)> = None;
    while o + 8 <= b.len() {
        let id = &b[o..o + 4];
        let size = u32_at(o + 4) as u64;
        if id == b"fmt " {
            if size < 16 || o + 8 + 16 > b.len() {
                return None;
            }
            let mut tag = u16_at(o + 8);
            if tag == 0xFFFE && size >= 26 && o + 8 + 26 <= b.len() {
                // WAVE_FORMAT_EXTENSIBLE: настоящий тег — первые два байта SubFormat
                tag = u16_at(o + 8 + 24);
            }
            fmt = Some((tag, u16_at(o + 10), u32_at(o + 12), u16_at(o + 20)));
        } else if id == b"data" {
            let (tag, channels, rate, block_align) = fmt?;
            if channels == 0 || rate == 0 || block_align == 0 || block_align % channels != 0 {
                return None;
            }
            let bytes = block_align / channels;
            let float = match (tag, bytes) {
                (1, 1..=4) => false,
                (3, 4) | (3, 8) => true,
                _ => return None,
            };
            let data_start = o as u64 + 8;
            let rest = file_size.map(|s| s.saturating_sub(data_start));
            let data_len = match rest {
                Some(rest) if size == 0 || size >= 0xFFFF_FFFF || size > rest => rest,
                _ => size,
            };
            return Some(WavHead {
                channels,
                rate,
                block_align,
                float,
                data_start,
                data_len,
            });
        }
        o += 8 + size as usize + (size as usize & 1);
    }
    None
}

#[inline]
fn sample(b: &[u8], float: bool) -> f32 {
    match (float, b.len()) {
        (false, 1) => (b[0] as f32 - 128.0) / 128.0,
        (false, 2) => i16::from_le_bytes([b[0], b[1]]) as f32 / 32_768.0,
        (false, 3) => (((b[2] as i8 as i32) << 16) | ((b[1] as i32) << 8) | b[0] as i32) as f32 / 8_388_608.0,
        (false, 4) => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2_147_483_648.0,
        (true, 4) => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        (true, 8) => f64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as f32,
        _ => 0.0,
    }
}

/// Сэмплы куска WAV в моно (полусумма каналов).
pub fn decode_mono(head: &WavHead, data: &[u8]) -> Vec<f32> {
    let block = head.block_align as usize;
    let channels = head.channels as usize;
    let bytes = block / channels;
    data.chunks_exact(block)
        .map(|frame| {
            frame
                .chunks_exact(bytes)
                .map(|s| sample(s, head.float))
                .sum::<f32>()
                / channels as f32
        })
        .collect()
}

/// Пересчитать частоту: та же запись на частоте `to`.
pub fn resample(data: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || data.is_empty() {
        return data.to_vec();
    }
    let kernel = Kernel::new(from, to);
    let step = from as f64 / to as f64;
    let len = (data.len() as f64 / step).ceil() as usize;
    (0..len)
        .map(|k| kernel.frame_at(data, 1, k as f64 * step)[0])
        .collect()
}

/// Добавить кусок в дорожку с кадра `at` (что не влезло — отрезается).
pub fn place(out: &mut [f32], at: usize, piece: &[f32]) {
    if at >= out.len() {
        return;
    }
    for (dst, src) in out[at..].iter_mut().zip(piece) {
        *dst += src;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Дорожки досчитываются в разных потоках, а «готово N из M» приходит по порядку: 1, 2, 3…
    #[test]
    fn progress_comes_in_order_from_many_threads() {
        // как у окна: сообщение уходит в очередь событий, порядок в ней — порядок вызовов
        let seen = Mutex::new(Vec::new());
        let progress = |done: u32, total: u32| seen.lock().unwrap().push((done, total));
        let count = Count {
            done: Mutex::new(0),
            total: 4_000,
            progress: &progress,
        };
        std::thread::scope(|scope| {
            for _ in 0..8 {
                let count = &count;
                scope.spawn(move || {
                    for _ in 0..500 {
                        count.one_more();
                    }
                });
            }
        });
        let want: Vec<(u32, u32)> = (1..=4_000).map(|n| (n, 4_000)).collect();
        assert_eq!(seen.into_inner().unwrap(), want);
    }

    fn wav(channels: u16, rate: u32, bits: u16, float: bool, frames: &[Vec<f32>]) -> Vec<u8> {
        let bytes = bits / 8;
        let block = bytes * channels;
        let mut data = Vec::new();
        for frame in frames {
            for &v in frame {
                match (float, bits) {
                    (true, 32) => data.extend(v.to_le_bytes()),
                    (false, 16) => data.extend(((v * 32767.0) as i16).to_le_bytes()),
                    (false, 24) => data.extend(&((v * 8_388_607.0) as i32).to_le_bytes()[..3]),
                    _ => unreachable!(),
                }
            }
        }
        let mut out = Vec::new();
        out.extend(b"RIFF");
        out.extend((36 + data.len() as u32 + 12).to_le_bytes());
        out.extend(b"WAVE");
        // посторонний блок перед fmt — его надо пропустить
        out.extend(b"LIST");
        out.extend(4u32.to_le_bytes());
        out.extend(b"INFO");
        out.extend(b"fmt ");
        out.extend(16u32.to_le_bytes());
        out.extend((if float { 3u16 } else { 1u16 }).to_le_bytes());
        out.extend(channels.to_le_bytes());
        out.extend(rate.to_le_bytes());
        out.extend((rate * block as u32).to_le_bytes());
        out.extend(block.to_le_bytes());
        out.extend(bits.to_le_bytes());
        out.extend(b"data");
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(data);
        out
    }

    #[test]
    fn reads_pcm_and_float_wav() {
        let frames = vec![vec![0.5, -0.5], vec![0.25, 0.25], vec![-1.0, 0.0]];
        for (bits, float) in [(16, false), (24, false), (32, true)] {
            let file = wav(2, 48_000, bits, float, &frames);
            let head = parse_head(&file, Some(file.len() as u64)).expect("заголовок");
            assert_eq!((head.channels, head.rate, head.float), (2, 48_000, float));
            let data = &file[head.data_start as usize..(head.data_start + head.data_len) as usize];
            let mono = decode_mono(&head, data);
            assert_eq!(mono.len(), 3);
            assert!(mono[0].abs() < 1e-3, "{bits} бит: {:?}", mono);
            assert!((mono[1] - 0.25).abs() < 1e-3);
            assert!((mono[2] + 0.5).abs() < 1e-3);
        }
        assert_eq!(parse_head(b"RIFF\0\0\0\0AVI LIST", None), None);
        // блок data без длины — до конца файла
        let mut file = wav(1, 44_100, 16, false, &[vec![0.1], vec![0.2]]);
        let at = file.len() - 4 - 4;
        file[at..at + 4].copy_from_slice(&0u32.to_le_bytes());
        let head = parse_head(&file, Some(file.len() as u64)).unwrap();
        assert_eq!(head.data_len, 4);
    }

    #[test]
    fn loop_pieces_land_in_place() {
        let item = StemItem {
            url: "/media/x/stem/1/0".into(),
            position: 36.0,
            soffs: 2.0,
            length: 20.0,
        };
        // петля 40–77 с: элемент 36–56 даёт кусок 40–56, в файле с 6 до 22 с
        assert_eq!(piece(&item, 40.0, 77.0), Some((6.0, 22.0, 0.0)));
        let late = StemItem {
            position: 66.0,
            ..item.clone()
        };
        assert_eq!(piece(&late, 40.0, 77.0), Some((2.0, 13.0, 26.0)));
        let gone = StemItem {
            position: 86.0,
            ..item
        };
        assert_eq!(piece(&gone, 40.0, 77.0), None);
        let mut out = vec![0.0; 5];
        place(&mut out, 3, &[1.0, 1.0, 1.0]);
        place(&mut out, 9, &[1.0]);
        assert_eq!(out, vec![0.0, 0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn resampling_keeps_pitch_and_length() {
        let tone: Vec<f32> = (0..44_100)
            .map(|n| (std::f32::consts::TAU * 1000.0 * n as f32 / 44_100.0).sin() * 0.5)
            .collect();
        let up = resample(&tone, 44_100, 48_000);
        assert_eq!(up.len(), 48_000);
        // где-то в середине: та же синусоида на новой частоте
        for n in [10_000usize, 20_003, 30_011] {
            let want = (std::f32::consts::TAU * 1000.0 * n as f32 / 48_000.0).sin() * 0.5;
            assert!((up[n] - want).abs() < 1e-3, "кадр {n}: {} вместо {want}", up[n]);
        }
        assert_eq!(resample(&tone, 48_000, 48_000), tone);
    }

    #[test]
    fn without_a_recording_the_synth_sings() {
        let ask = SongAsk {
            recording: None,
            order: vec!["one".into(), "two".into()],
            rate: 8_000,
        };
        // адрес никуда не ведёт: без записи окно и не спрашивает программу
        let loaded = load(&Address::local(1), &ask, &|_, _| {});
        assert_eq!(loaded.synth, 2);
        assert_eq!(loaded.song.voices.len(), 2);
        assert_eq!(loaded.song.voices[0].len(), 30 * 8_000);
        assert!(loaded.song.music.is_empty());
        assert_eq!(loaded.detail, None);
    }
}
