//! Время кадров по заголовку MP4 — так, как его считает браузер на странице ученика.
//!
//! В видео с B-кадрами (камеры, x264) первый кадр в файле записан не на нуле, а на задержке
//! перестановки кадров, и список правок дорожки (`elst`) сдвигает его обратно на ноль. Браузер
//! этот сдвиг делает, декодер Windows — не всегда. Поэтому окно само читает заголовок и, если
//! декодер сдвиг пропустил, добавляет его к времени кадров ([`Timeline::correction`]).

use std::io;

/// Время кадров видеодорожки.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Timeline {
    /// Время первого кадра в порядке показа, как оно записано в дорожке, с.
    pub first: f64,
    /// Сдвиг по списку правок, с: кадр со временем `t` в дорожке браузер показывает в `t + shift`.
    pub shift: f64,
}

impl Timeline {
    /// Поправка ко времени кадров декодера. Декодер отдал первый кадр со временем `got`: если
    /// это время дорожки без сдвига, поправка — сдвиг; если сдвиг уже сделан, поправки нет.
    pub fn correction(&self, got: f64) -> f64 {
        let shifted = self.first + self.shift;
        if (got - shifted).abs() <= (got - self.first).abs() {
            0.0
        } else {
            self.shift
        }
    }
}

/// Больше заголовка не бывает: у часового видео таблицы кадров — единицы мегабайт.
const LARGEST_MOOV: u64 = 64 << 20;
/// Сколько первых кадров смотреть, чтобы найти первый в порядке показа: B-кадры переставляют
/// кадры внутри группы, а группа короче.
const FIRST_SAMPLES: usize = 64;

/// Прочитать время кадров видеодорожки. `read(offset, len)` читает кусок файла (может вернуть
/// меньше у конца), `size` — длина файла. `None` — в файле нет заголовка или видеодорожки.
pub fn timeline(
    read: &mut dyn FnMut(u64, usize) -> io::Result<Vec<u8>>,
    size: u64,
) -> io::Result<Option<Timeline>> {
    let mut offset = 0u64;
    while offset + 8 <= size {
        let head = read(offset, 16)?;
        let Some((kind, header, length)) = box_head(&head, size - offset) else {
            return Ok(None);
        };
        if &kind == b"moov" {
            if length > LARGEST_MOOV {
                return Err(bad("заголовок видео слишком большой"));
            }
            let body = read(offset + header, (length - header) as usize)?;
            if (body.len() as u64) < length - header {
                return Err(bad("заголовок видео оборвался"));
            }
            return Ok(movie(&body));
        }
        offset += length;
    }
    Ok(None)
}

/// Прочитать время кадров из файла на диске.
pub fn timeline_of_file(path: &std::path::Path) -> io::Result<Option<Timeline>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    timeline(
        &mut |offset, len| {
            file.seek(SeekFrom::Start(offset))?;
            let mut buf = Vec::with_capacity(len);
            (&mut file).take(len as u64).read_to_end(&mut buf)?;
            Ok(buf)
        },
        size,
    )
}

fn bad(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_string())
}

/// Тип, длина заголовка и длина коробки; `room` — сколько байт до конца того, что вокруг.
fn box_head(head: &[u8], room: u64) -> Option<([u8; 4], u64, u64)> {
    let size = u64::from(u32::from_be_bytes(head.get(0..4)?.try_into().ok()?));
    let kind: [u8; 4] = head.get(4..8)?.try_into().ok()?;
    let (header, length) = match size {
        0 => (8, room),
        1 => (16, u64::from_be_bytes(head.get(8..16)?.try_into().ok()?)),
        n => (8, n),
    };
    (length >= header && length <= room).then_some((kind, header, length))
}

/// Коробки внутри `data`: тип и содержимое.
fn children(data: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    let mut rest = data;
    std::iter::from_fn(move || {
        let (kind, header, length) = box_head(rest, rest.len() as u64)?;
        let body = &rest[header as usize..length as usize];
        rest = &rest[length as usize..];
        Some((kind, body))
    })
}

fn child<'a>(data: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    children(data).find(|(k, _)| k == kind).map(|(_, body)| body)
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(data: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(data.get(at..at + 8)?.try_into().ok()?))
}

/// Масштаб времени из `mvhd` или `mdhd`: у версии 1 даты по 8 байт.
fn timescale(full_box: &[u8]) -> Option<u32> {
    let at = if *full_box.first()? == 1 { 20 } else { 12 };
    u32_at(full_box, at).filter(|ts| *ts > 0)
}

fn movie(moov: &[u8]) -> Option<Timeline> {
    let movie_scale = timescale(child(moov, b"mvhd")?)?;
    children(moov)
        .filter(|(kind, _)| kind == b"trak")
        .find_map(|(_, trak)| track(trak, movie_scale))
}

fn track(trak: &[u8], movie_scale: u32) -> Option<Timeline> {
    let mdia = child(trak, b"mdia")?;
    let hdlr = child(mdia, b"hdlr")?;
    if hdlr.get(8..12)? != b"vide" {
        return None;
    }
    let scale = f64::from(timescale(child(mdia, b"mdhd")?)?);
    let stbl = child(child(mdia, b"minf")?, b"stbl")?;
    let first = first_shown(stbl)? as f64 / scale;
    let shift = child(trak, b"edts")
        .and_then(|edts| child(edts, b"elst"))
        .and_then(|elst| edits(elst, f64::from(movie_scale), scale))
        .unwrap_or(0.0);
    Some(Timeline { first, shift })
}

/// Сдвиг по списку правок, как у браузера: пустые правки в начале — задержка, первая непустая
/// начинает показ дорожки с `media_time`.
fn edits(elst: &[u8], movie_scale: f64, scale: f64) -> Option<f64> {
    let version = *elst.first()?;
    let count = u32_at(elst, 4)? as usize;
    let entry = if version == 1 { 20 } else { 12 };
    let mut delay = 0.0;
    for k in 0..count {
        let at = 8 + k * entry;
        let (duration, media_time) = if version == 1 {
            (u64_at(elst, at)? as f64, u64_at(elst, at + 8)? as i64)
        } else {
            (
                f64::from(u32_at(elst, at)?),
                i64::from(u32_at(elst, at + 4)? as i32),
            )
        };
        if media_time == -1 {
            delay += duration / movie_scale;
            continue;
        }
        return Some(delay - media_time as f64 / scale);
    }
    (delay > 0.0).then_some(delay)
}

/// Самое раннее время показа среди первых кадров дорожки, в единицах дорожки.
fn first_shown(stbl: &[u8]) -> Option<i64> {
    let stts = child(stbl, b"stts")?;
    let mut times = Vec::with_capacity(FIRST_SAMPLES);
    let mut dts = 0i64;
    'runs: for k in 0..u32_at(stts, 4)? as usize {
        let count = u32_at(stts, 8 + k * 8)?;
        let delta = i64::from(u32_at(stts, 12 + k * 8)?);
        for _ in 0..count {
            if times.len() == FIRST_SAMPLES {
                break 'runs;
            }
            times.push(dts);
            dts += delta;
        }
    }
    if let Some(ctts) = child(stbl, b"ctts") {
        let signed = *ctts.first()? == 1;
        let mut sample = 0;
        'offsets: for k in 0..u32_at(ctts, 4)? as usize {
            let count = u32_at(ctts, 8 + k * 8)?;
            let raw = u32_at(ctts, 12 + k * 8)?;
            // в версии 0 сдвиг беззнаковый, но кодировщики пишут туда и отрицательные
            let offset = if signed || raw > i32::MAX as u32 {
                i64::from(raw as i32)
            } else {
                i64::from(raw)
            };
            for _ in 0..count {
                let Some(time) = times.get_mut(sample) else {
                    break 'offsets;
                };
                *time += offset;
                sample += 1;
            }
        }
    }
    times.into_iter().min()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe() -> std::path::PathBuf {
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("data")
            .join("probe.mp4")
    }

    #[test]
    fn the_probe_starts_after_the_b_frame_delay_and_the_edit_shifts_it_back() {
        let timeline = timeline_of_file(&probe()).unwrap().expect("видеодорожка");
        assert!((timeline.first - 0.08).abs() < 1e-9, "{timeline:?}");
        assert!((timeline.shift + 0.08).abs() < 1e-9, "{timeline:?}");
        // декодер без сдвига отдаёт первый кадр на 0.08 — поправка −0.08; со сдвигом — на нуле
        assert!((timeline.correction(0.08) + 0.08).abs() < 1e-9);
        assert_eq!(timeline.correction(0.0), 0.0);
        assert_eq!(timeline.correction(0.001), 0.0);
    }

    /// Коробка из типа и содержимого.
    fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        out
    }

    fn full(version: u8, rest: &[u8]) -> Vec<u8> {
        let mut out = vec![version, 0, 0, 0];
        out.extend_from_slice(rest);
        out
    }

    fn words(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_be_bytes()).collect()
    }

    /// Файл: видеодорожка 25 кадров/с в масштабе 25, список правок `edits`, сдвиги `ctts`, а
    /// `mdat` — до заголовка, как у камер.
    fn file(edits: Option<Vec<u8>>, ctts: Option<Vec<u8>>, handler: &[u8; 4]) -> Vec<u8> {
        let mvhd = boxed(b"mvhd", &full(0, &words(&[0, 0, 1000, 4000])));
        let mdhd = boxed(b"mdhd", &full(0, &words(&[0, 0, 25, 100])));
        let mut hdlr_body = full(0, &words(&[0]));
        hdlr_body.extend_from_slice(handler);
        hdlr_body.extend_from_slice(&[0; 12]);
        let hdlr = boxed(b"hdlr", &hdlr_body);
        let mut stbl = boxed(b"stts", &full(0, &words(&[1, 100, 1])));
        if let Some(ctts) = ctts {
            stbl.extend(boxed(b"ctts", &ctts));
        }
        let minf = boxed(b"minf", &boxed(b"stbl", &stbl));
        let mdia = boxed(b"mdia", &[mdhd, hdlr, minf].concat());
        let mut trak = Vec::new();
        if let Some(elst) = edits {
            trak.extend(boxed(b"edts", &boxed(b"elst", &elst)));
        }
        trak.extend(mdia);
        let moov = boxed(b"moov", &[mvhd, boxed(b"trak", &trak)].concat());
        [boxed(b"ftyp", b"isom\0\0\0\0"), boxed(b"mdat", &[7; 300]), moov].concat()
    }

    fn read(data: &[u8]) -> io::Result<Option<Timeline>> {
        timeline(
            &mut |offset, len| {
                let from = (offset as usize).min(data.len());
                Ok(data[from..(from + len).min(data.len())].to_vec())
            },
            data.len() as u64,
        )
    }

    #[test]
    fn the_header_after_the_frames_is_found_too() {
        // B-кадры: кадры 0, 1, 2… показываются в 2, 1, 3…: первым — кадр 1; правка — с 2/25
        let ctts = full(0, &words(&[3, 1, 2, 1, 0, 98, 1]));
        let elst = full(0, &words(&[1, 4000, 2, 0x0001_0000]));
        let timeline = read(&file(Some(elst), Some(ctts), b"vide")).unwrap().unwrap();
        assert!(
            (timeline.first - 1.0 / 25.0).abs() < 1e-9,
            "кадр 1 без сдвига — самый ранний: {timeline:?}"
        );
        assert!((timeline.shift + 2.0 / 25.0).abs() < 1e-9);
    }

    #[test]
    fn an_empty_edit_delays_the_video_and_no_edits_mean_no_shift() {
        // пустая правка на 1.5 с, потом показ с нуля: видео начинается на 1.5 с (версия 1)
        let mut elst = full(1, &words(&[2]));
        for (duration, media_time) in [(1500u64, -1i64), (4000, 0)] {
            elst.extend_from_slice(&duration.to_be_bytes());
            elst.extend_from_slice(&media_time.to_be_bytes());
            elst.extend_from_slice(&[0, 1, 0, 0]);
        }
        let timeline = read(&file(Some(elst), None, b"vide")).unwrap().unwrap();
        assert_eq!(
            timeline,
            Timeline {
                first: 0.0,
                shift: 1.5
            }
        );
        let plain = read(&file(None, None, b"vide")).unwrap().unwrap();
        assert_eq!(
            plain,
            Timeline {
                first: 0.0,
                shift: 0.0
            }
        );
        assert_eq!(plain.correction(0.0), 0.0);
    }

    #[test]
    fn a_file_without_video_has_no_timeline() {
        assert_eq!(read(&file(None, None, b"soun")).unwrap(), None);
        assert_eq!(read(b"not an mp4 at all").unwrap(), None);
        assert_eq!(read(&[]).unwrap(), None);
    }
}
