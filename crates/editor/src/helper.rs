//! Вспомогательная программа: своя работа в отдельном процессе.
//!
//! Тяжёлое и рискованное Studio отдаёт другой программе: слушать запись, распаковывать чужой файл. Та
//! работает без окна и с низким приоритетом, рассказывает о ходе строками и закрывается, когда кончит или
//! когда Studio больше нет.

use std::ffi::OsStr;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::Duration;

/// Как часто смотреть, не остановили ли программу.
const LOOK: Duration = Duration::from_millis(50);

/// Чем кончилась программа.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// Её остановили.
    Stopped,
    /// Она закрылась сама с таким кодом. Без кода — её закрыла система: например, программа упала.
    Closed(Option<i32>),
}

/// Запустить `program` и отдавать в `on` каждую её строку. Ждёт до конца; `stop` стал `true` — программа
/// закрывается.
pub fn run<A: AsRef<OsStr>>(
    program: &Path,
    args: &[A],
    stop: &AtomicBool,
    on: &mut dyn FnMut(&str),
) -> io::Result<End> {
    let mut child = quiet(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    // пока этот конец открыт, программа знает, что Studio жива
    let alive = child.stdin.take();
    let lines = child.stdout.take().map(BufReader::new);
    let (say, said) = channel();
    std::thread::spawn(move || {
        for line in lines.into_iter().flat_map(BufRead::lines).map_while(Result::ok) {
            if say.send(line).is_err() {
                break;
            }
        }
    });
    loop {
        if stop.load(SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(End::Stopped);
        }
        match said.recv_timeout(LOOK) {
            Ok(line) => on(&line),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    drop(alive);
    Ok(End::Closed(child.wait()?.code()))
}

/// Запуск без чёрного окна и с низким приоритетом: звук и окно Studio важнее.
#[cfg(windows)]
fn quiet(program: &Path) -> Command {
    use std::os::windows::process::CommandExt;
    const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x4000;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = Command::new(program);
    command.creation_flags(BELOW_NORMAL_PRIORITY_CLASS | CREATE_NO_WINDOW);
    command
}

/// Запуск с низким приоритетом: звук и окно Studio важнее. `nice` становится самой программой, поэтому
/// остановить её можно как обычно.
#[cfg(not(windows))]
fn quiet(program: &Path) -> Command {
    let nice = Path::new("/usr/bin/nice");
    // о том, что самой программы нет, `nice` сказал бы словами, которых никто не читает
    if !nice.is_file() || !program.is_file() {
        return Command::new(program);
    }
    let mut command = Command::new(nice);
    command.args(["-n", "10"]).arg(program);
    command
}

/// Закрыть эту программу, когда закроется Studio, которая её запустила. Зовёт сама вспомогательная
/// программа.
pub fn leave_with_studio() {
    std::thread::spawn(|| {
        let mut rest = [0u8; 64];
        while matches!(io::stdin().read(&mut rest), Ok(got) if got > 0) {}
        std::process::exit(3);
    });
}

/// Сказать Studio строку JSON. Зовёт сама вспомогательная программа.
pub fn say(line: &serde_json::Value) {
    let mut out = io::stdout().lock();
    // Studio закрылась — сказать некому; об этом же скажет стандартный ввод
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}
