// MixPilot audio — плеер стемов для учебного стенда MixPilot.
// Copyright (C) 2026 MixPilot authors
//
// This program is free software: you can redistribute it and/or modify it under the terms of the
// GNU General Public License as published by the Free Software Foundation, either version 3 of the
// License, or (at your option) any later version. It is distributed WITHOUT ANY WARRANTY; see the
// GNU General Public License (file LICENSE) for details.
//
// Что делает: играет стемы песни в выходы звуковой карты пульта, каждую дорожку в свой выход.
// Запускается приложением MixPilot как дочерний процесс и управляется строками JSON: команды
// приходят в stdin, ответы и события уходят в stdout (описание — docs/protocol.md). Когда
// приложение закрывается, stdin кончается, плеер останавливает звук и отпускает драйвер.

#[cfg(target_os = "macos")]
mod coreaudio;
#[cfg(windows)]
mod cpal_backend;
mod device;
mod mixdown;
mod player;
mod protocol;

use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Что приходит управляющему потоку.
pub enum Msg {
    /// Строка из stdin.
    Line(String),
    /// stdin закрыт: приложение вышло.
    Eof,
    /// Песня прочитана (или нет).
    Loaded(Box<player::LoadDone>),
    /// Звуковая карта перестала работать.
    Device(device::DeviceLost),
}

/// Вывод плеера: по строке JSON на сообщение. Пишут в него и управляющий поток, и загрузчики.
#[derive(Clone)]
pub struct Out {
    stdout: Arc<Mutex<std::io::Stdout>>,
    dead: Arc<AtomicBool>,
}

impl Out {
    fn new() -> Out {
        Out {
            stdout: Arc::new(Mutex::new(std::io::stdout())),
            dead: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn send(&self, value: &serde_json::Value) {
        let mut line = value.to_string();
        line.push('\n');
        let mut stdout = self.stdout.lock().unwrap_or_else(|e| e.into_inner());
        if stdout
            .write_all(line.as_bytes())
            .and_then(|()| stdout.flush())
            .is_err()
        {
            // читать нас больше некому: приложение вышло
            self.dead.store(true, Relaxed);
        }
    }

    pub fn dead(&self) -> bool {
        self.dead.load(Relaxed)
    }
}

const HELP: &str = "\
mixpilot-audio — плеер стемов MixPilot. Управляется строками JSON через stdin/stdout.

Ключи:
  --cache-mb N   сколько мегабайт памяти можно занять песнями (по умолчанию 1536)
  --pos-hz N     сколько раз в секунду сообщать позицию (по умолчанию 50)
  --version      версия
  --help         эта справка

Команды и события описаны в docs/protocol.md. Пример:
  {\"id\":1,\"cmd\":\"hello\"}
";

fn parse_args() -> Result<Option<player::Config>, String> {
    let mut config = player::Config {
        cache_bytes: 1536 << 20,
        tick: Duration::from_millis(20),
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut number = |name: &str| -> Result<u64, String> {
            let value = args.next().ok_or_else(|| format!("после {name} нужно число"))?;
            value
                .parse::<u64>()
                .map_err(|_| format!("после {name} нужно число, а не «{value}»"))
        };
        match arg.as_str() {
            "--cache-mb" => config.cache_bytes = number("--cache-mb")?.saturating_mul(1 << 20),
            "--pos-hz" => {
                let hz = number("--pos-hz")?.clamp(1, 200);
                config.tick = Duration::from_micros(1_000_000 / hz);
            }
            "--version" | "-V" => {
                println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            "--help" | "-h" | "/?" => {
                print!("{HELP}");
                return Ok(None);
            }
            other => return Err(format!("неизвестный ключ «{other}» (справка: --help)")),
        }
    }
    Ok(Some(config))
}

/// Windows по умолчанию будит потоки раз в 15,6 мс: позиция шла бы рывками. Просим 1 мс.
#[cfg(windows)]
fn fine_timer() {
    // SAFETY: обычный вызов Windows API без указателей.
    unsafe {
        windows_sys::Win32::Media::timeBeginPeriod(1);
    }
}

#[cfg(not(windows))]
fn fine_timer() {}

fn main() {
    let config = match parse_args() {
        Ok(Some(config)) => config,
        Ok(None) => return,
        Err(message) => {
            eprintln!("mixpilot-audio: {message}");
            std::process::exit(2);
        }
    };
    fine_timer();

    let (tx, rx) = mpsc::channel();
    let lines = tx.clone();
    let reader = std::thread::Builder::new()
        .name("mixpilot-stdin".into())
        .spawn(move || {
            let mut stdin = std::io::stdin().lock();
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match stdin.read_until(b'\n', &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let line = String::from_utf8_lossy(&buf).into_owned();
                        if lines.send(Msg::Line(line)).is_err() {
                            return;
                        }
                    }
                }
            }
            let _ = lines.send(Msg::Eof);
        });
    if let Err(e) = reader {
        eprintln!("mixpilot-audio: не запустился поток чтения команд: {e}");
        std::process::exit(1);
    }

    let code = player::Player::new(config, Out::new(), tx).run(rx);
    std::process::exit(code);
}
