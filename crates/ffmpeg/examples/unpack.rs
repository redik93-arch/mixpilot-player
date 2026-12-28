//! Распаковать файл в WAV из командной строки: так проверяют, как Studio прочитает запись.
//!
//! ```text
//! cargo run --release -p mixpilot-ffmpeg --example unpack -- <запись> <копия.wav>
//! ```

use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let (Some(from), Some(to)) = (args.next(), args.next()) else {
        eprintln!("запуск: unpack <запись> <копия.wav>");
        return ExitCode::from(2);
    };
    let started = Instant::now();
    match mixpilot_ffmpeg::unpack(
        Path::new(&from),
        Path::new(&to),
        &AtomicBool::new(false),
        &mut |_| {},
    ) {
        Ok(ready) => {
            println!("{ready:?}, {:.2} с", started.elapsed().as_secs_f64());
            ExitCode::SUCCESS
        }
        Err(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}
