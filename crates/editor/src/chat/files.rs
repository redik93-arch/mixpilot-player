//! Готовые файлы: каждый номер — mp3 с именем, тегами и обложкой.
//!
//! Номер сводится так, как он звучит в Studio: со своими фейдами, громкостью, эффектами дорожки и
//! мастера. Файлы делаются по нескольку сразу и появляются под своими именами только целыми. Что уже
//! сделано и не изменилось, второй раз не делается.

use super::tools::unopened;
use super::work::Place;
use super::{name_of, numbers_word};
use crate::editor::{db_text, Editor};
use id3::frame::{Picture, PictureType};
use id3::{Tag, TagLike, Version};
use mixpilot_assistant::names;
use mixpilot_assistant::plan::Plan;
use mixpilot_editor_audio::{Mixer, SourceBank};
use mixpilot_editor_core::{Project, Time, TrackId};
use mixpilot_mchat::files as disk;
use mp3lame_encoder::{Bitrate, Builder, Encoder, FlushGap, InterleavedPcm, Quality};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex, PoisonError};

/// Частота и поток готовых файлов.
const RATE: u32 = 48_000;
const BITRATE: Bitrate = Bitrate::Kbps320;
/// Кадров за один проход.
const BLOCK: usize = 8 * 1152;
/// Файлов сразу: остальные ядра остаются звуку и окну.
const AT_ONCE: usize = 4;
/// Сторона обложки, точек: больше проигрыватели не показывают, а файл растёт.
const COVER_SIDE: u32 = 1000;
const COVER_QUALITY: u8 = 88;
/// Больше стольких громких номеров не перечисляем, говорим, сколько их.
const LOUD_NAMED: usize = 6;

/// Что уже сделано.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Made {
    /// Папка с файлами. `None` — их ещё не делали.
    pub folder: Option<PathBuf>,
    /// Номер плана ([`mixpilot_assistant::plan::Number::id`]) и его файл.
    pub files: BTreeMap<u32, Ready>,
}

/// Готовый файл.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ready {
    pub name: String,
    /// Из чего он сделан: по этому видно, что номер с тех пор изменился.
    pub of: String,
}

#[derive(Debug)]
pub enum News {
    /// Готовая доля всей работы, от 0 до 1.
    Done(f32),
    End(End),
}

/// Чем кончилось.
#[derive(Debug, Default)]
pub struct End {
    /// Что теперь лежит в папке. `None` — неизвестно: остаётся то, что знали.
    pub made: Option<Made>,
    /// Сколько файлов записано сейчас и сколько не изменилось и осталось.
    pub written: usize,
    pub kept: usize,
    /// Сколько записано звука, с.
    pub seconds: f64,
    /// Какие номера громче полной шкалы и что с этим делать, словами.
    pub loud: Option<String>,
    pub failed: Option<String>,
}

impl End {
    pub(super) fn broken() -> End {
        End {
            failed: Some("работа оборвалась".into()),
            ..End::default()
        }
    }
}

/// Один файл.
struct Piece {
    number: u32,
    place: usize,
    track: TrackId,
    first: i64,
    last: i64,
    ready: Ready,
    title: String,
    artist: String,
}

/// Работа целиком. Собирается в окне, делается в своём потоке.
pub struct Job {
    folder: PathBuf,
    album: String,
    year: Option<i32>,
    cover: Option<PathBuf>,
    project: Arc<Project>,
    bank: SourceBank,
    pieces: Vec<Piece>,
    before: Made,
    /// Номера плана: файлов других номеров в папке быть не должно.
    numbers: BTreeSet<u32>,
}

impl Job {
    /// Собрать работу. `wanted` — номера, которые просят; `None` — все. Сделанное раньше, что с тех
    /// пор изменилось, переделывается тоже: иначе в папке оказались бы файлы со старыми именами.
    pub fn new(
        editor: &Editor,
        plan: &Plan,
        wanted: Option<&[u32]>,
        place: &dyn Fn(u32) -> Option<Place>,
        before: &Made,
        cover: Option<&Path>,
    ) -> Result<Job, String> {
        let project = editor.session().snapshot();
        let album = match plan.album.trim() {
            "" => editor.project_name(),
            album => album.to_string(),
        };
        let folder = folder(editor, &names::clean(&album), before)?;
        let before = if before.folder.as_ref() == Some(&folder) {
            before.clone()
        } else {
            Made::default()
        };
        let mut pieces = Vec::new();
        for (at, number) in plan.numbers.iter().enumerate() {
            let Some(spot) = place(number.id) else {
                continue;
            };
            let Some(track) = project.track(spot.track) else {
                continue;
            };
            if let Some(source) = track
                .items
                .iter()
                .map(|item| item.source)
                .find(|id| editor.file_of(*id).is_none())
            {
                let path = project
                    .source(source)
                    .map(|source| source.path.clone())
                    .unwrap_or_default();
                return Err(unopened(editor, source, Path::new(&path)));
            }
            let title = if number.title.is_empty() {
                &number.kind
            } else {
                &number.title
            };
            let artist = if number.performer.is_empty() {
                &number.kind
            } else {
                &number.performer
            };
            let of = json!([
                at,
                album,
                title,
                artist,
                number.kind,
                cover,
                track,
                project.master
            ]);
            let ready = Ready {
                name: format!("{}.mp3", names::file(at + 1, &number.kind, &number.title)),
                of: disk::sha256_of(of.to_string().as_bytes())[..16].to_string(),
            };
            let old = before.files.get(&number.id);
            let same = old == Some(&ready) && folder.join(&ready.name).is_file();
            let asked = wanted.is_some_and(|wanted| wanted.contains(&number.id));
            // сделанное раньше и устаревшее переделывается, даже если просили другой номер
            let stale = !same && (wanted.is_none() || old.is_some());
            if !asked && !stale {
                continue;
            }
            let alone = alone(&project, spot.track);
            // номер звучит раньше или позже, чем стоит на ленте, на задержку своей дорожки
            let first = spot.from.to_frames_ceil(RATE) + track.delay.to_frames_round(RATE);
            let last = alone.sound_end() + track.delay.min(Time::ZERO);
            pieces.push(Piece {
                number: number.id,
                place: at + 1,
                track: spot.track,
                first: first.max(0),
                last: last.to_frames_ceil(RATE),
                ready,
                title: title.clone(),
                artist: artist.clone(),
            });
        }
        if pieces.is_empty() {
            return Err("все файлы уже готовы, с тех пор ничего не изменилось".into());
        }
        Ok(Job {
            folder,
            year: year(&album),
            album,
            cover: cover.map(Path::to_path_buf),
            project,
            bank: editor.bank().clone(),
            pieces,
            before,
            numbers: plan.numbers.iter().map(|number| number.id).collect(),
        })
    }

    /// Сколько файлов сделается.
    pub fn count(&self) -> usize {
        self.pieces.len()
    }
}

/// Проект, в котором звучит одна дорожка: так номер слышно без соседей, но с мастером.
fn alone(project: &Project, track: TrackId) -> Project {
    let mut project = project.clone();
    project.tracks.retain(|own| own.id == track);
    for own in &mut project.tracks {
        let own = Arc::make_mut(own);
        (own.mute, own.solo) = (false, false);
    }
    project.master.mute = false;
    project
}

/// Папка готовых файлов: рядом с проектом, а у проекта без файла — рядом с записью. Чужую папку с
/// таким же именем программа не трогает.
fn folder(editor: &Editor, name: &str, before: &Made) -> Result<PathBuf, String> {
    let name = if name.is_empty() { "Номера" } else { name };
    let recording = || {
        let source = editor.project().sources.first()?;
        Path::new(&source.path).parent().map(Path::to_path_buf)
    };
    let beside = editor
        .session()
        .file()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .or_else(recording);
    let beside = beside.ok_or("некуда положить файлы: сохраните проект")?;
    let ours = |folder: &Path| before.folder.as_deref() == Some(folder);
    let free = |folder: &Path| ours(folder) || disk::names(folder).is_empty();
    let numbered = (2..100).map(|n| beside.join(format!("{name} ({n})")));
    let mut places = std::iter::once(beside.join(name)).chain(numbered);
    places
        .find(|folder| free(folder))
        .ok_or(format!("рядом слишком много папок «{name}»"))
}

/// Год из названия: «Служение 17 мая 2026».
fn year(album: &str) -> Option<i32> {
    let numbers = album
        .split(|c: char| !c.is_ascii_digit())
        .filter(|number| number.len() == 4);
    numbers
        .filter_map(|number| number.parse().ok())
        .rfind(|year| (1900..2100).contains(year))
}

/// Сделать файлы. Последним приходит [`News::End`].
pub fn make(job: Job, stop: &AtomicBool, tell: &(dyn Fn(News) + Sync)) {
    let end = match prepare(&job) {
        Ok(cover) => work(&job, cover.as_deref(), stop, tell),
        Err(why) => End {
            failed: Some(why),
            ..End::default()
        },
    };
    tell(News::End(end));
}

/// Завести папку и прочитать обложку.
fn prepare(job: &Job) -> Result<Option<Vec<u8>>, String> {
    std::fs::create_dir_all(&job.folder)
        .map_err(|e| format!("папка «{}» не создалась: {e}", name_of(&job.folder)))?;
    job.cover.as_deref().map(jpeg).transpose()
}

/// Обложка в JPEG разумного размера.
fn jpeg(path: &Path) -> Result<Vec<u8>, String> {
    let bad = |e: &dyn std::fmt::Display| format!("обложка «{}» не открылась: {e}", name_of(path));
    let picture = image::ImageReader::open(path).map_err(|e| bad(&e))?;
    let picture = picture
        .with_guessed_format()
        .map_err(|e| bad(&e))?
        .decode()
        .map_err(|e| bad(&e))?;
    let picture = if picture.width().max(picture.height()) > COVER_SIDE {
        picture.resize(COVER_SIDE, COVER_SIDE, image::imageops::FilterType::CatmullRom)
    } else {
        picture
    };
    let mut bytes = Vec::new();
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, COVER_QUALITY);
    picture
        .to_rgb8()
        .write_with_encoder(encoder)
        .map_err(|e| bad(&e))?;
    Ok(bytes)
}

fn work(job: &Job, cover: Option<&[u8]>, stop: &AtomicBool, tell: &(dyn Fn(News) + Sync)) -> End {
    let total: i64 = job
        .pieces
        .iter()
        .map(|piece| (piece.last - piece.first).max(0))
        .sum();
    let (next, frames) = (AtomicUsize::new(0), AtomicU64::new(0));
    let halt = AtomicBool::new(false);
    let results: Mutex<Vec<(usize, Result<f32, String>)>> = Mutex::new(Vec::new());
    let cores = std::thread::available_parallelism().map_or(2, usize::from);
    let workers = (cores / 2).clamp(1, AT_ONCE).min(job.pieces.len());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                let at = next.fetch_add(1, SeqCst);
                let Some(piece) = job.pieces.get(at) else {
                    return;
                };
                let mut done = |more: usize| {
                    let done = frames.fetch_add(more as u64, SeqCst) + more as u64;
                    tell(News::Done((done as f64 / total.max(1) as f64) as f32));
                    !stop.load(SeqCst) && !halt.load(SeqCst)
                };
                let result = match one(job, piece, cover, &mut done) {
                    Ok(Some(peak)) => Ok(peak),
                    Ok(None) => return,
                    Err(e) => {
                        // остальные файлы ждёт то же самое: кончилось место или пропала папка
                        halt.store(true, SeqCst);
                        Err(format!("«{}»: {e}", piece.ready.name))
                    }
                };
                results
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push((at, result));
            });
        }
    });
    let mut results = results.into_inner().unwrap_or_else(PoisonError::into_inner);
    results.sort_by_key(|(at, _)| *at);
    finish(job, results)
}

/// Навести порядок в папке: файлы под прежними именами и номера, которых в плане больше нет, уходят.
fn finish(job: &Job, results: Vec<(usize, Result<f32, String>)>) -> End {
    let mut end = End::default();
    let mut files = job.before.files.clone();
    let mut loud = Vec::new();
    for (at, result) in results {
        let piece = &job.pieces[at];
        match result {
            Ok(peak) => {
                // новый файл мог встать под прежним именем соседа: у того файла пока нет
                files.retain(|_, ready| ready.name != piece.ready.name);
                files.insert(piece.number, piece.ready.clone());
                end.written += 1;
                end.seconds += (piece.last - piece.first).max(0) as f64 / f64::from(RATE);
                if peak > 1.0 {
                    loud.push((piece.place, 20.0 * peak.log10()));
                }
            }
            Err(why) => end.failed = end.failed.or(Some(why)),
        }
    }
    files.retain(|number, _| job.numbers.contains(number));
    let names: BTreeSet<&str> = files.values().map(|ready| ready.name.as_str()).collect();
    for old in job
        .before
        .files
        .values()
        .filter(|old| !names.contains(old.name.as_str()))
    {
        let _ = std::fs::remove_file(job.folder.join(&old.name));
    }
    end.loud = too_loud(&loud, end.written, job.project.master.gain_db);
    end.kept = files.len().saturating_sub(end.written);
    end.made = Some(Made {
        folder: Some(job.folder.clone()),
        files,
    });
    end
}

/// Что сказать о номерах громче полной шкалы. `loud` — номер и на сколько он громче, дБ; `written` —
/// сколько файлов записано; `master` — громкость мастера: он звучит во всех файлах, и если его
/// подняли, дело скорее в нём, а не в дорожках.
fn too_loud(loud: &[(usize, f32)], written: usize, master: f32) -> Option<String> {
    let (loudest, above) = loud.iter().max_by(|a, b| a.1.total_cmp(&b.1))?;
    let db = |db: f32| db_text(db).trim_start_matches('+').to_string();
    let above = db(*above);
    let (what, whose) = if let [(only, _)] = loud {
        let what = format!("Номер {only} громче полной шкалы на {above} дБ. Местами он может хрипеть");
        (what, "его дорожку")
    } else {
        let which = if loud.len() > LOUD_NAMED {
            format!("{} {} из {written}", loud.len(), numbers_word(loud.len()))
        } else {
            let numbers: Vec<String> = loud.iter().map(|(place, _)| place.to_string()).collect();
            let (last, others) = numbers.split_last()?;
            format!("номера {} и {last}", others.join(", "))
        };
        let what = format!(
            "Громче полной шкалы {which}, сильнее всех номер {loudest}: на {above} дБ. Местами они могут \
             хрипеть"
        );
        (what, "их дорожки")
    };
    Some(if master > 0.0 {
        format!(
            "{what}: мастер поднят на {} дБ, а он входит в файлы. Верните его на 0 дБ, тихие номера \
             поднимите через «Элемент» → «Нормализовать»",
            db(master)
        )
    } else {
        format!("{what}: убавьте {whose}")
    })
}

/// Сделать один файл. Возвращает пик звука до сжатия; `None` — остановили.
fn one(
    job: &Job,
    piece: &Piece,
    cover: Option<&[u8]>,
    done: &mut dyn FnMut(usize) -> bool,
) -> io::Result<Option<f32>> {
    let path = job.folder.join(&piece.ready.name);
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let result = write(job, piece, cover, &part, done);
    match result {
        Ok(Some(peak)) => {
            disk::rename(&part, &path)?;
            Ok(Some(peak))
        }
        other => {
            let _ = std::fs::remove_file(&part);
            other
        }
    }
}

fn write(
    job: &Job,
    piece: &Piece,
    cover: Option<&[u8]>,
    part: &Path,
    done: &mut dyn FnMut(usize) -> bool,
) -> io::Result<Option<f32>> {
    let mut file = BufWriter::with_capacity(1 << 18, File::create(part)?);
    let tag = tag(job, piece, cover);
    tag.write_to(&mut file, Version::Id3v23)
        .map_err(io::Error::other)?;
    let start = file.stream_position()?;

    let project = alone(&job.project, piece.track);
    let mut mixer = Mixer::new(RATE);
    let mut mp3 = encoder()?;
    let mut sound = vec![0.0f32; BLOCK * 2];
    let mut bytes = Vec::with_capacity(mp3lame_encoder::max_required_buffer_size(BLOCK));
    let (mut at, mut peak) = (piece.first, 0.0f32);
    while at < piece.last {
        let frames = (piece.last - at).min(BLOCK as i64) as usize;
        let block = &mut sound[..frames * 2];
        mixer.render(&project, &job.bank, at, block);
        peak = block.iter().fold(peak, |peak, sample| peak.max(sample.abs()));
        bytes.clear();
        mp3.encode_to_vec(InterleavedPcm(&*block), &mut bytes)
            .map_err(sour)?;
        file.write_all(&bytes)?;
        at += frames as i64;
        if !done(frames) {
            return Ok(None);
        }
    }
    bytes.clear();
    bytes.reserve(mp3lame_encoder::max_required_buffer_size(0));
    mp3.flush_to_vec::<FlushGap>(&mut bytes).map_err(sour)?;
    file.write_all(&bytes)?;
    // первый кадр LAME оставляет пустым: в нём длина и запас по краям, а они известны только теперь
    let mut head = Vec::with_capacity(mp3.lame_tag_size());
    if mp3.lame_tag_encode_to_vec(&mut head).is_some() {
        file.seek(SeekFrom::Start(start))?;
        file.write_all(&head)?;
    }
    file.flush()?;
    file.get_ref().sync_all()?;
    Ok(Some(peak))
}

fn encoder() -> io::Result<Encoder> {
    let build = || -> Result<Encoder, mp3lame_encoder::BuildError> {
        Builder::new()
            .ok_or(mp3lame_encoder::BuildError::NoMem)?
            .with_num_channels(2)?
            .with_sample_rate(RATE)?
            .with_brate(BITRATE)?
            .with_quality(Quality::NearBest)?
            .with_to_write_vbr_tag(true)?
            .build()
    };
    build().map_err(sour)
}

/// LAME спрашивает, есть ли у процессора AVX2, а компилятор C отвечает из таблицы `__cpu_model`: она лежит в его
/// собственной библиотеке, которую Rust на Mac не подключает, и без таблицы половина программы для Intel не
/// собирается. Пустая таблица значит «AVX2 нет». Файлы от этого не меняются: кода для AVX2 в нашей сборке LAME нет.
#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
#[export_name = "__cpu_model"]
static CPU_MODEL: [u32; 4] = [0; 4];

fn sour(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(format!("кодирование mp3: {e}"))
}

/// Теги файла.
fn tag(job: &Job, piece: &Piece, cover: Option<&[u8]>) -> Tag {
    let mut tag = Tag::new();
    tag.set_title(&piece.title);
    tag.set_artist(&piece.artist);
    tag.set_album(&job.album);
    tag.set_track(piece.place as u32);
    if let Some(year) = job.year {
        tag.set_year(year);
    }
    if let Some(cover) = cover {
        tag.add_frame(Picture {
            mime_type: "image/jpeg".into(),
            picture_type: PictureType::CoverFront,
            description: String::new(),
            data: cover.to_vec(),
        });
    }
    tag
}

/// Чем кончилась работа, словами для человека.
pub fn in_words(end: &End) -> String {
    let named = end
        .made
        .as_ref()
        .and_then(|made| made.folder.as_deref())
        .map(name_of)
        .unwrap_or_default();
    let files = mixpilot_ui::page::plural(end.written, "файл", "файла", "файлов");
    let mut text = format!("Готово: {} {files} mp3 в папке «{named}»", end.written);
    if end.kept > 0 {
        let word = numbers_word(end.kept);
        text += &format!(". Ещё {} {word} не изменились, их файлы прежние", end.kept);
    }
    if let Some(loud) = &end.loud {
        text += &format!(". {loud}");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_year_comes_from_the_name() {
        assert_eq!(year("Служение 17 мая 2026"), Some(2026));
        assert_eq!(year("17.05.2026, вечер"), Some(2026));
        assert_eq!(
            [year("Служение 17 мая"), year("Псалом 1500"), year("20260517")],
            [None; 3]
        );
    }

    #[test]
    fn loud_numbers_are_told_once() {
        let told = |loud: &[(usize, f32)], master| too_loud(loud, 23, master).unwrap_or_default();
        assert_eq!(told(&[], 12.0), "");
        assert_eq!(
            told(&[(2, 3.21)], 0.0),
            "Номер 2 громче полной шкалы на 3,2 дБ. Местами он может хрипеть: убавьте его дорожку"
        );
        let five = [(5, 1.0), (10, 2.5), (13, 0.4), (20, 0.1), (21, 4.1)];
        assert_eq!(
            told(&five, -3.0),
            "Громче полной шкалы номера 5, 10, 13, 20 и 21, сильнее всех номер 21: на 4,1 дБ. Местами они \
             могут хрипеть: убавьте их дорожки"
        );
        // мастер подняли, и громкими стали почти все: дело в нём
        let many: Vec<(usize, f32)> = (1..=21).map(|place| (place, place as f32 * 0.6)).collect();
        assert_eq!(
            told(&many, 20.6),
            "Громче полной шкалы 21 номер из 23, сильнее всех номер 21: на 12,6 дБ. Местами они могут \
             хрипеть: мастер поднят на 20,6 дБ, а он входит в файлы. Верните его на 0 дБ, тихие номера \
             поднимите через «Элемент» → «Нормализовать»"
        );
    }
}
