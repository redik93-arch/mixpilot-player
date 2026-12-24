//! Системный декодер (Media Foundation в Windows, AVFoundation на Mac) расшифровывает пробное видео
//! `tests/data/probe.mp4`: 2 с, 25 кадров в секунду, 320×180, H.264 High с B-кадрами, ключевой кадр
//! раз в секунду, как у видео уроков. Цвет кадра номер k — RGB (5k, 128, 255 − 5k). Сделано так:
//!
//! ```text
//! ffmpeg -f lavfi -i "color=c=black:s=320x180:r=25:d=2" \
//!   -vf "format=rgb24,geq=r='mod(N*5\,256)':g='128':b='255-mod(N*5\,256)',format=yuv420p" \
//!   -c:v libx264 -preset veryslow -crf 18 -g 25 -movflags +faststart -an probe.mp4
//! ```
#![cfg(any(windows, target_os = "macos"))]

use mixpilot_video::mp4::timeline_of_file;
use mixpilot_video::{open, Frame, Player, Source, State};
#[cfg(windows)]
use std::io::{BufRead, BufReader, Write};
#[cfg(windows)]
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn probe() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("data")
        .join("probe.mp4")
}

fn probe_url() -> String {
    probe().to_str().expect("путь").to_string()
}

/// Пробное видео с временем кадров, как у браузера.
fn open_probe() -> Box<dyn Source> {
    let timeline = timeline_of_file(&probe()).expect("заголовок читается");
    assert!(timeline.is_some(), "в пробе есть видеодорожка");
    open(&probe_url(), timeline).expect("видео открывается")
}

/// Цвет середины кадра.
fn middle(frame: &Frame) -> [u8; 3] {
    let (w, h) = (frame.width as usize, frame.height as usize);
    let at = (h / 2 * w + w / 2) * 4;
    [frame.rgba[at], frame.rgba[at + 1], frame.rgba[at + 2]]
}

fn colour(k: u32) -> [u8; 3] {
    let red = (k * 5 % 256) as u8;
    [red, 128, 255 - red]
}

/// Цвета сходятся с точностью сжатия и пересчёта YUV → RGB.
fn close(got: [u8; 3], want: [u8; 3]) -> bool {
    got.iter()
        .zip(want)
        .all(|(a, b)| (i32::from(*a) - i32::from(b)).abs() <= 16)
}

#[test]
fn every_frame_comes_in_order_with_its_colour() {
    let mut video = open_probe();
    assert_eq!(video.size(), (320, 180));
    let duration = video.duration().expect("длина видео известна");
    assert!((duration - 2.0).abs() < 0.05, "длина {duration}");
    let mut k = 0;
    while let Some(frame) = video.next().expect("кадр расшифровывается") {
        assert!(
            (frame.time - f64::from(k) / 25.0).abs() < 0.002,
            "кадр {k} пришёл с временем {}",
            frame.time
        );
        assert_eq!((frame.width, frame.height), (320, 180));
        assert_eq!(frame.rgba.len(), 320 * 180 * 4);
        assert!(
            close(middle(&frame), colour(k)),
            "кадр {k}: {:?}, ждали {:?}",
            middle(&frame),
            colour(k)
        );
        assert_eq!(frame.rgba[3], 255);
        k += 1;
    }
    assert_eq!(k, 50, "кадров в видео");
}

/// Кадры после перемотки к `target`: каждый со своим цветом, первый — не позже чем на 0.1 с
/// после `target` (Windows начинает с ключевого кадра до него, macOS — с кадра чуть раньше, Wine —
/// около него).
fn after_seek(video: &mut dyn Source, target: f64) -> Vec<f64> {
    video.seek(target).expect("перемотка");
    let mut times = Vec::new();
    while let Some(frame) = video.next().expect("кадр после перемотки") {
        let k = (frame.time * 25.0).round() as u32;
        assert!(
            close(middle(&frame), colour(k)),
            "кадр {} с: {:?}, у кадра {k} цвет {:?}",
            frame.time,
            middle(&frame),
            colour(k)
        );
        times.push(frame.time);
    }
    let first = times.first().copied().expect("после перемотки есть кадры");
    assert!(
        first <= target + 0.1,
        "первый кадр после перемотки к {target} — {first} с"
    );
    // Wine и macOS могут подписать первый кадр временем начала чтения: первый шаг бывает короче
    assert!(
        times
            .windows(2)
            .skip(1)
            .all(|w| (w[1] - w[0] - 0.04).abs() < 0.002)
            && times
                .windows(2)
                .next()
                .is_none_or(|w| w[1] - w[0] > 0.0 && w[1] - w[0] < 0.042),
        "кадры подряд: {times:?}"
    );
    assert!((times.last().unwrap() - 1.96).abs() < 0.002, "{times:?}");
    times
}

#[test]
fn after_a_seek_every_frame_has_its_own_time() {
    let mut video = open_probe();
    after_seek(&mut *video, 1.5);
    after_seek(&mut *video, 0.3);
    after_seek(&mut *video, 1.0);
}

/// Как в окне ученика: плеер открывает пробу в своём потоке и показывает кадр часов — на ходу, после
/// прыжка назад на паузе и после шага вперёд. После перемотки Wine начинает не с ключевого кадра, а
/// около нужного (см. [`after_seek`]): там кадр бывает до 0.1 с позже часов.
#[test]
fn the_player_shows_the_frame_of_the_clock() {
    let mut player = Player::start(|| Ok(open_probe()), Arc::new(|| {}));
    // Открытие ждём отдельно от показа: самое первое видео Windows на машине GitHub открывала и 10 с.
    let until = Instant::now() + Duration::from_secs(60);
    while player.state() == State::Opening && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        matches!(player.state(), State::Ready { .. }),
        "видео не открылось: {:?}",
        player.state()
    );
    for (t, playing, late) in [(1.0, true, 0.0), (0.4, false, 0.1), (1.52, false, 0.0)] {
        let want = (t * 25.0_f64 + 1e-9).floor() / 25.0;
        let fits = |shown: f64| shown > want - 0.002 && shown < want + late + 0.002;
        let until = Instant::now() + Duration::from_secs(10);
        let mut last = None;
        while Instant::now() < until && !player.shown().is_some_and(fits) {
            if let Some(frame) = player.update(t, playing) {
                last = Some(frame);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let frame = last.unwrap_or_else(|| panic!("часы на {t} с: кадра нет, {:?}", player.state()));
        assert!(fits(frame.time), "часы на {t} с: на экране кадр {} с", frame.time);
        let k = (frame.time * 25.0).round() as u32;
        assert!(
            close(middle(&frame), colour(k)),
            "кадр {} с: {:?}, у кадра {k} цвет {:?}",
            frame.time,
            middle(&frame),
            colour(k)
        );
    }
}

#[cfg(windows)]
#[test]
fn the_video_comes_over_http_as_from_the_program() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("порт");
    let port = listener.local_addr().expect("порт").port();
    let body = std::fs::read(probe()).expect("пробное видео");
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let body = body.clone();
            std::thread::spawn(move || serve(stream, &body));
        }
    });
    let timeline = timeline_of_file(&probe()).expect("заголовок читается");
    let mut video = open(&format!("http://127.0.0.1:{port}/media/probe/video"), timeline)
        .expect("видео по http открывается");
    assert_eq!(video.size(), (320, 180));
    after_seek(&mut *video, 1.0);
}

/// Отдавать файл, как сервер программы MixPilot: GET и HEAD, куски по `Range`.
#[cfg(windows)]
fn serve(stream: TcpStream, body: &[u8]) {
    let mut reader = BufReader::new(stream.try_clone().expect("поток"));
    let mut stream = stream;
    loop {
        let mut request = String::new();
        if reader.read_line(&mut request).unwrap_or(0) == 0 {
            return;
        }
        let mut range = None;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                return;
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                if name.eq_ignore_ascii_case("range") {
                    range = value.trim().strip_prefix("bytes=").map(str::to_string);
                }
            }
        }
        let head = request.starts_with("HEAD");
        let total = body.len();
        let (from, to) = match range.as_deref().and_then(|r| r.split_once('-')) {
            Some((a, b)) => {
                let from = a.parse::<usize>().unwrap_or(0).min(total);
                let to = b.parse::<usize>().map(|b| b + 1).unwrap_or(total).min(total);
                (from, to.max(from))
            }
            None => (0, total),
        };
        let status = if range.is_some() {
            "206 Partial Content"
        } else {
            "200 OK"
        };
        let mut answer = format!(
            "HTTP/1.1 {status}\r\nContent-Type: video/mp4\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\n",
            to - from
        );
        if range.is_some() {
            answer.push_str(&format!(
                "Content-Range: bytes {from}-{}/{total}\r\n",
                to.max(1) - 1
            ));
        }
        answer.push_str("\r\n");
        if stream.write_all(answer.as_bytes()).is_err() {
            return;
        }
        if !head && stream.write_all(&body[from..to]).is_err() {
            return;
        }
    }
}

/// На Mac декодер читает только файлы: чего нет на диске, того он и не открывает.
#[cfg(target_os = "macos")]
#[test]
fn a_missing_video_is_named() {
    let error = open("/нет/такого.mp4", None).err().expect("файла нет");
    assert!(error.contains("/нет/такого.mp4"), "{error}");
}
