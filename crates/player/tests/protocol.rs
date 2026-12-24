//! Плеер целиком: тест запускает настоящую программу, говорит с ней строками JSON, как это будет
//! делать приложение, и проверяет ответы, события и посчитанный звук. Звуковая карта здесь
//! `null`: в ручном режиме она считает звук по команде, поэтому проверки точны до сэмпла и не
//! зависят от скорости компьютера.

use mixpilot_engine::wav;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

const RATE: u32 = 48_000;
/// 5 мс затухания на 48 кГц и пара кадров запаса.
const FADE: usize = 242;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "mixpilot-audio-{}-{}-{name}",
            std::process::id(),
            NEXT.fetch_add(1, SeqCst)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Моно-файл 24 бита, как стемы на стенде.
fn write_wav(path: &Path, rate: u32, frames: usize, value: impl Fn(usize) -> i32) {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: rate,
        bits_per_sample: 24,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec).unwrap();
    for i in 0..frames {
        writer.write_sample(value(i)).unwrap();
    }
    writer.finalize().unwrap();
}

/// Файл с постоянным уровнем: по пику на выходе сразу видно гейн.
fn write_level(path: &Path, frames: usize, level: f64) {
    write_wav(path, RATE, frames, |_| (level * 8_388_608.0) as i32);
}

fn pattern(seed: usize, i: usize) -> i32 {
    ((i * 7_919 + seed * 104_729 + 1) % 16_000_000) as i32 - 8_000_000
}

struct Proc {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<Value>,
    next_id: u64,
    /// События, пришедшие между ответами.
    events: Vec<Value>,
}

impl Proc {
    fn start(args: &[&str]) -> Proc {
        let mut child = Command::new(env!("CARGO_BIN_EXE_mixpilot-audio"))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("плеер должен запуститься");
        let stdout = child.stdout.take().unwrap();
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                let value: Value = serde_json::from_str(&line)
                    .unwrap_or_else(|e| panic!("плеер написал не JSON ({e}): {line}"));
                if tx.send(value).is_err() {
                    break;
                }
            }
        });
        Proc {
            stdin: child.stdin.take(),
            child,
            lines,
            next_id: 0,
            events: Vec::new(),
        }
    }

    fn write(&mut self, body: &Value) {
        let stdin = self.stdin.as_mut().expect("stdin плеера ещё открыт");
        writeln!(stdin, "{body}").unwrap();
        stdin.flush().unwrap();
    }

    /// Отправить команду и дождаться ответа на неё. События по дороге складываются в `events`.
    fn request(&mut self, mut body: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        body["id"] = json!(id);
        self.write(&body);
        loop {
            let line = self
                .lines
                .recv_timeout(Duration::from_secs(20))
                .unwrap_or_else(|_| panic!("плеер не ответил на {body}"));
            if line.get("id") == Some(&json!(id)) {
                return line;
            }
            assert!(line.get("id").is_none(), "ответ на чужую команду: {line}");
            self.events.push(line);
        }
    }

    fn ok(&mut self, body: Value) -> Value {
        let reply = self.request(body.clone());
        assert_eq!(reply["ok"], json!(true), "команда {body} не прошла: {reply}");
        reply
    }

    fn fail(&mut self, body: Value, code: &str) -> Value {
        let reply = self.request(body.clone());
        assert_eq!(
            reply["ok"],
            json!(false),
            "команда {body} должна была не пройти: {reply}"
        );
        assert_eq!(reply["code"], json!(code), "{reply}");
        assert!(
            reply["error"].as_str().is_some_and(|text| !text.is_empty()),
            "{reply}"
        );
        reply
    }

    /// Забрать накопленные события одного вида.
    fn take(&mut self, kind: &str) -> Vec<Value> {
        let (matching, rest) = std::mem::take(&mut self.events)
            .into_iter()
            .partition(|e| e["event"] == json!(kind));
        self.events = rest;
        matching
    }

    /// Ждать событие, не отправляя команд (карта с часами).
    fn wait_event(&mut self, what: &str, accept: impl Fn(&Value) -> bool) -> Value {
        if let Some(index) = self.events.iter().position(&accept) {
            return self.events.remove(index);
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let line = self
                .lines
                .recv_timeout(left)
                .unwrap_or_else(|_| panic!("не дождались: {what}"));
            if accept(&line) {
                return line;
            }
            self.events.push(line);
        }
    }

    fn status(&mut self) -> Value {
        self.ok(json!({ "cmd": "status" }))
    }

    /// Посчитать `frames` кадров и вернуть пики по выходам.
    fn render(&mut self, frames: u64) -> Vec<f64> {
        let reply = self.ok(json!({ "cmd": "render", "frames": frames }));
        reply["peak"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect()
    }

    fn open_manual(&mut self, outs: usize) -> Value {
        self.ok(json!({ "cmd": "open", "host": "null", "manual": true, "outs": outs, "buffer": 256 }))
    }

    /// Закрыть stdin и дождаться выхода программы.
    fn finish(mut self) -> i32 {
        drop(self.stdin.take());
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status.code().unwrap_or(-1);
            }
            assert!(Instant::now() < deadline, "плеер не вышел после закрытия stdin");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn track(id: u32, out: usize, file: &Path) -> Value {
    json!({ "id": id, "name": format!("дорожка {id}"), "out": out, "items": [{ "file": file }] })
}

fn close_to(got: f64, want: f64) -> bool {
    (got - want).abs() < 1e-6
}

#[test]
fn stems_reach_their_outputs_bit_for_bit() {
    let dir = TempDir::new("exact");
    let (kick, bass) = (dir.path("бочка.wav"), dir.path("bass.wav"));
    write_wav(&kick, RATE, 60_000, |i| pattern(1, i));
    write_wav(&bass, RATE, 50_000, |i| pattern(2, i));
    let record = dir.path("out.wav");

    let mut p = Proc::start(&[]);
    let hello = p.ok(json!({ "cmd": "hello" }));
    assert_eq!(hello["name"], json!("mixpilot-audio"));
    assert_eq!(hello["protocol"], json!(1));
    assert!(hello["hosts"].as_array().unwrap().contains(&json!("null")));

    let opened = p.ok(json!({
        "cmd": "open", "host": "null", "manual": true, "outs": 4, "buffer": 256, "record": record,
    }));
    assert_eq!(
        (opened["outs"].as_u64(), opened["rate"].as_u64()),
        (Some(4), Some(48_000))
    );

    let loaded = p.ok(json!({
        "cmd": "load", "song": "урок 1", "activate": true,
        "tracks": [track(1, 1, &kick), track(2, 3, &bass)],
    }));
    assert_eq!(loaded["frames"], json!(60_000));
    assert_eq!(loaded["seconds"], json!(1.25));
    assert_eq!(loaded["tracks"], json!(2));
    assert_eq!(loaded["bytes"], json!(110_000 * 4));
    assert_eq!(
        (loaded["cached"].clone(), loaded["active"].clone()),
        (json!(false), json!(true))
    );
    let progress = p.take("loading");
    assert_eq!(progress.len(), 2, "по событию на файл");
    assert_eq!(
        progress[1],
        json!({ "event": "loading", "song": "урок 1", "done": 2, "total": 2 })
    );

    p.ok(json!({ "cmd": "play" }));
    assert_eq!(
        p.take("state"),
        vec![json!({ "event": "state", "playing": true, "ended": false, "pos": 0.0 })]
    );

    let peak = p.render(48_000);
    assert!(peak[0] > 0.9 && peak[2] > 0.9, "{peak:?}");
    assert_eq!(
        (peak[1], peak[3]),
        (0.0, 0.0),
        "в выходы 2 и 4 ничего не назначено"
    );
    assert_eq!(p.take("pos"), vec![json!({ "event": "pos", "pos": 1.0 })]);
    assert_eq!(p.status()["pos"], json!(1.0));

    // песня доигрывает до конца и сама останавливается
    p.render(48_000);
    assert_eq!(
        p.take("state"),
        vec![json!({ "event": "state", "playing": false, "ended": true, "pos": 1.25 })]
    );

    p.ok(json!({ "cmd": "close" }));
    assert_eq!(p.finish(), 0);

    // в файле записи ровно то, что ушло бы в драйвер
    let outs: Vec<Vec<f32>> = (0..4)
        .map(|ch| wav::read_channel(&record, ch).unwrap().1)
        .collect();
    assert_eq!(outs[0].len(), 96_000);
    for (i, &sample) in outs[0].iter().enumerate().take(60_000).skip(FADE) {
        assert_eq!(
            (sample as f64 * 8_388_608.0) as i32,
            pattern(1, i),
            "бочка, кадр {i}"
        );
    }
    for (i, &sample) in outs[2].iter().enumerate().take(50_000).skip(FADE) {
        assert_eq!(
            (sample as f64 * 8_388_608.0) as i32,
            pattern(2, i),
            "бас, кадр {i}"
        );
    }
    assert!(outs[0][0].abs() < 0.01, "пуск идёт через разгон, без щелчка");
    assert!(
        outs[2][50_000..].iter().all(|&s| s == 0.0),
        "бас кончился раньше песни"
    );
    assert!(
        outs[0][60_000..].iter().all(|&s| s == 0.0),
        "после конца песни тишина"
    );
    assert!(outs[1].iter().chain(&outs[3]).all(|&s| s == 0.0));
}

#[test]
fn transport_gain_mute_and_loop() {
    let dir = TempDir::new("transport");
    let (a, b) = (dir.path("a.wav"), dir.path("b.wav"));
    write_level(&a, 3 * RATE as usize, 0.5);
    write_level(&b, 3 * RATE as usize, 0.25);

    let mut p = Proc::start(&[]);
    p.open_manual(2);
    p.ok(
        json!({ "cmd": "load", "song": "s", "activate": true, "tracks": [track(1, 1, &a), track(7, 2, &b)] }),
    );
    p.ok(json!({ "cmd": "play" }));
    assert_eq!(p.take("state").len(), 1);
    assert_eq!(p.render(4_800), [0.5, 0.25]);

    // гейн дорожки: плавно за 20 мс, дальше ровно новое значение
    let reply = p.ok(json!({ "cmd": "gain", "track": 1, "db": -20 }));
    assert_eq!(reply["db"], json!(-20.0));
    let ramp = p.render(4_800)[0];
    assert!(
        ramp > 0.49 && ramp < 0.5,
        "переход начинается со старого уровня, без скачка: {ramp}"
    );
    let peak = p.render(480);
    assert!(close_to(peak[0], 0.05) && peak[1] == 0.25, "{peak:?}");

    // дорожки называются своими номерами, а не местом в списке
    p.ok(json!({ "cmd": "mute", "track": 7, "on": true }));
    p.render(4_800);
    assert_eq!(p.render(480)[1], 0.0);
    p.ok(json!({ "cmd": "mute", "track": 7, "on": false }));
    p.render(4_800);
    assert_eq!(p.render(480)[1], 0.25);
    p.fail(json!({ "cmd": "gain", "track": 2, "db": 0 }), "no-track");
    // JavaScript пишет «минус бесконечность» как null: это тишина
    p.ok(json!({ "cmd": "gain", "track": 1, "db": null }));
    p.render(4_800);
    assert_eq!(p.render(480)[0], 0.0);
    p.ok(json!({ "cmd": "gain", "track": 1, "db": 6.0206 }));
    p.render(4_800);
    assert!(close_to(p.render(480)[0], 1.0));
    let status = p.status();
    assert_eq!(status["tracks"][0]["gainDb"], json!(6.0206f32));
    assert_eq!(
        status["tracks"][1],
        json!({ "id": 7, "name": "дорожка 7", "out": 2, "gainDb": 0.0, "mute": false })
    );

    // перемотка на ходу: позиция прыгает после короткого затухания
    p.take("pos");
    assert_eq!(p.ok(json!({ "cmd": "seek", "pos": 2.0 }))["pos"], json!(2.0));
    assert!(
        p.take("pos").is_empty(),
        "пока звук затухает перед прыжком, позицию не сообщаем"
    );
    p.render(4_800);
    let pos = p.status()["pos"].as_f64().unwrap();
    let played = 2.0 + (4_800.0 - 240.0) / RATE as f64;
    assert!(
        (pos - played).abs() <= 2.5 / RATE as f64,
        "позиция {pos}, ждали около {played}"
    );

    // стоп держит позицию
    p.ok(json!({ "cmd": "stop" }));
    p.render(480);
    let stopped = p.take("state");
    assert_eq!(stopped.len(), 1);
    assert_eq!(
        (stopped[0]["playing"].clone(), stopped[0]["ended"].clone()),
        (json!(false), json!(false))
    );
    let held = p.status()["pos"].as_f64().unwrap();
    assert_eq!(p.render(4_800), [0.0, 0.0]);
    assert_eq!(p.status()["pos"].as_f64().unwrap(), held);

    // перемотка на стопе: сразу, одним событием
    p.take("pos");
    p.ok(json!({ "cmd": "seek", "pos": 1.0 }));
    assert_eq!(p.take("pos"), vec![json!({ "event": "pos", "pos": 1.0 })]);

    // петля полсекунды: за секунду проходим её ровно дважды и снова стоим в начале
    p.ok(json!({ "cmd": "loop", "start": 1.0, "end": 1.5 }));
    p.ok(json!({ "cmd": "repeat", "on": true }));
    p.ok(json!({ "cmd": "play" }));
    p.render(48_000);
    assert_eq!(p.status()["pos"], json!(1.0));
    assert_eq!(p.status()["loop"], json!({ "start": 1.0, "end": 1.5 }));
    p.render(12_000);
    assert_eq!(p.status()["pos"], json!(1.25));

    // повтор выключен: играем до конца песни
    p.ok(json!({ "cmd": "repeat", "on": false }));
    p.take("state");
    p.render(3 * 48_000);
    assert_eq!(
        p.take("state"),
        vec![json!({ "event": "state", "playing": false, "ended": true, "pos": 3.0 })]
    );

    // с конца можно начать заново
    p.ok(json!({ "cmd": "seek", "pos": 0 }));
    p.ok(json!({ "cmd": "play" }));
    assert!(close_to(p.render(4_800)[0], 1.0));
    assert_eq!(p.status()["playing"], json!(true));
}

#[test]
fn test_tone_goes_to_one_output() {
    let mut p = Proc::start(&[]);
    p.open_manual(14);
    let reply = p.ok(json!({ "cmd": "tone", "out": 13 }));
    assert_eq!(
        reply,
        json!({ "id": 2, "ok": true, "out": 13, "freq": 1000.0, "db": -30.0 })
    );
    let peak = p.render(9_600);
    for (out, &level) in peak.iter().enumerate() {
        if out == 12 {
            assert!((level - 0.031_622_8).abs() < 1e-4, "тон −30 дБ, а пик {level}");
        } else {
            assert_eq!(level, 0.0, "выход {} должен молчать", out + 1);
        }
    }
    p.ok(json!({ "cmd": "tone", "out": null }));
    p.render(480);
    assert!(p.render(480).iter().all(|&level| level == 0.0));
    p.fail(json!({ "cmd": "tone", "out": 15 }), "bad-request");
    p.fail(json!({ "cmd": "tone", "out": 0 }), "bad-request");
}

#[test]
fn mistakes_get_a_code_and_a_readable_text() {
    let dir = TempDir::new("errors");
    let (good, slow, missing) = (dir.path("good.wav"), dir.path("44k.wav"), dir.path("нет.wav"));
    write_level(&good, 1_000, 0.5);
    write_wav(&slow, 44_100, 1_000, |_| 1);

    let mut p = Proc::start(&[]);
    p.fail(json!({ "cmd": "play" }), "no-device");
    p.fail(json!({ "cmd": "load", "song": "s", "tracks": [] }), "no-device");
    p.fail(json!({ "cmd": "render", "frames": 10 }), "no-device");
    p.fail(json!({ "cmd": "open", "host": "jack" }), "no-host");
    p.fail(json!({ "cmd": "open", "host": "null", "outs": 0 }), "bad-request");

    p.open_manual(2);
    p.fail(json!({ "cmd": "play" }), "no-song");
    p.fail(json!({ "cmd": "seek", "pos": 1 }), "no-song");
    p.fail(json!({ "cmd": "use", "song": "нет такой" }), "no-song");
    p.fail(json!({ "cmd": "dance" }), "bad-request");
    p.fail(json!({ "cmd": "seek" }), "bad-request");

    let reply = p.fail(
        json!({ "cmd": "load", "song": "s", "tracks": [track(1, 1, &good), track(2, 2, &missing)] }),
        "file",
    );
    assert_eq!(reply["file"], json!(missing));
    assert_eq!(reply["song"], json!("s"));
    let reply = p.fail(
        json!({ "cmd": "load", "song": "s", "tracks": [track(1, 1, &slow)] }),
        "rate",
    );
    assert_eq!(reply["fileRate"], json!(44_100));
    assert!(reply["error"].as_str().unwrap().contains("44100"), "{reply}");
    p.fail(
        json!({ "cmd": "load", "song": "s", "tracks": [track(1, 1, &good), track(1, 2, &good)] }),
        "bad-request",
    );
    p.fail(
        json!({ "cmd": "load", "song": "s", "tracks": [track(1, 0, &good)] }),
        "bad-request",
    );
    assert_eq!(
        p.status()["songs"],
        json!([]),
        "неудачные загрузки ничего не оставляют в памяти"
    );

    // команда без id ответа не ждёт, но об ошибке плеер всё равно скажет
    p.write(&json!({ "cmd": "gain", "track": 1, "db": 0 }));
    p.write(&json!({ "cmd": "stop" }));
    p.write(&json!("просто строка"));
    p.status();
    let errors = p.take("error");
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert_eq!(
        (errors[0]["cmd"].clone(), errors[0]["code"].clone()),
        (json!("gain"), json!("no-song"))
    );
    assert_eq!(errors[1]["code"], json!("bad-request"));

    p.ok(json!({ "cmd": "load", "song": "s", "activate": true, "tracks": [track(1, 1, &good)] }));
    p.fail(json!({ "cmd": "unload", "song": "s" }), "active");
    p.fail(json!({ "cmd": "seek", "pos": null }), "bad-request");
}

#[test]
fn songs_stay_in_memory_within_the_limit() {
    let dir = TempDir::new("cache");
    let files: Vec<PathBuf> = (0..3).map(|i| dir.path(&format!("{i}.wav"))).collect();
    for (i, file) in files.iter().enumerate() {
        write_level(file, 100_000, 0.1 * (i + 1) as f64); // по 400 КБ в памяти
    }

    let mut p = Proc::start(&["--cache-mb", "1"]);
    p.open_manual(1);
    p.ok(json!({ "cmd": "load", "song": "a", "activate": true, "tracks": [track(1, 1, &files[0])] }));
    let b = p.ok(json!({ "cmd": "load", "song": "b", "tracks": [track(1, 1, &files[1])] }));
    assert_eq!((b["active"].clone(), b.get("evicted")), (json!(false), None));
    // третья не помещается в мегабайт: уходит та, что лежит без дела дольше всех
    let c = p.ok(json!({ "cmd": "load", "song": "c", "tracks": [track(1, 1, &files[2])] }));
    assert_eq!(c["evicted"], json!(["b"]));
    let status = p.status();
    let names: Vec<&str> = status["songs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["song"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["a", "c"]);
    assert_eq!(status["cacheBytes"], json!(800_000));
    assert_eq!(status["cacheLimit"], json!(1 << 20));

    // то же описание ещё раз: файлы не читаются
    p.take("loading");
    let again = p.ok(json!({ "cmd": "load", "song": "c", "tracks": [track(1, 1, &files[2])] }));
    assert_eq!(
        (again["cached"].clone(), again["ms"].clone()),
        (json!(true), json!(0))
    );
    assert!(p.take("loading").is_empty());

    // смена песни на ходу: прежняя затухает, новая встаёт в начало и ждёт пуска
    p.ok(json!({ "cmd": "play" }));
    assert!(close_to(p.render(4_800)[0], 0.1));
    p.take("state");
    p.ok(json!({ "cmd": "use", "song": "c" }));
    assert_eq!(
        p.status()["settled"],
        json!(false),
        "пока прежняя песня затухает, состояние не устоялось"
    );
    p.render(1_024);
    assert_eq!(
        p.take("state"),
        vec![json!({ "event": "state", "playing": false, "ended": false, "pos": 0.0 })]
    );
    let status = p.status();
    assert_eq!(
        (
            status["song"].clone(),
            status["pos"].clone(),
            status["settled"].clone()
        ),
        (json!("c"), json!(0.0), json!(true))
    );
    p.ok(json!({ "cmd": "play" }));
    assert!(close_to(p.render(4_800)[0], 0.3));

    // под тем же именем пришла другая песня: она и становится текущей
    let replaced = p.ok(json!({ "cmd": "load", "song": "c", "tracks": [track(1, 1, &files[1])] }));
    assert_eq!(
        (replaced["cached"].clone(), replaced["active"].clone()),
        (json!(false), json!(true))
    );
    p.render(1_024);
    p.ok(json!({ "cmd": "play" }));
    assert!(close_to(p.render(4_800)[0], 0.2));

    p.ok(json!({ "cmd": "unload", "song": "a" }));
    p.fail(json!({ "cmd": "unload", "song": "a" }), "no-song");
}

#[test]
fn reopened_device_gets_the_song_position_and_gains_back() {
    let dir = TempDir::new("reopen");
    let file = dir.path("a.wav");
    write_level(&file, 3 * RATE as usize, 0.5);

    let mut p = Proc::start(&[]);
    p.open_manual(2);
    p.ok(json!({ "cmd": "load", "song": "s", "activate": true, "tracks": [track(1, 2, &file)] }));
    p.ok(json!({ "cmd": "gain", "track": 1, "db": -20 }));
    p.ok(json!({ "cmd": "seek", "pos": 1.5 }));
    p.ok(json!({ "cmd": "play" }));
    p.render(4_800);
    p.take("state");

    // карту закрыли на ходу: звук останавливается, песня и место остаются
    p.ok(json!({ "cmd": "close" }));
    let stopped = p.take("state");
    assert_eq!(stopped.len(), 1);
    assert_eq!(stopped[0]["playing"], json!(false));
    let status = p.status();
    assert_eq!(status["device"], Value::Null);
    assert_eq!(status["song"], json!("s"));
    let held = status["pos"].as_f64().unwrap();
    assert!(held > 1.5 && held < 1.7, "{held}");
    p.fail(json!({ "cmd": "play" }), "no-device");
    // без карты команды запоминаются
    p.ok(json!({ "cmd": "seek", "pos": 2.0 }));

    p.open_manual(2);
    let status = p.status();
    assert_eq!(
        (status["pos"].clone(), status["playing"].clone()),
        (json!(2.0), json!(false))
    );
    assert_eq!(status["tracks"][0]["gainDb"], json!(-20.0));
    assert_eq!(
        p.render(480),
        [0.0, 0.0],
        "после открытия карты звук сам не продолжается"
    );
    p.ok(json!({ "cmd": "play" }));
    let peak = p.render(4_800);
    assert!(peak[0] == 0.0 && close_to(peak[1], 0.05), "{peak:?}");

    // карту открыли с другой частотой: песни, прочитанные под прежнюю, ей не годятся
    let reopened = p.ok(json!({ "cmd": "open", "host": "null", "manual": true, "outs": 2, "rate": 44_100 }));
    assert_eq!(reopened["dropped"], json!(["s"]));
    assert_eq!(p.status()["song"], Value::Null);
}

#[test]
fn player_stops_when_the_application_goes_away() {
    let dir = TempDir::new("eof");
    let file = dir.path("a.wav");
    write_level(&file, RATE as usize, 0.5);
    let mut p = Proc::start(&[]);
    p.ok(json!({ "cmd": "open", "host": "null", "outs": 2 }));
    p.ok(json!({ "cmd": "load", "song": "s", "activate": true, "tracks": [track(1, 1, &file)] }));
    p.ok(json!({ "cmd": "play" }));
    // приложение закрылось: stdin кончился
    assert_eq!(p.finish(), 0);

    let mut p = Proc::start(&[]);
    p.ok(json!({ "cmd": "quit" }));
    assert_eq!(p.finish(), 0);
}

#[test]
fn device_with_a_clock_reports_position_as_it_plays() {
    let dir = TempDir::new("clock");
    let file = dir.path("a.wav");
    write_level(&file, 30 * RATE as usize, 0.5);

    let mut p = Proc::start(&["--pos-hz", "50"]);
    let opened = p.ok(json!({ "cmd": "open", "host": "null", "outs": 2 }));
    assert_eq!(opened["manual"], json!(false));
    p.ok(json!({ "cmd": "load", "song": "s", "activate": true, "tracks": [track(1, 1, &file)] }));
    p.fail(json!({ "cmd": "render", "frames": 10 }), "bad-request");

    p.ok(json!({ "cmd": "seek", "pos": 10 }));
    let started = Instant::now();
    p.ok(json!({ "cmd": "play" }));
    let state = p.wait_event("пуск", |e| e["event"] == json!("state"));
    assert_eq!(state["playing"], json!(true));

    // ждём сами события, а не время: на занятой машине и плеер, и тест то и дело останавливаются
    let mut positions: Vec<f64> = Vec::new();
    while positions.len() < 10 || positions[positions.len() - 1] < 10.3 {
        let event = p.wait_event("позиция", |e| e["event"] == json!("pos"));
        positions.push(event["pos"].as_f64().unwrap());
    }
    p.ok(json!({ "cmd": "stop" }));
    let stopped = p.wait_event("стоп", |e| {
        e["event"] == json!("state") && e["playing"] == json!(false)
    });
    let elapsed = started.elapsed().as_secs_f64();

    positions.extend(p.take("pos").iter().map(|e| e["pos"].as_f64().unwrap()));
    assert!(
        positions.windows(2).all(|w| w[1] >= w[0]),
        "позиция не идёт назад: {positions:?}"
    );
    assert!(
        positions[0] >= 10.0,
        "позиция не бывает раньше места перемотки: {}",
        positions[0]
    );
    let end = stopped["pos"].as_f64().unwrap();
    assert!(
        end >= 10.3 && end < 10.0 + elapsed + 0.1,
        "за {elapsed:.2} с дошли до {end}"
    );

    // на стопе позиция молчит, перемотка приходит одним событием
    p.ok(json!({ "cmd": "seek", "pos": 20 }));
    let pos = p.wait_event("позиция после перемотки", |e| {
        e["event"] == json!("pos")
    });
    assert_eq!(pos["pos"], json!(20.0));
    let audio = p.status()["device"]["audio"].clone();
    let (blocks, slow) = (
        audio["callbacks"].as_u64().unwrap(),
        audio["slow"].as_u64().unwrap(),
    );
    assert!(blocks > 20, "{audio}");
    assert_eq!(audio["block"], json!(480));
    // расчёт блока на карте без звука укладывается в срок с запасом: дольше выходит только тот, на
    // котором остановилась сама машина
    assert!(audio["renderMaxMs"].is_number() && slow * 5 < blocks, "{audio}");
    // поток карты без звука свой, приоритет у Windows не просит
    assert_eq!(audio["thread"], Value::Null, "{audio}");
}

#[test]
fn song_lasts_as_long_as_the_lesson_not_only_as_its_audio() {
    let dir = TempDir::new("length");
    let file = dir.path("a.wav");
    write_level(&file, RATE as usize, 0.5);
    let load = |seconds: Value| {
        json!({
            "cmd": "load", "song": "урок", "activate": true, "seconds": seconds,
            "tracks": [track(1, 1, &file)],
        })
    };

    let mut p = Proc::start(&[]);
    p.open_manual(2);
    // звука секунда, а урок (видео) идёт три: песня должна играть тишину до конца урока
    let loaded = p.ok(load(json!(3)));
    assert_eq!(
        (loaded["seconds"].clone(), loaded["frames"].clone()),
        (json!(3.0), json!(144_000))
    );
    assert_eq!(loaded["bytes"], json!(48_000 * 4), "тишина памяти не занимает");
    assert_eq!(p.status()["seconds"], json!(3.0));

    p.ok(json!({ "cmd": "play" }));
    assert_eq!(p.take("state").len(), 1);
    assert!(close_to(p.render(48_000)[0], 0.5));
    // звук кончился, песня идёт дальше
    assert_eq!(p.render(48_000)[0], 0.0);
    assert!(p.take("state").is_empty(), "песня не остановилась на конце звука");
    assert_eq!(p.status()["playing"], json!(true));
    p.render(48_000);
    assert_eq!(
        p.take("state"),
        vec![json!({ "event": "state", "playing": false, "ended": true, "pos": 3.0 })]
    );

    // то же описание с той же длиной файлы не перечитывает, с другой длиной читает заново
    assert_eq!(p.ok(load(json!(3)))["cached"], json!(true));
    let longer = p.ok(load(json!(4.5)));
    assert_eq!(
        (longer["cached"].clone(), longer["seconds"].clone()),
        (json!(false), json!(4.5))
    );
    // длина меньше звука песню не обрезает
    assert_eq!(p.ok(load(json!(0.25)))["seconds"], json!(1.0));

    p.fail(load(json!(-1)), "bad-request");
    p.fail(load(json!(1e9)), "bad-request");
    assert_eq!(p.finish(), 0);
}

#[test]
fn item_gain_and_stereo_file_summed_to_mono() {
    let dir = TempDir::new("item-gain");
    // стереофайл: слева 0,5, справа 0,25
    let stereo = dir.path("stereo.wav");
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: RATE,
        bits_per_sample: 24,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(&stereo, spec).unwrap();
    for _ in 0..RATE {
        writer.write_sample((0.5 * 8_388_608.0) as i32).unwrap();
        writer.write_sample((0.25 * 8_388_608.0) as i32).unwrap();
    }
    writer.finalize().unwrap();
    let mono = dir.path("mono.wav");
    write_level(&mono, RATE as usize, 0.5);

    let half = -6.020_599_913;
    let load = |quiet: Value| {
        json!({
            "cmd": "load", "song": "урок", "activate": true,
            "tracks": [
                // стереофайл сводится в моно-выход как (L + R) / 2: оба канала, каждый вполовину
                { "id": 1, "out": 1, "items": [
                    { "file": &stereo, "channel": 0, "gainDb": half },
                    { "file": &stereo, "channel": 1, "gainDb": half },
                ]},
                // громкость куска в описании песни: первый как есть, второй тише, третий молчит
                { "id": 2, "out": 2, "items": [
                    { "file": &mono, "length": 0.25 },
                    { "file": &mono, "position": 0.25, "length": 0.25, "gainDb": quiet },
                    { "file": &mono, "position": 0.5, "length": 0.25, "gainDb": null },
                ]},
            ],
        })
    };

    let mut p = Proc::start(&[]);
    p.open_manual(2);
    let loaded = p.ok(load(json!(-12)));
    assert_eq!(loaded["bytes"], json!(3 * 48_000 * 4), "два канала стерео и моно");
    p.ok(json!({ "cmd": "play" }));
    let peak = p.render(12_000);
    assert!((peak[0] - 0.375).abs() < 1e-6, "{peak:?}");
    assert!(close_to(peak[1], 0.5), "{peak:?}");
    let peak = p.render(12_000);
    assert!(
        (peak[1] - 0.5 * 10f64.powf(-12.0 / 20.0)).abs() < 1e-6,
        "{peak:?}"
    );
    let peak = p.render(12_000);
    assert_eq!(peak[1], 0.0, "{peak:?}");
    assert!((peak[0] - 0.375).abs() < 1e-6, "{peak:?}");

    // громкость куска входит в описание песни: то же описание не перечитывается, другое читается заново
    assert_eq!(p.ok(load(json!(-12)))["cached"], json!(true));
    assert_eq!(p.ok(load(json!(-3)))["cached"], json!(false));
    assert_eq!(p.finish(), 0);
}

/// Синус 1 кГц с амплитудой `level`, 24 бита.
fn write_sine(path: &Path, frames: usize, level: f64) {
    write_wav(path, RATE, frames, |i| {
        (level * (2.0 * std::f64::consts::PI * 1000.0 * i as f64 / RATE as f64).sin() * 8_388_608.0) as i32
    });
}

fn open_console(p: &mut Proc) -> Value {
    p.ok(json!({ "cmd": "open", "host": "null", "manual": true, "console": true, "buffer": 256 }))
}

/// За столько кадров ручки пульта доходят до места: десять постоянных по 43 мс.
const CONSOLE_SETTLES: u64 = 20_800;

/// Канал 1 открыт на 0 дБ и уведён влево, возвраты эффектов заглушены.
fn console_left(p: &mut Proc) {
    let mut set = vec![json!({ "ch": 0, "fader": 1, "mute": false, "pan": -1 })];
    set.extend((0..4).map(|k| json!({ "fx": k, "mute": true })));
    p.ok(json!({ "cmd": "console", "set": set }));
}

#[test]
fn home_console_mixes_stems_to_stereo_with_meters_and_spectrum() {
    let dir = TempDir::new("console");
    let file = dir.path("keys.wav");
    write_sine(&file, 3 * RATE as usize, 0.5);

    let mut p = Proc::start(&[]);
    let hello = p.ok(json!({ "cmd": "hello" }));
    assert!(hello["features"].as_array().unwrap().contains(&json!("console")));
    p.fail(json!({ "cmd": "meters" }), "no-console");
    let opened = open_console(&mut p);
    assert_eq!(
        (
            opened["outs"].clone(),
            opened["deviceOuts"].clone(),
            opened["console"].clone()
        ),
        (json!(24), json!(2), json!(true)),
        "дорожки идут на 24 канала пульта, в карту — стерео"
    );
    p.ok(json!({ "cmd": "load", "song": "s", "activate": true, "tracks": [track(1, 1, &file)] }));
    console_left(&mut p);
    p.ok(json!({ "cmd": "console", "set": [{ "rta": "i.0" }] }));
    p.ok(json!({ "cmd": "play" }));
    p.render(CONSOLE_SETTLES);
    let peak = p.render(9_600);
    assert!(close_to(peak[0], 0.5) && peak[1] < 1e-6, "{peak:?}");

    // спектр сглаживается от кадра к кадру, как у AnalyserNode: несколько кадров до установки
    let mut meters = Value::Null;
    for _ in 0..12 {
        meters = p.ok(json!({ "cmd": "meters" }));
    }
    let ch1 = &meters["inputs"][0];
    assert_eq!(ch1[0], json!(-6.0), "пик канала до обработки: {meters}");
    assert_eq!(ch1[2], json!(-6.0), "после фейдера 0 дБ");
    assert_eq!(meters["inputs"][1][0], json!(-200.0), "канал без дорожки молчит");
    assert_eq!(meters["master"][0], json!(-6.0));
    let bands: Vec<u64> = meters["rta"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect();
    let top = (0..bands.len()).max_by_key(|&k| bands[k]).unwrap();
    let hz = 20.0 * 1102.5f64.powf((top as f64 + 0.5) / bands.len() as f64);
    assert!(
        (hz / 1000.0).log2().abs() < 0.1,
        "пик спектра на {hz} Гц: {bands:?}"
    );
    assert!((175..=190).contains(&bands[top]), "{}", bands[top]);

    // на стопе канал отключается от песни, как в браузере: метр падает в тишину
    p.ok(json!({ "cmd": "stop" }));
    p.render(9_600);
    let meters = p.ok(json!({ "cmd": "meters" }));
    assert_eq!(meters["inputs"][0][0], json!(-200.0), "{meters}");
}

#[test]
fn home_console_keeps_its_knobs_when_the_device_is_reopened() {
    let dir = TempDir::new("console-reopen");
    let file = dir.path("bass.wav");
    write_level(&file, 3 * RATE as usize, 0.5);

    let mut p = Proc::start(&[]);
    // изменения до первого открытия карты тоже запоминаются
    console_left(&mut p);
    open_console(&mut p);
    p.ok(json!({ "cmd": "load", "song": "s", "activate": true, "tracks": [track(1, 3, &file)] }));
    p.ok(json!({ "cmd": "console", "set": [{ "ch": 2, "fader": 0.5, "mute": false, "pan": 1 }] }));
    p.ok(json!({ "cmd": "play" }));
    p.render(CONSOLE_SETTLES);
    let peak = p.render(4_800);
    assert!(peak[0] < 1e-6 && close_to(peak[1], 0.25), "{peak:?}");

    // карта отвалилась; пока её нет, ученик увёл канал влево
    p.ok(json!({ "cmd": "close" }));
    p.ok(json!({ "cmd": "console", "set": [{ "ch": 2, "pan": -1 }] }));
    open_console(&mut p);
    p.ok(json!({ "cmd": "play" }));
    p.render(CONSOLE_SETTLES);
    let peak = p.render(4_800);
    assert!(close_to(peak[0], 0.25) && peak[1] < 1e-6, "{peak:?}");

    // негодное изменение: что было до него, применено, номер — в ответе
    let reply = p.fail(
        json!({ "cmd": "console", "set": [{ "ch": 2, "pan": 1 }, { "ch": 99, "fader": 1 }, { "ch": 2, "pan": -1 }] }),
        "bad-request",
    );
    assert_eq!(reply["index"], json!(1));
    p.render(CONSOLE_SETTLES);
    let peak = p.render(4_800);
    assert!(peak[0] < 1e-6 && close_to(peak[1], 0.25), "{peak:?}");
}

#[test]
fn home_console_master_has_its_own_eq_and_compressor() {
    let dir = TempDir::new("console-master");
    let file = dir.path("keys.wav");
    write_sine(&file, 3 * RATE as usize, 0.5);

    let mut p = Proc::start(&[]);
    let hello = p.ok(json!({ "cmd": "hello" }));
    assert!(hello["features"]
        .as_array()
        .unwrap()
        .contains(&json!("master-fx")));
    open_console(&mut p);
    p.ok(json!({ "cmd": "load", "song": "s", "activate": true, "tracks": [track(1, 1, &file)] }));
    console_left(&mut p);
    // компрессор мастера не сжимает (отношение 1), но выход у него −6 дБ
    let comp = json!({ "threshDb": 0, "ratio": 1, "attackMs": 10, "releaseMs": 100, "outGainDb": -6.0206 });
    p.ok(json!({ "cmd": "console", "set": [{ "masterStrip": { "compOn": true, "comp": [comp, comp] } }] }));
    p.ok(json!({ "cmd": "play" }));
    p.render(CONSOLE_SETTLES);
    let peak = p.render(9_600);
    assert!((peak[0] - 0.25).abs() < 1e-3 && peak[1] < 1e-6, "{peak:?}");
    let meters = p.ok(json!({ "cmd": "meters" }));
    assert_eq!(meters["master"][4], json!(0.0), "не сжимает: {meters}");

    // у полос мастера по 31 числу на сторону
    let reply = p.fail(
        json!({ "cmd": "console", "set": [{ "masterStrip": { "geq": [[0], [0]] } }] }),
        "bad-request",
    );
    assert_eq!(reply["index"], json!(0));
}

#[test]
fn home_console_takes_reverb_bass_and_the_old_form_too() {
    let dir = TempDir::new("console-reverb");
    let file = dir.path("keys.wav");
    write_sine(&file, 3 * RATE as usize, 0.5);

    let mut p = Proc::start(&[]);
    let hello = p.ok(json!({ "cmd": "hello" }));
    assert!(hello["features"].as_array().unwrap().contains(&json!("fx-bass")));
    open_console(&mut p);
    p.ok(json!({ "cmd": "load", "song": "s", "activate": true, "tracks": [track(1, 1, &file)] }));
    p.ok(json!({ "cmd": "console", "set": [
        { "ch": 0, "mute": false }, { "ch": 0, "send": 0, "level": 1, "post": false },
        { "fx": 0, "fader": 1, "mute": false },
    ] }));
    p.ok(json!({ "cmd": "play" }));
    // с басами хвоста и в прежнем виде, где у низов своё время
    let common = json!({ "kind": "hall", "decay": 1.0, "highDecay": 0.5, "lowpass": 22050, "highpass": 20, "predelay": 0 });
    for (field, value) in [("bass", -3.0), ("lowDecay", 1.5)] {
        let mut effect = common.clone();
        effect[field] = json!(value);
        p.ok(json!({ "cmd": "console", "set": [{ "fx": 0, "effect": effect }] }));
        p.render(CONSOLE_SETTLES);
        let peak = p.render(9_600);
        assert!(
            peak[0] > 0.05 && peak[1] > 0.05,
            "{field}: зал слышен с обеих сторон, {peak:?}"
        );
    }
    let mut wrong = common.clone();
    wrong["bas"] = json!(1);
    p.fail(
        json!({ "cmd": "console", "set": [{ "fx": 0, "effect": wrong }] }),
        "bad-request",
    );
}

#[test]
fn home_console_with_a_clock_sends_meters_and_spectrum_events() {
    let dir = TempDir::new("console-clock");
    let file = dir.path("keys.wav");
    write_sine(&file, 3 * RATE as usize, 0.5);
    let mut p = Proc::start(&["--pos-hz", "50"]);
    p.ok(json!({ "cmd": "open", "host": "null", "console": true }));
    p.ok(json!({ "cmd": "load", "song": "s", "activate": true, "tracks": [track(1, 1, &file)] }));
    console_left(&mut p);
    p.ok(json!({ "cmd": "console", "set": [{ "rta": "m" }] }));
    p.ok(json!({ "cmd": "play" }));
    let meters = p.wait_event("метры канала со звуком", |e| {
        e["event"] == json!("meters") && e["inputs"][0][0] == json!(-6.0)
    });
    assert_eq!(meters["inputs"].as_array().unwrap().len(), 24);
    assert_eq!(meters["fx"].as_array().unwrap().len(), 4);
    let rta = p.wait_event("кадр спектра", |e| e["event"] == json!("rta"));
    assert_eq!(rta["bands"].as_array().unwrap().len(), 122);
    // метры приходят сами, кадр на каждые 50 мс звука. Отставшая машина какие-то пропустит, но чаще они
    // не приходят
    let from = p.status()["pos"].as_f64().unwrap();
    p.take("meters");
    for _ in 0..10 {
        p.wait_event("кадр метров", |e| e["event"] == json!("meters"));
    }
    let heard = p.status()["pos"].as_f64().unwrap() - from;
    assert!(heard > 0.4, "10 кадров метров за {heard:.2} с звука");
}

#[test]
fn home_console_has_a_deesser_on_each_channel() {
    let dir = TempDir::new("console-deesser");
    let file = dir.path("voice.wav");
    write_wav(&file, RATE, 3 * RATE as usize, |i| {
        let phase = std::f64::consts::TAU * 6_000.0 * i as f64 / RATE as f64;
        (0.5 * 8_388_608.0 * phase.sin()) as i32
    });

    let mut p = Proc::start(&[]);
    let hello = p.ok(json!({ "cmd": "hello" }));
    assert!(hello["features"].as_array().unwrap().contains(&json!("deesser")));
    open_console(&mut p);
    p.ok(json!({ "cmd": "load", "song": "s", "activate": true, "tracks": [track(1, 1, &file)] }));
    p.ok(json!({ "cmd": "console", "set": [
        { "ch": 0, "fader": 1, "mute": false },
        { "ch": 0, "strip": { "deessOn": true, "deessHz": 9500, "deessThreshDb": -26.94, "deessRatio": 2.5 } },
    ] }));
    p.ok(json!({ "cmd": "play" }));
    p.render(CONSOLE_SETTLES);
    // настоящий Ui24R приглушает такой тон на 6,3 дБ
    let rms = p.ok(json!({ "cmd": "render", "frames": 9_600 }))["rms"][0]
        .as_f64()
        .unwrap();
    let db = 20.0 * (rms / (0.5 * std::f64::consts::FRAC_1_SQRT_2)).log10();
    assert!((db + 6.3).abs() < 0.1, "{db} дБ");
    let meters = p.ok(json!({ "cmd": "meters" }));
    let channel = meters["inputs"][0].as_array().unwrap();
    assert_eq!(channel.len(), 8);
    assert!((channel[7].as_f64().unwrap() - 0.33).abs() < 0.011, "{channel:?}");

    p.ok(json!({ "cmd": "console", "set": [{ "ch": 0, "strip": { "deessOn": false } }] }));
    p.render(9_600);
    assert!(close_to(p.render(9_600)[0], 0.5), "выключен — тон прежний");
    p.fail(
        json!({ "cmd": "console", "set": [{ "ch": 0, "strip": { "deesser": true } }] }),
        "bad-request",
    );
}
