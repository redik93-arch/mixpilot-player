//! Свести стемы через пульт без звуковой карты: для замеров и для сравнения с прежними версиями.
//!
//! ```text
//! cargo run --release -p mixpilot-console --example console-render -- сценарий.json
//! ```
//!
//! Сценарий:
//!
//! ```json
//! {
//!   "rate": 48000,
//!   "frames": 480000,
//!   "inputs": [{"ch": 0, "file": "kick.wav"}],
//!   "changes": [{"frame": 0, "set": [{"ch": 0, "fader": 1, "mute": false}]}],
//!   "meters": [96000],
//!   "rta": [96000],
//!   "out": "mix.wav"
//! }
//! ```
//!
//! `inputs` — моно-файлы по каналам (канал подключён с первого до последнего кадра, или в
//! пределах `from`/`to`), `changes` — изменения пульта в начале такта, где лежит `frame`.
//! На выходе стерео WAV в 32-битных float, а в stdout — строки JSON: метры и RTA в заданных
//! кадрах и сколько времени заняла обработка.

use mixpilot_console::{new_console, Change, CHANNELS, QUANTUM};
use serde::Deserialize;
use std::time::Instant;

#[derive(Deserialize)]
struct Input {
    ch: usize,
    file: String,
    #[serde(default)]
    from: usize,
    to: Option<usize>,
}

#[derive(Deserialize)]
struct Step {
    frame: usize,
    set: Vec<Change>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scenario {
    rate: u32,
    frames: usize,
    #[serde(default)]
    inputs: Vec<Input>,
    #[serde(default)]
    changes: Vec<Step>,
    #[serde(default)]
    meters: Vec<usize>,
    #[serde(default)]
    rta: Vec<usize>,
    out: String,
}

fn read_mono(path: &str) -> Vec<f32> {
    let mut reader = hound::WavReader::open(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let spec = reader.spec();
    let channels = spec.channels as usize;
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().map(Result::unwrap).collect(),
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|s| s.unwrap() as f32 * scale)
                .collect()
        }
    };
    // как у входа канала в браузере (channelCount 1): стерео сводится в моно пополам
    samples
        .chunks(channels)
        .map(|f| {
            if channels == 1 {
                f[0]
            } else {
                f.iter().sum::<f32>() / channels as f32
            }
        })
        .collect()
}

fn main() {
    let path = std::env::args().nth(1).expect("нужен путь к сценарию");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let sc: Scenario = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path}: {e}"));
    let (mut console, mut control) = new_console(sc.rate);
    let mut stems: Vec<Option<(Vec<f32>, usize, usize)>> = (0..CHANNELS).map(|_| None).collect();
    for i in &sc.inputs {
        assert!(i.ch < CHANNELS, "канала {} нет", i.ch);
        let data = read_mono(&i.file);
        stems[i.ch] = Some((data, i.from, i.to.unwrap_or(sc.frames)));
    }
    let mut changes = sc.changes;
    changes.sort_by_key(|s| s.frame);
    let mut next = 0;
    let quanta = sc.frames.div_ceil(QUANTUM);
    let mut out = Vec::with_capacity(quanta * QUANTUM * 2);
    let mut bufs = vec![[0.0f32; QUANTUM]; CHANNELS];
    let mut busy = std::time::Duration::ZERO;
    for q in 0..quanta {
        let start = q * QUANTUM;
        let end = start + QUANTUM;
        while next < changes.len() && changes[next].frame < end {
            for c in &changes[next].set {
                control
                    .apply(c)
                    .unwrap_or_else(|e| panic!("кадр {}: {e}: {c:?}", changes[next].frame));
            }
            next += 1;
        }
        // метры и RTA в кадре f — по звуку до него, как у браузера, остановленного в f
        for &f in sc.meters.iter().filter(|&&f| f >= start && f < end) {
            println!(
                "{}",
                serde_json::json!({ "frame": f, "meters": control.meters() })
            );
        }
        for &f in sc.rta.iter().filter(|&&f| f >= start && f < end) {
            let frame = control.rta_frame().map(|b| b.to_vec());
            println!("{}", serde_json::json!({ "frame": f, "rta": frame }));
        }
        let mut active = [false; CHANNELS];
        for (n, stem) in stems.iter().enumerate() {
            if let Some((data, from, to)) = stem {
                active[n] = start >= *from && start < *to;
                if active[n] {
                    for (i, v) in bufs[n].iter_mut().enumerate() {
                        *v = data.get(start + i).copied().unwrap_or(0.0);
                    }
                }
            }
        }
        let inputs: Vec<Option<&[f32]>> = (0..CHANNELS).map(|n| active[n].then_some(&bufs[n][..])).collect();
        let (mut l, mut r) = ([0.0f32; QUANTUM], [0.0f32; QUANTUM]);
        let t = Instant::now();
        console.process(&inputs, &mut l, &mut r);
        busy += t.elapsed();
        for (a, b) in l.iter().zip(&r) {
            out.push(*a);
            out.push(*b);
        }
        control.poll();
        control.flush();
        control.collect_garbage();
    }
    out.truncate(sc.frames * 2);
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: sc.rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut w = hound::WavWriter::create(&sc.out, spec).unwrap_or_else(|e| panic!("{}: {e}", sc.out));
    for v in out {
        w.write_sample(v).unwrap();
    }
    w.finalize().unwrap();
    let seconds = sc.frames as f64 / sc.rate as f64;
    println!(
        "{}",
        serde_json::json!({ "audioSeconds": seconds, "cpuSeconds": busy.as_secs_f64(), "load": busy.as_secs_f64() / seconds })
    );
}
