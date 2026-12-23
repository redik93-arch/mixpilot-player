// MixPilot probe — проба звукового драйвера стенда.
// Copyright (C) 2026 MixPilot authors
//
// This program is free software: you can redistribute it and/or modify it under the terms of the
// GNU General Public License as published by the Free Software Foundation, either version 3 of the
// License, or (at your option) any later version. It is distributed WITHOUT ANY WARRANTY; see the
// GNU General Public License (file LICENSE) for details.
//
// Что делает: перечисляет звуковые драйверы компьютера, открывает драйвер ASIO пульта тем же путём,
// каким его будет открывать плеер MixPilot (библиотека cpal), даёт тихий тон по очереди в выходы
// 1…N и меряет, насколько ровно драйвер забирает звук. Отчёт печатает в окно и пишет в файл
// mixpilot-probe-report.txt рядом с программой (нельзя туда писать — на рабочий стол).

#[cfg(not(windows))]
fn main() {
    eprintln!("mixpilot-probe работает только в Windows: драйвер ASIO пульта есть только там.");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    std::process::exit(win::run());
}

#[cfg(windows)]
mod win {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{
        BufferSize, FromSample, OutputCallbackInfo, SampleFormat, SizedSample, StreamConfig,
        SupportedBufferSize,
    };
    use std::io::Write;
    use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    /// «Ни один выход не звучит».
    const NONE: usize = usize::MAX;
    const REPORT_FILE: &str = "mixpilot-probe-report.txt";

    struct Opts {
        device: String,
        outs: usize,
        tone_ms: u64,
        level_db: f32,
        freq: f32,
        hold_s: u64,
        rate: u32,
        buffer: Option<u32>,
        list_only: bool,
        wasapi: bool,
        wait: bool,
    }

    impl Default for Opts {
        fn default() -> Self {
            Opts {
                device: "soundcraft".into(),
                outs: 14,
                tone_ms: 1000,
                level_db: -30.0,
                freq: 1000.0,
                hold_s: 15,
                rate: 48_000,
                buffer: None,
                list_only: false,
                wasapi: false,
                wait: true,
            }
        }
    }

    const HELP: &str = "\
mixpilot-probe — проба звукового драйвера стенда MixPilot

  mixpilot-probe [ключи]

  --device ИМЯ     часть имени драйвера (по умолчанию: soundcraft)
  --outs N         сколько выходов проверить тоном (по умолчанию: 14)
  --tone-ms МС     длительность тона на каждом выходе (1000)
  --level ДБ       уровень тона, дБFS (-30)
  --freq ГЦ        частота тона (1000)
  --hold С         сколько секунд после тонов держать поток и мерить ровность (15)
  --rate ГЦ        частота дискретизации (48000)
  --buffer N       размер буфера в сэмплах (по умолчанию: тот, что выбран в панели драйвера)
  --list           только перечислить драйверы, звук не включать
  --wasapi         проверить обычное устройство Windows вместо ASIO (для отладки без пульта)
  --no-wait        не ждать Enter в конце
";

    fn parse_args() -> Result<Opts, String> {
        let mut o = Opts::default();
        let mut args = std::env::args().skip(1);
        while let Some(a) = args.next() {
            let mut value = |name: &str| args.next().ok_or(format!("после {name} нужно значение"));
            match a.as_str() {
                "--device" => o.device = value("--device")?.to_lowercase(),
                "--outs" => o.outs = num(&value("--outs")?)?,
                "--tone-ms" => o.tone_ms = num(&value("--tone-ms")?)?,
                "--level" => o.level_db = num(&value("--level")?)?,
                "--freq" => o.freq = num(&value("--freq")?)?,
                "--hold" => o.hold_s = num(&value("--hold")?)?,
                "--rate" => o.rate = num(&value("--rate")?)?,
                "--buffer" => o.buffer = Some(num(&value("--buffer")?)?),
                "--list" => o.list_only = true,
                "--wasapi" => o.wasapi = true,
                "--no-wait" => o.wait = false,
                "-h" | "--help" | "/?" => return Err(String::new()),
                other => return Err(format!("неизвестный ключ {other}")),
            }
        }
        if o.outs == 0 || o.outs > 64 {
            return Err("--outs: от 1 до 64".into());
        }
        if !(o.level_db <= 0.0 && o.level_db >= -90.0) {
            return Err("--level: от -90 до 0 дБFS".into());
        }
        Ok(o)
    }

    fn num<T: std::str::FromStr>(s: &str) -> Result<T, String> {
        s.parse().map_err(|_| format!("не число: {s}"))
    }

    /// Отчёт: каждая строка сразу печатается и копится для файла.
    struct Report {
        lines: Vec<String>,
    }

    impl Report {
        fn say(&mut self, line: impl Into<String>) {
            let line = line.into();
            println!("{line}");
            let _ = std::io::stdout().flush();
            self.lines.push(line);
        }

        /// Куда пишем отчёт: рядом с программой; если туда нельзя (программа установлена в
        /// Program Files), то на рабочий стол, где файл легко найти; дальше текущая папка и
        /// временная.
        fn save(&self) -> Option<std::path::PathBuf> {
            let text = self.lines.join("\r\n") + "\r\n";
            let beside_exe = std::env::current_exe()
                .ok()
                .map(|p| p.with_file_name(REPORT_FILE));
            let candidates = [
                beside_exe,
                desktop().map(|d| d.join(REPORT_FILE)),
                std::env::current_dir().ok().map(|d| d.join(REPORT_FILE)),
                Some(std::env::temp_dir().join(REPORT_FILE)),
            ];
            candidates
                .into_iter()
                .flatten()
                .find(|path| std::fs::write(path, &text).is_ok())
        }
    }

    /// Рабочий стол пользователя. Когда его держит OneDrive, прежняя папка в профиле обычно
    /// остаётся пустой и на экране не видна, поэтому папку OneDrive проверяем первой.
    fn desktop() -> Option<std::path::PathBuf> {
        ["OneDrive", "USERPROFILE"]
            .into_iter()
            .filter_map(std::env::var_os)
            .map(|home| std::path::PathBuf::from(home).join("Desktop"))
            .find(|dir| dir.is_dir())
    }

    /// То, что звуковой обработчик сообщает наружу. Только атомарные счётчики: в обработчике нельзя
    /// ни ждать, ни выделять память.
    struct Stats {
        callbacks: AtomicU64,
        frames: AtomicU64,
        min_frames: AtomicU32,
        max_frames: AtomicU32,
        max_gap_us: AtomicU64,
        sum_gap_us: AtomicU64,
        latency_us: AtomicU64,
        /// Номер выхода (с нуля), в который сейчас нужен тон, или NONE.
        target_out: AtomicUsize,
    }

    impl Stats {
        fn new() -> Self {
            Stats {
                callbacks: AtomicU64::new(0),
                frames: AtomicU64::new(0),
                min_frames: AtomicU32::new(u32::MAX),
                max_frames: AtomicU32::new(0),
                max_gap_us: AtomicU64::new(0),
                sum_gap_us: AtomicU64::new(0),
                latency_us: AtomicU64::new(0),
                target_out: AtomicUsize::new(NONE),
            }
        }
    }

    /// Звуковой обработчик: синус в один выход, тишина в остальные. Включение, выключение и смена
    /// выхода идут через линейный разгон за 5 мс, чтобы не было щелчков.
    fn make_callback<T>(
        channels: usize,
        rate: f32,
        freq: f32,
        amp: f32,
        stats: Arc<Stats>,
    ) -> impl FnMut(&mut [T], &OutputCallbackInfo) + Send + 'static
    where
        T: SizedSample + FromSample<f32> + Send + 'static,
    {
        let mut phase = 0.0f32;
        let mut gain = 0.0f32;
        let mut active = NONE;
        let step = 1.0 / (0.005 * rate);
        let mut last: Option<Instant> = None;
        move |data: &mut [T], info: &OutputCallbackInfo| {
            let now = Instant::now();
            if let Some(prev) = last {
                let gap = now.duration_since(prev).as_micros() as u64;
                stats.sum_gap_us.fetch_add(gap, Relaxed);
                stats.max_gap_us.fetch_max(gap, Relaxed);
            }
            last = Some(now);

            let frames = (data.len() / channels.max(1)) as u32;
            stats.callbacks.fetch_add(1, Relaxed);
            stats.frames.fetch_add(frames as u64, Relaxed);
            stats.min_frames.fetch_min(frames, Relaxed);
            stats.max_frames.fetch_max(frames, Relaxed);
            let ts = info.timestamp();
            let latency = ts.playback.saturating_duration_since(ts.callback);
            stats.latency_us.store(latency.as_micros() as u64, Relaxed);

            let target = stats.target_out.load(Relaxed);
            for frame in data.chunks_mut(channels.max(1)) {
                if active != target {
                    gain = (gain - step).max(0.0);
                    if gain == 0.0 {
                        active = target;
                    }
                } else if active != NONE && gain < 1.0 {
                    gain = (gain + step).min(1.0);
                }
                let value = if active == NONE {
                    0.0
                } else {
                    (phase * std::f32::consts::TAU).sin() * amp * gain
                };
                phase += freq / rate;
                if phase >= 1.0 {
                    phase -= 1.0;
                }
                for (i, sample) in frame.iter_mut().enumerate() {
                    *sample = if i == active {
                        T::from_sample(value)
                    } else {
                        T::EQUILIBRIUM
                    };
                }
            }
        }
    }

    fn open<T>(
        device: &cpal::Device,
        config: StreamConfig,
        freq: f32,
        amp: f32,
        stats: Arc<Stats>,
        errors: Arc<Mutex<Vec<String>>>,
    ) -> Result<cpal::Stream, cpal::Error>
    where
        T: SizedSample + FromSample<f32> + Send + 'static,
    {
        let callback = make_callback::<T>(
            config.channels as usize,
            config.sample_rate as f32,
            freq,
            amp,
            stats,
        );
        let started = Instant::now();
        device.build_output_stream(
            config,
            callback,
            move |err: cpal::Error| {
                if let Ok(mut list) = errors.lock() {
                    if list.len() < 200 {
                        list.push(format!(
                            "{:>7.3} с: {:?}: {err}",
                            started.elapsed().as_secs_f64(),
                            err.kind()
                        ));
                    }
                }
            },
            None,
        )
    }

    fn buffer_text(size: &SupportedBufferSize) -> String {
        match size {
            SupportedBufferSize::Range { min, max } if min == max => format!("{min}"),
            SupportedBufferSize::Range { min, max } => format!("{min}…{max}"),
            SupportedBufferSize::Unknown => "неизвестен".into(),
        }
    }

    fn device_name(device: &cpal::Device) -> String {
        device
            .description()
            .map(|d| d.name().to_string())
            .unwrap_or_else(|e| format!("<имя не получено: {e}>"))
    }

    /// Перечислить выходные устройства хоста и вернуть их вместе с именами.
    fn list_outputs(rep: &mut Report, host: &cpal::Host) -> Vec<(String, cpal::Device)> {
        let mut found = Vec::new();
        let devices = match host.output_devices() {
            Ok(d) => d,
            Err(e) => {
                rep.say(format!("  не удалось перечислить устройства: {e}"));
                return found;
            }
        };
        for device in devices {
            let name = device_name(&device);
            match device.default_output_config() {
                Ok(c) => {
                    let mut rates: Vec<u32> = device
                        .supported_output_configs()
                        .map(|list| {
                            list.flat_map(|r| [r.min_sample_rate(), r.max_sample_rate()])
                                .collect()
                        })
                        .unwrap_or_default();
                    rates.sort_unstable();
                    rates.dedup();
                    let rates = rates.iter().map(|r| r.to_string()).collect::<Vec<_>>().join(", ");
                    rep.say(format!(
                        "  «{name}»: выходов {}, сейчас {} Гц, формат {}, буфер {} сэмплов; частоты: {}",
                        c.channels(),
                        c.sample_rate(),
                        c.sample_format(),
                        buffer_text(c.buffer_size()),
                        if rates.is_empty() {
                            "нет данных"
                        } else {
                            &rates
                        },
                    ));
                }
                Err(e) => rep.say(format!("  «{name}»: настройки выхода не получены: {e}")),
            }
            found.push((name, device));
        }
        if found.is_empty() {
            rep.say("  устройств с выходами нет");
        }
        found
    }

    /// Имена драйверов ASIO из реестра: видно и те, что установлены, но не загрузились
    /// (пульт выключен, драйвер занят другой программой).
    fn asio_registry(rep: &mut Report) {
        for (label, key) in [
            ("64-бит", r"HKLM\SOFTWARE\ASIO"),
            ("32-бит", r"HKLM\SOFTWARE\WOW6432Node\ASIO"),
        ] {
            let out = std::process::Command::new("reg").args(["query", key]).output();
            let names: Vec<String> = match out {
                Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .filter_map(|l| l.trim().rsplit_once('\\').map(|(_, n)| n.to_string()))
                    .filter(|n| !n.eq_ignore_ascii_case("ASIO"))
                    .collect(),
                _ => Vec::new(),
            };
            if names.is_empty() {
                rep.say(format!("  реестр, {label}: драйверов ASIO нет"));
            } else {
                rep.say(format!("  реестр, {label}: {}", names.join("; ")));
            }
        }
    }

    fn system_info(rep: &mut Report) {
        let ver = std::process::Command::new("cmd")
            .args(["/c", "ver"])
            .output()
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .chars()
                    .filter(|c| c.is_ascii_graphic() || *c == ' ')
                    .collect::<String>()
                    .trim()
                    .to_string()
            })
            .unwrap_or_default();
        rep.say(format!("Windows: {ver}"));
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0);
        let (total, free) = memory_gb();
        rep.say(format!(
            "Процессор: {cores} потоков. Память: всего {total:.1} ГБ, свободно {free:.1} ГБ"
        ));
    }

    fn memory_gb() -> (f64, f64) {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        // SAFETY: структура из простых чисел, длина выставлена, как требует функция.
        unsafe {
            let mut m: MEMORYSTATUSEX = std::mem::zeroed();
            m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
            if GlobalMemoryStatusEx(&mut m) != 0 {
                let gb = 1024.0 * 1024.0 * 1024.0;
                return (m.ullTotalPhys as f64 / gb, m.ullAvailPhys as f64 / gb);
            }
        }
        (0.0, 0.0)
    }

    fn asio_host(rep: &mut Report) -> Option<cpal::Host> {
        #[cfg(feature = "asio")]
        {
            match cpal::host_from_id(cpal::HostId::Asio) {
                Ok(host) => Some(host),
                Err(e) => {
                    rep.say(format!("  хост ASIO не открылся: {e}"));
                    None
                }
            }
        }
        #[cfg(not(feature = "asio"))]
        {
            rep.say("  эта сборка без ASIO (собрана без SDK Steinberg): доступен только ключ --wasapi");
            None
        }
    }

    pub fn run() -> i32 {
        let opts = match parse_args() {
            Ok(o) => o,
            Err(msg) => {
                if !msg.is_empty() {
                    eprintln!("Ошибка: {msg}\n");
                }
                print!("{HELP}");
                return if msg.is_empty() { 0 } else { 2 };
            }
        };
        let mut rep = Report { lines: Vec::new() };
        let ok = probe(&opts, &mut rep);
        rep.say("");
        rep.say(if ok {
            "ИТОГ: проба прошла."
        } else {
            "ИТОГ: проба НЕ прошла, причина выше."
        });
        match rep.save() {
            Some(path) => println!("\nОтчёт записан в файл: {}", path.display()),
            None => println!("\nФайл отчёта записать не удалось: скопируй текст из этого окна."),
        }
        if opts.wait {
            println!("Пришли этот файл (или текст из окна) в чат MixPilot. Enter закрывает окно.");
            let mut line = String::new();
            let _ = std::io::stdin().read_line(&mut line);
        }
        if ok {
            0
        } else {
            1
        }
    }

    fn probe(opts: &Opts, rep: &mut Report) -> bool {
        rep.say(format!(
            "MixPilot probe {} (cpal 0.18, ASIO в сборке: {})",
            env!("CARGO_PKG_VERSION"),
            if cfg!(feature = "asio") { "да" } else { "нет" }
        ));
        system_info(rep);

        rep.say("");
        rep.say("Драйверы ASIO в системе:");
        asio_registry(rep);

        rep.say("");
        rep.say("Обычные устройства Windows (WASAPI), для справки:");
        let hosts = cpal::available_hosts();
        rep.say(format!(
            "  звуковые подсистемы: {}",
            hosts.iter().map(|h| h.name()).collect::<Vec<_>>().join(", ")
        ));
        let wasapi = cpal::default_host();
        let wasapi_devices = list_outputs(rep, &wasapi);

        let devices = if opts.wasapi {
            wasapi_devices
        } else {
            drop(wasapi_devices);
            rep.say("");
            rep.say("Драйверы ASIO, которые загрузились:");
            let Some(host) = asio_host(rep) else {
                return false;
            };
            list_outputs(rep, &host)
        };
        if opts.list_only {
            return true;
        }

        rep.say("");
        let chosen = if opts.wasapi && opts.device == Opts::default().device {
            // без пульта: берём устройство Windows по умолчанию
            cpal::default_host()
                .default_output_device()
                .map(|d| (device_name(&d), d))
        } else {
            devices
                .into_iter()
                .find(|(name, _)| name.to_lowercase().contains(&opts.device))
        };
        let Some((name, device)) = chosen else {
            rep.say(format!(
                "Драйвер со словом «{}» среди загрузившихся не найден.",
                opts.device
            ));
            rep.say("Проверь: пульт включён и подключён кабелем USB, драйвер Soundcraft установлен,");
            rep.say("другие звуковые программы закрыты (драйвер может пускать одну программу).");
            return false;
        };

        let default = match device.default_output_config() {
            Ok(c) => c,
            Err(e) => {
                rep.say(format!("«{name}»: настройки выхода не получены: {e}"));
                return false;
            }
        };
        let format = default.sample_format();
        let channels = default.channels().min(opts.outs as u16);
        let config = StreamConfig {
            channels,
            sample_rate: opts.rate,
            buffer_size: opts.buffer.map(BufferSize::Fixed).unwrap_or(BufferSize::Default),
        };
        rep.say(format!(
            "Открываю «{name}»: выходов {channels} из {}, {} Гц, формат {format}, буфер {}",
            default.channels(),
            config.sample_rate,
            match config.buffer_size {
                BufferSize::Fixed(n) => format!("{n} сэмплов"),
                BufferSize::Default => "как в панели драйвера".to_string(),
            }
        ));
        if (channels as usize) < opts.outs {
            rep.say(format!(
                "  внимание: у устройства только {channels} выходов, а нужно {}",
                opts.outs
            ));
        }

        let stats = Arc::new(Stats::new());
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let amp = 10f32.powf(opts.level_db / 20.0);
        let (s, e) = (stats.clone(), errors.clone());
        let built = match format {
            SampleFormat::I16 => open::<i16>(&device, config, opts.freq, amp, s, e),
            SampleFormat::I24 => open::<cpal::I24>(&device, config, opts.freq, amp, s, e),
            SampleFormat::I32 => open::<i32>(&device, config, opts.freq, amp, s, e),
            SampleFormat::F32 => open::<f32>(&device, config, opts.freq, amp, s, e),
            SampleFormat::F64 => open::<f64>(&device, config, opts.freq, amp, s, e),
            SampleFormat::U8 => open::<u8>(&device, config, opts.freq, amp, s, e),
            SampleFormat::U16 => open::<u16>(&device, config, opts.freq, amp, s, e),
            other => {
                rep.say(format!("Формат {other} проба не умеет."));
                return false;
            }
        };
        let stream = match built {
            Ok(stream) => stream,
            Err(e) => {
                rep.say(format!("Поток не открылся: {:?}: {e}", e.kind()));
                rep.say("Если драйвер занят, закрой MixPilot и другие звуковые программы и запусти пробу ещё раз.");
                return false;
            }
        };
        if let Err(e) = stream.play() {
            rep.say(format!("Поток не запустился: {:?}: {e}", e.kind()));
            return false;
        }
        let buffer = stream.buffer_size().ok();
        rep.say(format!(
            "Поток запущен. Буфер драйвера: {}",
            buffer
                .map(|b| format!("{b} сэмплов"))
                .unwrap_or_else(|| "не сообщён".into())
        ));

        rep.say("");
        rep.say(format!(
            "Через 3 секунды пойдёт тихий тон {} Гц, {} дБFS, по очереди в выходы 1–{channels}.",
            opts.freq, opts.level_db
        ));
        rep.say("На пульте по очереди должны загораться метры каналов, которые слушают USB.");
        std::thread::sleep(Duration::from_secs(3));
        for out in 0..channels as usize {
            let before = stats.callbacks.load(Relaxed);
            stats.target_out.store(out, Relaxed);
            std::thread::sleep(Duration::from_millis(opts.tone_ms));
            stats.target_out.store(NONE, Relaxed);
            std::thread::sleep(Duration::from_millis(80));
            let calls = stats.callbacks.load(Relaxed) - before;
            rep.say(format!(
                "  выход {:>2}: {}",
                out + 1,
                if calls > 0 {
                    "тон отправлен"
                } else {
                    "драйвер не забирал звук"
                }
            ));
        }

        if opts.hold_s > 0 {
            rep.say("");
            rep.say(format!(
                "Держу поток ещё {} с в тишине и меряю ровность…",
                opts.hold_s
            ));
            std::thread::sleep(Duration::from_secs(opts.hold_s));
        }
        drop(stream);

        let callbacks = stats.callbacks.load(Relaxed);
        let frames = stats.frames.load(Relaxed);
        rep.say("");
        rep.say("Замеры потока:");
        if callbacks == 0 {
            rep.say("  драйвер ни разу не забрал звук");
            return false;
        }
        let rate = config.sample_rate as f64;
        let avg_gap_ms = stats.sum_gap_us.load(Relaxed) as f64 / 1000.0 / (callbacks.max(2) - 1) as f64;
        rep.say(format!(
            "  вызовов {callbacks}, сэмплов {frames} ({:.1} с звука)",
            frames as f64 / rate
        ));
        rep.say(format!(
            "  сэмплов за вызов: от {} до {}",
            stats.min_frames.load(Relaxed),
            stats.max_frames.load(Relaxed)
        ));
        rep.say(format!(
            "  пауза между вызовами: в среднем {avg_gap_ms:.2} мс, самая длинная {:.2} мс (норма для буфера {:.2} мс)",
            stats.max_gap_us.load(Relaxed) as f64 / 1000.0,
            buffer.map(|b| b as f64 * 1000.0 / rate).unwrap_or(avg_gap_ms),
        ));
        rep.say(format!(
            "  задержка выхода по данным драйвера: {:.1} мс",
            stats.latency_us.load(Relaxed) as f64 / 1000.0
        ));
        let errors = errors.lock().map(|l| l.clone()).unwrap_or_default();
        if errors.is_empty() {
            rep.say("  сообщений об ошибках и провалах от драйвера: нет");
        } else {
            rep.say(format!("  сообщений от драйвера: {}", errors.len()));
            for line in errors.iter().take(20) {
                rep.say(format!("    {line}"));
            }
        }
        true
    }
}
