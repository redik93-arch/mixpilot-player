//! Слух: скачивание моделей, продолжение, распаковка. Хранилище подставное, архивы настоящие.

#[path = "common/site.rs"]
mod site;

use mixpilot_mchat::ears::{self, EarsSync, Part, Phase};
use mixpilot_mchat::journal::Journal;
use mixpilot_mchat::log::Log;
use mixpilot_mchat::media::Timing;
use mixpilot_mchat::scrub::Scrubber;
use mixpilot_mchat::{api, files};
use site::{clean, scratch, wait_for, Answer, Asked, Site};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Архив .tar.bz2 из таких файлов в папке `pack`.
fn packed(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut archive = tar::Builder::new(bzip2::write::BzEncoder::new(
        Vec::new(),
        bzip2::Compression::fast(),
    ));
    for (name, bytes) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        archive
            .append_data(&mut header, format!("pack/{name}"), *bytes)
            .unwrap();
    }
    let mut out = archive.into_inner().unwrap();
    out.flush().unwrap();
    out.finish().unwrap()
}

fn archive() -> Vec<u8> {
    // шум не сжимается: архив длиннее одного куска сети
    let mut noise = Vec::new();
    let mut x: u32 = 7;
    for _ in 0..200_000 {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        noise.push((x >> 24) as u8);
    }
    packed(&[
        ("readme.md", b"nobody needs it"),
        ("model.onnx", &noise),
        ("tokens.txt", "а 1\nб 2\n".as_bytes()),
    ])
}

const VOICE: &[u8] = b"voices of people";

fn parts(site: &str) -> Vec<Part> {
    let archive = archive();
    vec![
        Part {
            url: format!("{site}/words.tar.bz2"),
            size: archive.len() as u64,
            sha256: files::sha256_of(&archive),
            take: vec![
                ("model.onnx".into(), "words.onnx".into()),
                ("tokens.txt".into(), "words.txt".into()),
            ],
        },
        Part {
            url: format!("{site}/voice.onnx"),
            size: VOICE.len() as u64,
            sha256: files::sha256_of(VOICE),
            take: vec![(String::new(), "voices.onnx".into())],
        },
    ]
}

/// Хранилище, которое умеет продолжать с середины.
fn serve(asked: &Asked) -> Answer {
    let bytes = match asked.path.as_str() {
        "/words.tar.bz2" => archive(),
        "/voice.onnx" => VOICE.to_vec(),
        _ => return Answer::status(404),
    };
    let from = asked.header("range").strip_prefix("bytes=");
    let from: Option<usize> = from.and_then(|range| range.strip_suffix('-')?.parse().ok());
    let mut answer = Answer::bytes(bytes[from.unwrap_or(0)..].to_vec());
    answer.status = if from.is_some() { 206 } else { 200 };
    answer
}

struct Setup {
    dir: PathBuf,
    ears: Arc<EarsSync>,
    runtime: tokio::runtime::Runtime,
}

fn ears(dir: &Path, site: &str) -> Arc<EarsSync> {
    let quick = Duration::from_millis(20);
    EarsSync::new(
        api::client(),
        dir,
        parts(site),
        Arc::new(Log::new(&dir.join("logs"))),
        Arc::new(Journal::open(
            dir.join("events"),
            "0.4.0",
            Scrubber::new(&[], None, None),
        )),
        Timing {
            tries: 4,
            pause: quick,
            pause_max: quick,
            stall: Duration::from_secs(5),
        },
        Arc::new(|| {}),
    )
}

fn setup(site: &str, name: &str) -> Setup {
    let dir = scratch(&format!("ears-{name}"));
    let ears = ears(&dir, site);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    Setup { dir, ears, runtime }
}

impl Setup {
    fn start(&self) {
        let _here = self.runtime.enter();
        self.ears.start();
    }

    fn wait(&self) -> ears::Ears {
        wait_for("скачивание кончится", || {
            self.ears.view().phase == Phase::Idle
        });
        self.ears.view()
    }
}

#[test]
fn models_are_fetched_once_and_unpacked() {
    let site = Site::new(serve);
    let setup = setup(&site.url, "once");
    let view = setup.ears.view();
    assert!(!view.ready);
    assert_eq!(view.need, archive().len() as u64 + VOICE.len() as u64);
    assert_eq!(view.done, 0);

    setup.start();
    let view = setup.wait();
    assert_eq!((view.ready, view.error.as_str()), (true, ""));
    assert_eq!(view.done, view.need);
    let dir = setup.ears.dir().to_path_buf();
    let mut names = files::names(&dir);
    names.sort();
    assert_eq!(
        names,
        ["voices.onnx", "words.onnx", "words.txt"],
        "архив и начатое убраны"
    );
    assert_eq!(std::fs::read(dir.join("words.onnx")).unwrap().len(), 200_000);
    assert_eq!(
        std::fs::read_to_string(dir.join("words.txt")).unwrap(),
        "а 1\nб 2\n"
    );
    assert_eq!(std::fs::read(dir.join("voices.onnx")).unwrap(), VOICE);

    // второй раз качать нечего: ни сейчас, ни после перезапуска
    let asked = site.count();
    setup.start();
    assert!(ears(&setup.dir, &site.url).view().ready);
    assert_eq!(setup.ears.view().phase, Phase::Idle);
    assert_eq!(site.count(), asked);
    clean(&setup.dir);
}

#[test]
fn a_lost_connection_goes_on_from_the_same_place() {
    let tries = Arc::new(AtomicUsize::new(0));
    let count = tries.clone();
    let site = Site::new(move |asked: &Asked| {
        let answer = serve(asked);
        match count.fetch_add(1, Ordering::SeqCst) {
            0 => answer.cut(90_000),
            1 => Answer::status(503),
            _ => answer,
        }
    });
    let setup = setup(&site.url, "lost");
    setup.start();
    let view = setup.wait();
    assert_eq!((view.ready, view.error.as_str()), (true, ""));
    let asked = site.asked("/words.tar.bz2");
    assert_eq!(asked.len(), 3);
    assert_eq!(asked[0].header("range"), "");
    assert_eq!(asked[2].header("range"), "bytes=90000-");
    clean(&setup.dir);
}

#[test]
fn a_stopped_download_goes_on_next_time() {
    let slow = |asked: &Asked| {
        let whole = serve(asked);
        let pieces = whole
            .body
            .chunks(20_000)
            .map(|piece| (Duration::from_millis(80), piece.to_vec()));
        Answer {
            pieces: pieces.collect(),
            body: Vec::new(),
            ..whole
        }
    };
    let site = Site::new(slow);
    let setup = setup(&site.url, "stop");
    setup.start();
    assert_eq!(setup.ears.view().phase, Phase::Downloading);
    wait_for("первые байты", || setup.ears.view().done > 0);
    setup.ears.stop();
    let view = setup.wait();
    assert_eq!((view.ready, view.error.as_str()), (false, ""));
    assert!(view.done > 0 && view.done < view.need, "{view:?}");

    site.answer(serve);
    setup.start();
    assert!(setup.wait().ready);
    assert!(site.asked("/words.tar.bz2")[1]
        .header("range")
        .starts_with("bytes="));
    clean(&setup.dir);
}

#[test]
fn wrong_bytes_never_become_a_model() {
    let site = Site::new(|asked: &Asked| {
        let mut answer = serve(asked);
        if asked.path == "/words.tar.bz2" {
            answer.body.iter_mut().for_each(|byte| *byte ^= 1);
        }
        answer
    });
    let setup = setup(&site.url, "wrong");
    setup.start();
    let view = setup.wait();
    assert!(!view.ready);
    assert!(view.error.contains("скачался с ошибкой"), "{}", view.error);
    assert_eq!(files::names(setup.ears.dir()), Vec::<String>::new());

    // файла нет совсем: повторять незачем
    site.answer(|_: &Asked| Answer::status(404));
    let before = site.count();
    setup.start();
    let view = setup.wait();
    assert!(view.error.contains("нет такого файла"), "{}", view.error);
    assert_eq!(site.count(), before + 1);
    clean(&setup.dir);
}

/// Имена файлов — те, что ждёт программа, которая слушает; суммы и длины похожи на настоящие.
#[test]
fn the_real_list_is_whole() {
    let parts = ears::parts();
    let mut names: Vec<&str> = parts
        .iter()
        .flat_map(|part| part.take.iter().map(|(_, name)| name.as_str()))
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "sounds-names.csv",
            "sounds.onnx",
            "voices.onnx",
            "words-decoder.onnx",
            "words-encoder.onnx",
            "words-joiner.onnx",
            "words-license.txt",
            "words-tokens.txt",
        ]
    );
    for part in &parts {
        assert!(part
            .url
            .starts_with("https://github.com/k2-fsa/sherpa-onnx/releases/download/"));
        assert!(part.sha256.len() == 64 && part.sha256.bytes().all(|b| b.is_ascii_hexdigit()));
    }
    assert_eq!(parts.iter().map(|part| part.size).sum::<u64>(), 242_939_482);
}
