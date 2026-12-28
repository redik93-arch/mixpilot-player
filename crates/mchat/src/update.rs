//! Новая версия программы: проверить, скачать, запустить установщик.
//!
//! На сайте лежит `latest.json`: версия, имя установщика, его размер и сумма SHA-256, что нового.
//! Программа смотрит туда при запуске и потом раз в шесть часов. Новая версия — экран предлагает
//! обновиться; по кнопке установщик качается, пока человек работает дальше, и сверяется с суммой.
//! Устанавливается он, когда программа закрывается: проект к этому времени уже сохранён или
//! закрыт самим человеком. Установщик ставит новую версию тихо и открывает программу снова.
//!
//! Права администратора не нужны: программа стоит в папке пользователя.
//!
//! На Mac вместо установщика образ `.dmg` с готовой программой. Ставит её короткий скрипт
//! (`update_mac.sh`): ждёт, пока программа закроется, и заменяет её папку `.app` новой.

use crate::journal::Journal;
use crate::log::Log;
use crate::{api, files, lock, text, Wake};
use serde_json::{json, Value};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

/// Сколько ждать `latest.json`.
const CHECK_TIMEOUT: Duration = Duration::from_secs(8);
/// Чаще не проверяем: окно открывают и закрывают.
const CHECK_PAUSE_MS: i64 = 60_000;
/// Как часто смотреть, не кончилась ли проверка, которую ждёт скачивание.
const CHECK_WAIT: Duration = Duration::from_millis(100);
/// Как часто проверять, пока программа открыта.
pub const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);
/// Соединение, из которого столько ничего не приходит, зависло.
const STALL: Duration = Duration::from_secs(60);
/// `latest.json` с разделом «что нового» — единицы килобайт.
const LATEST_MAX: usize = 256 * 1024;
/// Файл установщика: `MixPilot-Studio-Setup-0.2.0.exe`, у Mac — образ `MixPilot-Studio-0.2.0.dmg`.
const SETUP_NAME: &str = if cfg!(target_os = "macos") {
    "MixPilot-Studio-"
} else {
    "MixPilot-Studio-Setup-"
};
const SETUP_KIND: &str = if cfg!(target_os = "macos") { "dmg" } else { "exe" };
/// Лог последней установки: его прикладывает «Сообщить о проблеме».
pub const INSTALL_LOG: &str = "install.log";
/// Отметка о начатой установке: по ней следующий запуск узнаёт, чем она кончилась.
const STARTED: &str = "started.json";

/// Что происходит с обновлением.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Idle,
    Checking,
    Downloading,
    /// Установщик скачан и проверен: осталось закрыть программу.
    Ready,
    /// Установщик запущен: программа сейчас закроется.
    Installing,
}

/// Сборка программы, которая работает.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Build {
    /// Номер её выпуска.
    pub version: String,
    /// Проба перед выпуском: у неё уже его номер, но сам выпуск новее.
    pub trial: bool,
}

impl Build {
    /// Выпуск `version` новее этой сборки.
    pub fn is_older_than(&self, version: &str) -> bool {
        let order = compare(&self.version, version);
        order.is_lt() || (self.trial && order.is_eq())
    }
}

impl fmt::Display for Build {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let trial = if self.trial { " (проба)" } else { "" };
        write!(f, "{}{trial}", self.version)
    }
}

/// Что показывает экран.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Update {
    /// Адрес обновлений есть в настройках.
    pub enabled: bool,
    pub current: Build,
    /// Последняя версия на сайте. Пусто — ещё не узнали.
    pub latest: String,
    /// Она новее нашей.
    pub available: bool,
    /// Что нового, текстом.
    pub notes: String,
    /// Страница загрузки.
    pub page: Option<String>,
    pub size: u64,
    pub checked_at: Option<i64>,
    pub phase: Phase,
    /// Сколько установщика уже скачано, от 0 до 1.
    pub progress: f32,
    /// Эта версия только что встала вместо прежней: первый запуск после обновления.
    pub installed: bool,
    /// Почему не вышло проверить. Не мешает работать.
    pub check_error: String,
    /// Почему не вышло обновиться.
    pub error: String,
}

/// `latest.json`, разобранный.
#[derive(Debug, Clone, PartialEq)]
struct Latest {
    version: String,
    url: reqwest::Url,
    sha256: String,
    size: u64,
    notes: String,
    page: Option<String>,
}

struct State {
    view: Update,
    latest: Option<Latest>,
    /// Скачанный и проверенный установщик.
    setup: Option<PathBuf>,
}

pub struct Updater {
    client: reqwest::Client,
    address: Option<reqwest::Url>,
    dir: PathBuf,
    log: Arc<Log>,
    journal: Arc<Journal>,
    wake: Wake,
    state: Mutex<State>,
}

/// Сравнить версии вида `x.y.z`: больше нуля — первая новее. Хвост вроде `-beta` не считается.
pub fn compare(a: &str, b: &str) -> std::cmp::Ordering {
    let parts = |version: &str| -> Vec<u64> {
        let version = version.trim().trim_start_matches(['v', 'V']);
        let numbers = version.split(['-', '+']).next().unwrap_or_default();
        let mut parts: Vec<u64> = numbers
            .split('.')
            .take(3)
            .map(|part| part.parse().unwrap_or(0))
            .collect();
        parts.resize(3, 0);
        parts
    };
    parts(a).cmp(&parts(b))
}

/// Версия годится для имени файла и для экрана.
pub fn is_version(text: &str) -> bool {
    (1..=40).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'))
        && text
            .trim_start_matches(['v', 'V'])
            .starts_with(|c: char| c.is_ascii_digit())
}

fn read_latest(bytes: &[u8], address: &reqwest::Url) -> Result<Latest, String> {
    let raw: Value = serde_json::from_slice(bytes).map_err(|_| "в latest.json не JSON".to_string())?;
    let word = |name: &str| raw.get(name).and_then(Value::as_str).unwrap_or("").trim();
    let version = word("version");
    if !is_version(version) {
        return Err("в latest.json нет версии".into());
    }
    let url = Some(word("url"))
        .filter(|url| !url.is_empty())
        .and_then(|url| address.join(url).ok())
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .ok_or("в latest.json нет адреса установщика")?;
    // с шифрованного адреса — только шифрованный: иначе подменят и файл, и сумму
    if address.scheme() == "https" && url.scheme() != "https" {
        return Err("установщик лежит по незащищённому адресу".into());
    }
    let sha256 = word("sha256").to_lowercase();
    if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("в latest.json нет контрольной суммы установщика".into());
    }
    let page = match word("page") {
        "" => "./",
        page => page,
    };
    Ok(Latest {
        version: version.to_string(),
        url,
        sha256,
        size: raw.get("size").and_then(Value::as_u64).unwrap_or(0),
        notes: text::cut(
            raw.get("notes").and_then(Value::as_str).unwrap_or("").trim(),
            20_000,
        )
        .to_string(),
        page: address
            .join(page)
            .ok()
            .filter(|url| matches!(url.scheme(), "http" | "https"))
            .map(|url| url.to_string()),
    })
}

impl Updater {
    /// `address` — где лежит `latest.json`, `dir` — папка для установщика и лога установки.
    pub fn new(
        client: reqwest::Client,
        address: Option<&str>,
        current: Build,
        dir: PathBuf,
        log: Arc<Log>,
        journal: Arc<Journal>,
        wake: Wake,
    ) -> Arc<Updater> {
        let address = address
            .and_then(|address| reqwest::Url::parse(address.trim()).ok())
            .filter(|url| matches!(url.scheme(), "http" | "https"));
        // установщики прошлых обновлений больше не нужны
        for name in files::names(&dir) {
            if name.starts_with(SETUP_NAME) {
                let _ = std::fs::remove_file(dir.join(name));
            }
        }
        let updater = Updater {
            client,
            dir,
            log,
            journal,
            wake,
            state: Mutex::new(State {
                view: Update {
                    enabled: address.is_some(),
                    current,
                    ..Update::default()
                },
                latest: None,
                setup: None,
            }),
            address,
        };
        updater.look_back();
        Arc::new(updater)
    }

    /// Чем кончилась установка, которую начал прошлый запуск программы.
    fn look_back(&self) {
        let file = self.dir.join(STARTED);
        let started = files::read_json(&file).ok().flatten();
        let _ = std::fs::remove_file(&file);
        let Some(started) = started else {
            return;
        };
        let version = |name: &str| {
            let text = started.get(name).and_then(Value::as_str)?;
            is_version(text).then(|| text.to_string())
        };
        let Some(wanted) = version("version") else {
            return;
        };
        let mut state = lock(&self.state);
        let current = state.view.current.clone();
        if current.is_older_than(&wanted) {
            self.failed(
                &wanted,
                &format!("установщик отработал, а версия осталась {current}"),
            );
            state.view.error = format!(
                "Обновление до {wanted} не установилось, работает прежняя версия {current}. Попробуйте ещё раз \
                 или скачайте установщик со страницы загрузки."
            );
        } else {
            let from = version("from").unwrap_or_default();
            self.log
                .say(&format!("обновление: {from} → {current} установлено"));
            self.journal
                .event("update.installed", json!({ "from": from, "latest": wanted }));
            state.view.installed = true;
        }
    }

    /// Человек увидел, что программа обновилась.
    pub fn forget_installed(&self) {
        self.set(|state| state.view.installed = false);
    }

    pub fn view(&self) -> Update {
        lock(&self.state).view.clone()
    }

    fn set(&self, change: impl FnOnce(&mut State)) {
        change(&mut lock(&self.state));
        (self.wake)();
    }

    /// Проверить, есть ли новая версия. `by_hand` — попросил человек: тогда без паузы.
    pub async fn check(&self, by_hand: bool) {
        if let Some(address) = self.start_check(by_hand) {
            self.finish_check(&address).await;
        }
    }

    /// Начать проверку: экран показывает её с этой минуты, а сайт спросит [`Updater::finish_check`] по
    /// адресу, который отсюда вернулся. `None` — проверять незачем или проверка уже идёт.
    pub fn start_check(&self, by_hand: bool) -> Option<reqwest::Url> {
        let address = self.address.clone()?;
        {
            let mut state = lock(&self.state);
            let view = &mut state.view;
            let fresh = view
                .checked_at
                .is_some_and(|at| (0..CHECK_PAUSE_MS).contains(&(files::now_ms() - at)));
            if view.phase != Phase::Idle || (fresh && !by_hand) {
                return None;
            }
            view.phase = Phase::Checking;
            view.check_error.clear();
        }
        (self.wake)();
        Some(address)
    }

    /// Спросить сайт о новой версии и показать, что он ответил.
    pub async fn finish_check(&self, address: &reqwest::Url) {
        let found = self.ask(address).await;
        self.set(|state| {
            state.view.phase = Phase::Idle;
            state.view.checked_at = Some(files::now_ms());
            match found {
                Ok(latest) => {
                    let newer = state.view.current.is_older_than(&latest.version);
                    self.log.say(&format!(
                        "обновления: у нас {}, на сайте {}{}",
                        state.view.current,
                        latest.version,
                        if newer {
                            " — есть новая версия"
                        } else {
                            ""
                        }
                    ));
                    if newer && state.view.latest != latest.version {
                        self.journal
                            .event("update.available", json!({ "latest": latest.version }));
                    }
                    state.view.latest = latest.version.clone();
                    state.view.available = newer;
                    state.view.notes = latest.notes.clone();
                    state.view.page = latest.page.clone();
                    state.view.size = latest.size;
                    state.latest = Some(latest);
                }
                Err(why) => {
                    // нет связи — не беда: программа работает как работала
                    self.log.say(&format!("обновления: не удалось проверить — {why}"));
                    self.journal
                        .event("update.check_failed", json!({ "message": why }));
                    state.view.check_error = format!("Не удалось проверить обновления: {why}");
                }
            }
        });
    }

    async fn ask(&self, address: &reqwest::Url) -> Result<Latest, String> {
        let work = async {
            let request = self
                .client
                .get(address.clone())
                .header("Cache-Control", "no-cache");
            let mut answer = api::deliver(request).await.map_err(|e| api::net_error(&e))?;
            if !answer.status().is_success() {
                return Err(format!("HTTP {}", answer.status().as_u16()));
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = answer.chunk().await.map_err(|e| api::net_error(&e))? {
                bytes.extend_from_slice(&chunk);
                if bytes.len() > LATEST_MAX {
                    return Err("latest.json слишком велик".into());
                }
            }
            read_latest(&bytes, address)
        };
        tokio::time::timeout(CHECK_TIMEOUT, work)
            .await
            .unwrap_or_else(|_| Err("сайт не ответил".into()))
    }

    /// Забыть, почему не вышло обновиться в прошлый раз: человек пробует снова.
    pub fn forget_error(&self) {
        self.set(|state| state.view.error.clear());
    }

    /// Скачать установщик новой версии. Ход и ошибка — в [`Updater::view`].
    pub async fn download(&self) {
        // нажали посреди проверки: она недолгая, скачивание начнётся сразу за ней
        while lock(&self.state).view.phase == Phase::Checking {
            tokio::time::sleep(CHECK_WAIT).await;
        }
        let latest = {
            let mut state = lock(&self.state);
            if state.view.phase != Phase::Idle || !state.view.available {
                return;
            }
            let Some(latest) = state.latest.clone() else {
                return;
            };
            state.view.phase = Phase::Downloading;
            state.view.progress = 0.0;
            state.view.error.clear();
            latest
        };
        (self.wake)();
        self.log
            .say(&format!("обновление: качаю {} ({})", latest.version, latest.url));
        self.journal.event(
            "update.download_start",
            json!({ "latest": latest.version, "size": latest.size }),
        );
        let done = self.fetch(&latest).await;
        self.set(|state| match done {
            Ok(setup) => {
                self.log
                    .say(&format!("обновление: {} скачано и проверено", latest.version));
                state.view.phase = Phase::Ready;
                state.view.progress = 1.0;
                state.setup = Some(setup);
            }
            Err(why) => {
                self.failed(&latest.version, &why);
                state.view.phase = Phase::Idle;
                state.view.error = why;
            }
        });
    }

    fn failed(&self, version: &str, why: &str) {
        self.log.say(&format!("обновление: не вышло — {why}"));
        self.journal
            .event("update.failed", json!({ "latest": version, "message": why }));
    }

    async fn fetch(&self, latest: &Latest) -> Result<PathBuf, String> {
        std::fs::create_dir_all(&self.dir).map_err(|e| format!("не создаётся папка обновления: {e}"))?;
        let setup = self
            .dir
            .join(format!("{SETUP_NAME}{}.{SETUP_KIND}", latest.version));
        let partial = self.dir.join(format!("{SETUP_NAME}{}.part", latest.version));
        let sum = |file: PathBuf| async move {
            tokio::task::spawn_blocking(move || files::sha256(&file))
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_default()
        };
        // уже скачан, а программу закрыли раньше, чем он понадобился
        if setup.exists() && sum(setup.clone()).await == latest.sha256 {
            return Ok(setup);
        }
        let stalled = |_| "сайт перестал отвечать — попробуйте ещё раз".to_string();
        let request = self.client.get(latest.url.clone());
        let mut answer = tokio::time::timeout(STALL, api::deliver(request))
            .await
            .map_err(stalled)?
            .map_err(|e| format!("не удалось скачать установщик: {}", api::net_error(&e)))?;
        if !answer.status().is_success() {
            return Err(format!(
                "не удалось скачать установщик: HTTP {}",
                answer.status().as_u16()
            ));
        }
        let total = answer
            .content_length()
            .filter(|total| *total > 0)
            .unwrap_or(latest.size);
        let on_disk = |e: std::io::Error| format!("установщик не записывается на диск: {e}");
        let mut out = tokio::fs::File::create(&partial).await.map_err(on_disk)?;
        let mut got = 0u64;
        let mut told = std::time::Instant::now();
        loop {
            let chunk = tokio::time::timeout(STALL, answer.chunk())
                .await
                .map_err(stalled)?
                .map_err(|e| format!("не удалось скачать установщик: {}", api::net_error(&e)))?;
            let Some(chunk) = chunk else { break };
            got += chunk.len() as u64;
            out.write_all(&chunk).await.map_err(on_disk)?;
            if total > 0 && told.elapsed() > Duration::from_millis(200) {
                told = std::time::Instant::now();
                self.set(|state| state.view.progress = (got as f32 / total as f32).min(0.99));
            }
        }
        out.flush().await.map_err(on_disk)?;
        drop(out);
        if sum(partial.clone()).await != latest.sha256 {
            let _ = std::fs::remove_file(&partial);
            return Err(
                "установщик скачался с ошибкой: не сходится контрольная сумма. Попробуйте ещё раз".into(),
            );
        }
        files::rename(&partial, &setup).map_err(on_disk)?;
        Ok(setup)
    }

    /// Запустить скачанный установщик через `launch`. Программа сразу после этого закрывается:
    /// установщик ждёт этого, ставит новую версию тихо и открывает программу снова.
    pub fn install(&self, launch: impl Fn(&Path, &Path) -> std::io::Result<()>) -> Result<(), String> {
        let (setup, version) = {
            let state = lock(&self.state);
            match (&state.setup, state.view.phase) {
                (Some(setup), Phase::Ready) => (setup.clone(), state.view.latest.clone()),
                _ => return Err("установщик ещё не скачан".into()),
            }
        };
        self.log.say(&format!("обновление: запускаю {}", setup.display()));
        // не записалась — следующий запуск только не скажет, что программа обновилась
        let started = self.dir.join(STARTED);
        let from = lock(&self.state).view.current.version.clone();
        let _ = files::write_json(&started, &json!({ "version": version, "from": from }));
        match launch(&setup, &self.dir.join(INSTALL_LOG)) {
            Ok(()) => {
                self.journal
                    .event("update.install_start", json!({ "latest": version }));
                self.set(|state| state.view.phase = Phase::Installing);
                Ok(())
            }
            Err(why) => {
                let _ = std::fs::remove_file(&started);
                let why = format!("установщик не запустился: {why}");
                self.failed(&version, &why);
                self.set(|state| {
                    // файл мог исчезнуть или его держит антивирус: пусть скачается заново
                    state.view.phase = Phase::Idle;
                    state.setup = None;
                    state.view.error.clone_from(&why);
                });
                Err(why)
            }
        }
    }
}

/// Параметры установщика: тихо, без вопросов и перезагрузки, с логом, и открыть программу снова.
#[cfg_attr(not(windows), allow(dead_code))]
fn setup_line(log: &Path) -> String {
    format!(
        "/SILENT /SUPPRESSMSGBOXES /NORESTART /RELAUNCH=1 /LOG=\"{}\"",
        log.display()
    )
}

/// Запустить установщик `setup`; свой лог он пишет в `log`.
#[cfg(windows)]
pub fn launch(setup: &Path, log: &Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    /// Установщик живёт сам по себе: программа закроется раньше него.
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    std::process::Command::new(setup)
        .raw_arg(setup_line(log))
        .creation_flags(DETACHED_PROCESS)
        .spawn()
        .map(|_| ())
}

/// Поставить новую версию на Mac с образа `setup`. Работает скрипт, а программа сразу закрывается;
/// что он делал, видно в `log`.
#[cfg(target_os = "macos")]
pub fn launch(setup: &Path, log: &Path) -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    let app = mac::bundle(&exe).map_err(std::io::Error::other)?;
    mac::swap(setup, app, std::process::id(), log)?
        .spawn()
        .map(|_| ())
}

/// Запустить установщик: на этой системе его нет.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn launch(_setup: &Path, _log: &Path) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "обновление ставится только на Windows и macOS",
    ))
}

/// Замена программы на Mac. Собирается и на Linux: там это проверяют тесты.
#[cfg(unix)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod mac {
    use std::os::unix::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    const SWAP: &str = include_str!("update_mac.sh");

    /// Папка `.app`, в которой лежит программа `exe`, если её можно заменить.
    pub(super) fn bundle(exe: &Path) -> Result<&Path, String> {
        let app = exe
            .ancestors()
            .nth(3)
            .filter(|dir| dir.extension().is_some_and(|kind| kind == "app"))
            .ok_or("программа запущена не из папки .app")?;
        // Программу, которую из «Загрузок» никуда не перенесли, macOS открывает из временной копии
        if app
            .components()
            .any(|part| part.as_os_str() == "AppTranslocation")
        {
            return Err(
                "программа открыта не из папки «Программы». Перетащите её туда и откройте оттуда".into(),
            );
        }
        let place = app.parent().unwrap_or(app);
        let probe = PathBuf::from(place).join(format!(".mixpilot-{}", std::process::id()));
        std::fs::write(&probe, "").map_err(|_| {
            format!(
                "в папку {} нельзя записать. Скачайте образ со страницы загрузки и перетащите программу в \
                 «Программы»",
                place.display()
            )
        })?;
        let _ = std::fs::remove_file(&probe);
        Ok(app)
    }

    /// Скрипт, который заменит `app` программой с образа `image`, когда кончится процесс `pid`.
    pub(super) fn swap(image: &Path, app: &Path, pid: u32, log: &Path) -> std::io::Result<Command> {
        let log = std::fs::File::create(log)?;
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", SWAP, "mixpilot-update"])
            .arg(pid.to_string())
            .arg(image)
            .arg(app)
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .current_dir("/")
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log)
            // своя группа: когда программа закрывается, система убирает всю её группу
            .process_group(0);
        Ok(command)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cmp::Ordering;

    #[test]
    fn versions_are_compared_by_numbers() {
        assert_eq!(compare("0.10.0", "0.9.9"), Ordering::Greater);
        assert_eq!(compare("v0.2.0", "0.2.0"), Ordering::Equal);
        assert_eq!(compare("0.2.0-beta.1", "0.2.0"), Ordering::Equal);
        assert_eq!(compare("1", "0.99.99"), Ordering::Greater);
        assert_eq!(compare("0.2", "0.2.1"), Ordering::Less);
        for good in ["0.2.0", "v1.0", "0.3.0-beta.2"] {
            assert!(is_version(good), "{good}");
        }
        for bad in ["", "скоро", "beta", "0.2/../x", &"1".repeat(50)] {
            assert!(!is_version(bad), "{bad}");
        }
    }

    #[test]
    fn a_trial_is_older_than_the_release_it_was_built_for() {
        let build = |trial| Build {
            version: "0.4.0".into(),
            trial,
        };
        for (version, than_release, than_trial) in [
            ("0.3.9", false, false),
            ("0.4.0", false, true),
            ("0.4.1", true, true),
        ] {
            assert_eq!(build(false).is_older_than(version), than_release, "{version}");
            assert_eq!(build(true).is_older_than(version), than_trial, "{version}");
        }
        assert_eq!(build(false).to_string(), "0.4.0");
        assert_eq!(build(true).to_string(), "0.4.0 (проба)");
    }

    #[test]
    fn latest_json_is_read_with_care() {
        let address = reqwest::Url::parse("https://a.b/downloads/mixpilot-studio/latest.json").unwrap();
        let sum = "AB".repeat(32);
        let read = |raw: Value| read_latest(raw.to_string().as_bytes(), &address);
        let good = read(json!({
            "version": "0.2.0", "url": "MixPilot-Studio-Setup-0.2.0.exe", "sha256": sum, "size": 10,
            "notes": " - Вход через MChat ", "page": "./",
        }))
        .unwrap();
        assert_eq!(
            good.url.as_str(),
            "https://a.b/downloads/mixpilot-studio/MixPilot-Studio-Setup-0.2.0.exe"
        );
        assert_eq!(good.sha256, "ab".repeat(32));
        assert_eq!(good.notes, "- Вход через MChat");
        assert_eq!(
            good.page.as_deref(),
            Some("https://a.b/downloads/mixpilot-studio/")
        );
        assert_eq!(good.size, 10);
        let bad = |raw: Value, why: &str| assert!(read(raw.clone()).unwrap_err().contains(why), "{raw}");
        bad(json!([]), "версии");
        bad(json!({ "version": "0.2.0" }), "адреса");
        bad(json!({ "version": "0.2.0", "url": "a.exe" }), "суммы");
        bad(
            json!({ "version": "0.2.0", "url": "file:///c:/a.exe", "sha256": sum }),
            "адреса",
        );
        bad(
            json!({ "version": "0.2.0", "url": "http://a.b/a.exe", "sha256": sum }),
            "незащищённому",
        );
        assert_eq!(
            read_latest(b"<html>", &address).unwrap_err(),
            "в latest.json не JSON"
        );
        assert!(setup_line(Path::new("C:\\Папка с пробелом\\install.log"))
            .ends_with("/LOG=\"C:\\Папка с пробелом\\install.log\""));
    }

    /// Папка с программой `Studio.app` и подставные команды системы: образ — просто папка, а «открыть
    /// программу» и «убрать образ» — строки в файле `opened`.
    #[cfg(unix)]
    fn mac(name: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("mixpilot-update-mac-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (place, version) in [("Программы", "0.2.0"), ("образ", "0.3.0")] {
            let program = dir.join(place).join("Studio.app/Contents/MacOS");
            std::fs::create_dir_all(&program).unwrap();
            std::fs::write(program.join("Studio"), version).unwrap();
        }
        let tools = dir.join("tools");
        std::fs::create_dir_all(&tools).unwrap();
        for (tool, script) in [
            // hdiutil attach <образ> -mountpoint <папка> … и hdiutil detach <папка> …
            (
                "hdiutil",
                "if [ \"$1\" = detach ]; then echo detach >> \"$OPENED\"; else cp -R \"$2\"/. \"$4\"/; fi",
            ),
            ("ditto", "cp -R \"$1\" \"$2\""),
            // первая просьба открыть программу не проходит: macOS ещё не поняла, что прежняя закрылась
            (
                "open",
                "echo \"$*\" >> \"$OPENED\"; [ -e \"$OPENED.once\" ] || { : > \"$OPENED.once\"; exit 1; }",
            ),
            // папка образа не настоящий диск: после «извлечения» она не пустая
            ("rmdir", "rm -rf \"$1\""),
        ] {
            let tool = tools.join(tool);
            std::fs::write(&tool, format!("#!/bin/sh\n{script}\n")).unwrap();
            std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        dir
    }

    /// Прогнать скрипт замены из программы со своей папкой данных `data`; `true` — он кончился удачей.
    #[cfg(unix)]
    fn swapped(dir: &Path, image: &str, pid: u32, data: Option<&str>) -> bool {
        let app = dir.join("Программы/Studio.app");
        let mut swap = mac::swap(&dir.join(image), &app, pid, &dir.join("install.log")).unwrap();
        swap.env("PATH", format!("{}:/usr/bin:/bin", dir.join("tools").display()))
            .env("TMPDIR", dir)
            .env("OPENED", dir.join("opened"));
        match data {
            Some(data) => swap.env("MIXPILOT_STUDIO_DATA", data),
            None => swap.env_remove("MIXPILOT_STUDIO_DATA"),
        };
        swap.status().unwrap().success()
    }

    #[cfg(unix)]
    fn installed(dir: &Path) -> String {
        std::fs::read_to_string(dir.join("Программы/Studio.app/Contents/MacOS/Studio")).unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn a_mac_program_is_replaced_after_it_closes() {
        let dir = mac("swap");
        // программа ещё открыта: скрипт ждёт её конца
        let mut program = std::process::Command::new("sleep").arg("1").spawn().unwrap();
        let pid = program.id();
        let waiting = std::thread::spawn(move || program.wait().unwrap());
        assert!(swapped(&dir, "образ", pid, None));
        waiting.join().unwrap();
        assert_eq!(installed(&dir), "0.3.0");
        // своя папка данных достаётся и новой версии
        assert!(swapped(&dir, "образ", u32::MAX >> 1, Some("/проба/мои данные")));
        let app = dir.join("Программы/Studio.app").display().to_string();
        let opened = std::fs::read_to_string(dir.join("opened")).unwrap();
        // образ убирают, когда программа уже открыта: macOS, бывает, держит его секунд десять
        assert_eq!(
            opened.lines().collect::<Vec<_>>(),
            [
                app.as_str(),
                app.as_str(),
                "detach",
                format!("--env MIXPILOT_STUDIO_DATA=/проба/мои данные {app}").as_str(),
                "detach",
            ]
        );
        assert_eq!(files::names(&dir.join("Программы")), ["Studio.app"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_broken_image_leaves_the_old_program_and_opens_it() {
        let dir = mac("broken");
        std::fs::create_dir_all(dir.join("пусто")).unwrap();
        for image in ["нет такого образа", "пусто"] {
            assert!(!swapped(&dir, image, u32::MAX >> 1, None), "{image}");
            assert_eq!(installed(&dir), "0.2.0", "{image}");
        }
        let opened = std::fs::read_to_string(dir.join("opened")).unwrap();
        let app = dir.join("Программы/Studio.app").display().to_string();
        // прежняя версия открыта снова: в первый раз со второй попытки, во второй — и образ убран
        assert_eq!(
            opened.lines().collect::<Vec<_>>(),
            [app.as_str(), app.as_str(), app.as_str(), "detach"]
        );
        assert_eq!(files::names(&dir.join("Программы")), ["Studio.app"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_mac_program_must_stand_where_it_can_be_replaced() {
        let dir = mac("place");
        let app = dir.join("Программы/Studio.app");
        assert_eq!(mac::bundle(&app.join("Contents/MacOS/Studio")).unwrap(), app);
        let refused = |exe: &str| mac::bundle(Path::new(exe)).unwrap_err();
        assert!(refused("/work/target/release/mixpilot-editor").contains(".app"));
        assert!(
            refused("/private/var/folders/x/AppTranslocation/1/d/Studio.app/Contents/MacOS/Studio")
                .contains("«Программы»")
        );
        assert!(refused("/нет такой папки/Studio.app/Contents/MacOS/Studio").contains("нельзя записать"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
