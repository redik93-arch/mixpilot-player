//! Пропустить сигнал через один эффект шины: для замеров реверба, дилея и хоруса.
//!
//! ```text
//! cargo run --release -p mixpilot-console --example fx-render -- '<эффект JSON>' <вход> <секунды> <выход.f32> [частота]
//! ```
//!
//! Вход: `impulse` (единичный импульс в первом кадре), `noise` (белый шум мощности 1 всё время,
//! генератор с постоянным зерном) или путь к моно WAV. На выходе — сырые float32 подряд: левый и
//! правый канал по кадрам. В stdout — сколько времени заняла обработка и во сколько раз быстрее
//! реального времени.

use mixpilot_console::fx::{EffectSpec, FxProcessor};
use mixpilot_console::QUANTUM;
use std::io::Write;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 5 {
        eprintln!("нужно: '<эффект JSON>' <impulse|noise|файл.wav> <секунды> <выход.f32> [частота]");
        std::process::exit(2);
    }
    let spec: EffectSpec = serde_json::from_str(&args[1]).expect("эффект JSON");
    let seconds: f64 = args[3].parse().expect("секунды");
    let rate: f64 = args.get(5).map_or(48_000.0, |r| r.parse().expect("частота"));
    let frames = (seconds * rate).round() as usize;
    let input: Vec<f32> = match args[2].as_str() {
        "impulse" => {
            let mut x = vec![0.0; frames];
            x[0] = 1.0;
            x
        }
        "noise" => {
            // равномерный шум ±√3: мощность 1
            let mut seed: u32 = 2024;
            (0..frames)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    ((seed as f64 / 4_294_967_296.0 * 2.0 - 1.0) * 3f64.sqrt()) as f32
                })
                .collect()
        }
        path => {
            let mut r = hound::WavReader::open(path).expect("WAV");
            let spec = r.spec();
            let ch = spec.channels as usize;
            let all: Vec<f32> = match spec.sample_format {
                hound::SampleFormat::Float => r.samples::<f32>().map(Result::unwrap).collect(),
                hound::SampleFormat::Int => {
                    let k = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
                    r.samples::<i32>().map(|v| v.unwrap() as f32 * k).collect()
                }
            };
            let mut x: Vec<f32> = all.chunks(ch).map(|c| c[0]).collect();
            x.resize(frames, 0.0);
            x
        }
    };
    let mut fx = FxProcessor::new(spec, rate);
    let mut out = Vec::with_capacity(frames * 2);
    let (mut l, mut r) = ([0.0f32; QUANTUM], [0.0f32; QUANTUM]);
    let t = Instant::now();
    for block in input.chunks(QUANTUM) {
        let n = block.len();
        fx.process(block, &mut l[..n], &mut r[..n]);
        if !fx.stereo() {
            r[..n].copy_from_slice(&l[..n]);
        }
        for i in 0..n {
            out.push(l[i]);
            out.push(r[i]);
        }
    }
    let spent = t.elapsed().as_secs_f64();
    let mut f = std::fs::File::create(&args[4]).expect("выход");
    let bytes: Vec<u8> = out.iter().flat_map(|v| v.to_le_bytes()).collect();
    f.write_all(&bytes).expect("запись");
    println!(
        "{{\"frames\": {frames}, \"seconds\": {spent:.4}, \"realtime\": {:.1}}}",
        seconds / spent
    );
}
