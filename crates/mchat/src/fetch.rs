//! Скачать один большой файл: продолжить с места, где оборвалось, и сверить сумму SHA-256.
//!
//! Так качаются записи уроков ([`crate::media`]) и слух ([`crate::ears`]).

use crate::{api, files, text};
use std::path::Path;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::sync::watch;

/// Почему не скачалось.
#[derive(Debug)]
pub(crate) enum Trouble {
    /// Связь: подождать и продолжить.
    Net(String),
    /// Повторять незачем: файла нет или он не записывается на диск.
    Fatal(String),
    Stopped,
}

/// Файл на сайте.
pub(crate) struct Remote<'a> {
    pub address: reqwest::Url,
    pub size: u64,
    pub sha256: &'a str,
}

pub(crate) fn on_disk(why: std::io::Error) -> Trouble {
    Trouble::Fatal(format!("не записывается на диск ({why})"))
}

/// Скачать файл в `partial`. Что лежит там с прошлого раза, второй раз не качается. `got` узнаёт,
/// сколько байтов уже есть. Файл остаётся в `partial`, только если он пришёл целиком и верным.
pub(crate) async fn fetch(
    client: &reqwest::Client,
    remote: &Remote<'_>,
    partial: &Path,
    stall: Duration,
    stopped: &mut watch::Receiver<u64>,
    got: &mut (dyn FnMut(u64) + Send),
) -> Result<(), Trouble> {
    if let Some(dir) = partial.parent() {
        std::fs::create_dir_all(dir).map_err(on_disk)?;
    }
    let mut have = std::fs::metadata(partial).map_or(0, |meta| meta.len());
    if have > remote.size {
        have = 0;
    }
    if have < remote.size {
        pour(client, remote, partial, have, stall, stopped, got).await?;
    }
    let sum = {
        let partial = partial.to_path_buf();
        tokio::task::spawn_blocking(move || files::sha256(&partial))
            .await
            .ok()
            .and_then(Result::ok)
    };
    if sum.as_deref() != Some(remote.sha256) {
        let _ = std::fs::remove_file(partial);
        return Err(Trouble::Net("файл скачался с ошибкой, качаю заново".into()));
    }
    Ok(())
}

/// Дописать `partial` с байта `have` до конца файла.
async fn pour(
    client: &reqwest::Client,
    remote: &Remote<'_>,
    partial: &Path,
    have: u64,
    stall: Duration,
    stopped: &mut watch::Receiver<u64>,
    got: &mut (dyn FnMut(u64) + Send),
) -> Result<(), Trouble> {
    let net = |e: &reqwest::Error| Trouble::Net(api::net_error(e));
    let stalled = || Trouble::Net("хранилище не отвечает".into());
    let mut request = client.get(remote.address.clone());
    if have > 0 {
        request = request.header("Range", format!("bytes={have}-"));
    }
    let mut answer = tokio::select! {
        answer = tokio::time::timeout(stall, api::deliver(request)) => {
            answer.map_err(|_| stalled())?.map_err(|e| net(&e))?
        }
        _ = stopped.changed() => return Err(Trouble::Stopped),
    };
    let status = answer.status().as_u16();
    let mut have = have;
    match status {
        206 => {}
        // хранилище не умеет продолжать: с начала
        200 => have = 0,
        403 | 404 | 410 => {
            return Err(Trouble::Fatal(format!(
                "в хранилище нет такого файла (HTTP {status})"
            )))
        }
        // начатое длиннее, чем теперь файл в хранилище
        416 => {
            let _ = std::fs::remove_file(partial);
            return Err(Trouble::Net("файл в хранилище сменился".into()));
        }
        _ => return Err(Trouble::Net(format!("HTTP {status}"))),
    }
    let mut out = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(have > 0)
        .truncate(have == 0)
        .open(partial)
        .await
        .map_err(on_disk)?;
    got(have);
    let ended = loop {
        let chunk = tokio::select! {
            chunk = tokio::time::timeout(stall, answer.chunk()) => chunk,
            _ = stopped.changed() => break Err(Trouble::Stopped),
        };
        match chunk {
            Err(_) => break Err(stalled()),
            Ok(Err(e)) => break Err(net(&e)),
            Ok(Ok(None)) => break Ok(()),
            Ok(Ok(Some(chunk))) => {
                have += chunk.len() as u64;
                if have > remote.size {
                    break Err(Trouble::Net("пришло больше, чем должно".into()));
                }
                out.write_all(&chunk).await.map_err(on_disk)?;
                got(have);
            }
        }
    };
    // что пришло, пригодится в следующий раз
    out.flush().await.map_err(on_disk)?;
    drop(out);
    ended?;
    if have != remote.size {
        return Err(Trouble::Net(format!(
            "пришло {} из {}",
            text::size(have),
            text::size(remote.size)
        )));
    }
    Ok(())
}

/// За столько последних секунд считается скорость.
const SPEED_OVER: Duration = Duration::from_secs(10);

/// Скорость скачивания за последние секунды.
#[derive(Debug, Default)]
pub(crate) struct Speed {
    /// Скачано к такому времени.
    samples: std::collections::VecDeque<(Instant, u64)>,
}

impl Speed {
    pub fn clear(&mut self) {
        self.samples.clear();
    }

    /// К времени `at` скачано `done` байтов: сколько выходит в секунду.
    pub fn count(&mut self, at: Instant, done: u64) -> u64 {
        self.samples.push_back((at, done));
        let old = |first: &(Instant, u64)| at.duration_since(first.0) > SPEED_OVER;
        while self.samples.len() > 2 && self.samples.front().is_some_and(old) {
            self.samples.pop_front();
        }
        self.samples.front().map_or(0, |(first, bytes)| {
            let seconds = at.duration_since(*first).as_secs_f64();
            if seconds < 0.2 {
                0
            } else {
                (done.saturating_sub(*bytes) as f64 / seconds) as u64
            }
        })
    }
}
