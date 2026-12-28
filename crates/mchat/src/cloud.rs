//! Всё вместе: вход, очередь, журнал, обновление, записи и обращения одной программы.
//!
//! [`Cloud`] держит свои потоки и живёт столько же, сколько программа. Окно в них не заходит: оно
//! спрашивает состояние (быстрые копии) и отдаёт команды, которые возвращаются сразу. Состояние
//! сменилось — [`Cloud`] будит окно.

use crate::account::{Current, Known, Store};
use crate::api::{self, Api, Request};
use crate::ask::{self, Answer};
use crate::courses::{self, CatalogLesson, Course, Credited};
use crate::ears::{self, Ears, EarsSync};
use crate::issue::{Attached, Issues, Report, Sent};
use crate::journal::Journal;
use crate::log::Log;
use crate::media::{Media, MediaSync};
use crate::outbox::{Item, Outbox, Outcome, Queue, Status};
use crate::scrub::{Folder, Keep, Scrubber};
use crate::signin::{Link, SignIn, Verify};
use crate::update::{self, Build, Update, Updater};
use crate::upload::{Sending, Upload};
use crate::{agent, files, install, lock, media, outbox, signin, system, Event, Wake};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::runtime::{Handle, Runtime};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};
use tokio::sync::Notify;

/// Каталог не принят — попробовать ещё раз не раньше.
const CATALOG_HOLD_MS: i64 = 600_000;
/// Потоков на всю связь: она почти всё время ждёт.
const THREADS: usize = 2;

/// Сроки: в проверках они короче.
#[derive(Debug, Clone)]
pub struct Timing {
    pub outbox: outbox::Timing,
    pub sign_in: signin::Timing,
    pub media: media::Timing,
    /// Первая отправка журнала: пусть программа сначала откроется.
    pub journal_first: Duration,
    pub journal_every: Duration,
    /// Сколько просьба отправить журнал поскорее ждёт соседних событий.
    pub journal_soon: Duration,
    /// Сколько самое меньшее проходит между отправками: сайт берёт не больше 60 пачек за 10 минут.
    pub journal_rest: Duration,
    /// Как часто журнал отмечает, что программа жива.
    pub beat: Duration,
    /// Сколько при выходе ждать, пока уйдёт последнее.
    pub flush: Duration,
}

impl Default for Timing {
    fn default() -> Timing {
        Timing {
            outbox: outbox::Timing::default(),
            sign_in: signin::Timing::default(),
            media: media::Timing::default(),
            journal_first: Duration::from_secs(30),
            journal_every: Duration::from_secs(300),
            journal_soon: Duration::from_secs(3),
            journal_rest: Duration::from_secs(20),
            beat: Duration::from_secs(60),
            flush: Duration::from_secs(3),
        }
    }
}

/// С чем запускать.
#[derive(Debug, Clone)]
pub struct Config {
    /// Папка данных программы.
    pub data: PathBuf,
    pub build: Build,
    /// Адрес MChat. `None` — без него.
    pub site: Option<String>,
    /// Адрес `latest.json`.
    pub updates: Option<String>,
    /// Адрес хранилища записей.
    pub storage: Option<String>,
    /// Своя папка записей.
    pub recordings: PathBuf,
    /// Где записи уже могут лежать: их читаем, но туда не пишем.
    pub recordings_also: Vec<PathBuf>,
    /// Из чего собирается слух: обычно [`ears::parts`].
    pub ears: Vec<ears::Part>,
    /// Папка с отчётами учеников.
    pub students: PathBuf,
    /// Ещё известные папки: программы, уроков. Для журнала они — метки.
    pub folders: Vec<Folder>,
    /// Галочка установщика об отправке журнала.
    pub send_journal: Option<bool>,
    pub timing: Timing,
}

/// Что известно от сайта.
#[derive(Default)]
struct Heard {
    /// Курсы каждого человека.
    courses: HashMap<String, Vec<Course>>,
    /// Кому раздел «Обучение» закрыт.
    closed: HashSet<String>,
    /// Итог урока → что он закрыл в курсах.
    credited: HashMap<String, Credited>,
    catalog: Vec<CatalogLesson>,
    catalog_sent: bool,
    catalog_after: i64,
}

struct Inner {
    data: PathBuf,
    api: Arc<Api>,
    log: Arc<Log>,
    journal: Arc<Journal>,
    store: Arc<Mutex<Store>>,
    sign_in: Arc<SignIn>,
    outbox: Arc<Outbox>,
    upload: Upload,
    updater: Arc<Updater>,
    media: Arc<MediaSync>,
    ears: Arc<EarsSync>,
    issues: Issues,
    heard: Mutex<Heard>,
    /// Журнал просят отправить, не дожидаясь очередного раза.
    soon: Notify,
    timing: Timing,
    closing: AtomicBool,
    wake: Wake,
}

pub struct Cloud {
    inner: Arc<Inner>,
    /// Есть, пока программа не закрывается.
    runtime: Option<Runtime>,
}

/// Имя этого компьютера для списка устройств в MChat.
fn device_name() -> String {
    match system::computer_name() {
        name if name.trim().is_empty() => "MixPilot Studio".into(),
        name => format!("{} — MixPilot Studio", name.trim()),
    }
}

impl Cloud {
    /// Запустить. Ошибка — папка данных недоступна.
    pub fn start(config: Config, wake: Wake) -> Result<Cloud, String> {
        let install_id = install::ensure(&config.data)
            .map_err(|e| format!("не записывается папка данных {}: {e}", config.data.display()))?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(THREADS)
            .thread_name("mchat")
            .enable_all()
            .build()
            .map_err(|e| format!("не запускаются потоки связи: {e}"))?;
        let logs = config.data.join("logs");
        let log = Arc::new(Log::new(&logs));
        let os = system::os_label();
        let user = system::user_name();
        let computer = system::computer_name();
        let updates = config.data.join("update");

        let mut folders = config.folders.clone();
        folders.push(Folder::new(&config.students, "<ученики>", Keep::Students));
        folders.push(Folder::new(&config.recordings, "<материалы>", Keep::Extension));
        folders.push(Folder::new(&config.data, "<данные>", Keep::Inside));
        folders.push(Folder::new(&std::env::temp_dir(), "<temp>", Keep::Extension));
        if let Some(home) = system::home() {
            folders.push(Folder::new(&home, "<дом>", Keep::Extension));
        }
        let scrubber = Scrubber::new(&folders, user.as_deref(), Some(&computer));
        let version = &config.build.version;
        let journal = Arc::new(Journal::open(logs.join("events"), version, scrubber));

        let client = api::client();
        let api = Arc::new(Api::new(
            client.clone(),
            config.site.clone(),
            &install_id,
            version,
        ));
        let mut store = Store::open(&config.data, log.clone());
        store.begin();
        let store = Arc::new(Mutex::new(store));
        let (events, heard) = unbounded_channel();
        let sign_in = SignIn::new(
            api.clone(),
            store.clone(),
            log.clone(),
            &device_name(),
            config.timing.sign_in,
            wake.clone(),
            events.clone(),
        );
        let outbox = Outbox::new(
            config.data.join("outbox"),
            &[config.data.clone(), config.students.clone()],
            api.clone(),
            store.clone(),
            log.clone(),
            config.timing.outbox.clone(),
            wake.clone(),
            events,
        );
        let upload = Upload::new(
            &journal,
            config.data.join("journal-send.json"),
            config.send_journal,
            api.clone(),
            log.clone(),
            os.clone(),
            wake.clone(),
        );
        let updater = Updater::new(
            client.clone(),
            config.updates.as_deref(),
            config.build.clone(),
            updates.clone(),
            log.clone(),
            journal.clone(),
            wake.clone(),
        );
        let ears = EarsSync::new(
            client.clone(),
            &config.data,
            config.ears.clone(),
            log.clone(),
            journal.clone(),
            config.timing.media.clone(),
            wake.clone(),
        );
        let media = MediaSync::new(
            client,
            config.storage.as_deref(),
            config.recordings.clone(),
            config.recordings_also.clone(),
            log.clone(),
            journal.clone(),
            config.timing.media.clone(),
            wake.clone(),
        );
        let issues = Issues::new(
            &config.data,
            journal.dir(),
            &logs,
            &updates,
            &install_id,
            version,
            &os,
        );
        let inner = Arc::new(Inner {
            data: config.data,
            api,
            log,
            journal,
            store,
            sign_in,
            outbox,
            upload,
            updater,
            media,
            ears,
            issues,
            heard: Mutex::new(Heard::default()),
            soon: Notify::new(),
            timing: config.timing,
            closing: AtomicBool::new(false),
            wake,
        });
        inner.started(&install_id, &os);
        let cloud = Cloud {
            inner,
            runtime: Some(runtime),
        };
        cloud.spawn(|inner| inner.outbox.clone().run());
        cloud.spawn(|inner| inner.listen(heard));
        cloud.spawn(Inner::live);
        cloud.spawn(Inner::send_journal);
        cloud.spawn(Inner::watch_updates);
        cloud.spawn(|inner| async move {
            inner.media.check().await;
            inner.issues.prune(inner.outbox.dir());
        });
        cloud.spawn(|inner| async move { inner.meet().await });
        Ok(cloud)
    }

    fn spawn<F>(&self, work: impl FnOnce(Arc<Inner>) -> F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        if let Some(runtime) = &self.runtime {
            runtime.spawn(work(self.inner.clone()));
        }
    }

    // --- человек ---------------------------------------------------------------------------

    /// Кто входил на этом компьютере, недавние первыми.
    pub fn known(&self) -> Vec<Known> {
        lock(&self.inner.store).known()
    }

    /// Кто выбран.
    pub fn current(&self) -> Option<Current> {
        lock(&self.inner.store).current()
    }

    /// Что показывает экран входа по коду.
    pub fn link(&self) -> Link {
        self.inner.sign_in.link()
    }

    /// «Войти через MChat»: получить код и ждать подтверждения.
    pub fn sign_in(&self) {
        self.spawn(|inner| async move { inner.link_up().await });
    }

    pub fn cancel_sign_in(&self) {
        self.inner.sign_in.cancel();
    }

    /// Убрать с экрана сообщение прошлой попытки.
    pub fn clear_link(&self) {
        self.inner.sign_in.clear();
    }

    /// Выбрать человека из списка. `false` — ему нужно войти заново.
    pub fn select(&self, user_id: &str) -> bool {
        let chosen = lock(&self.inner.store).select(user_id);
        if chosen {
            self.inner.person_changed();
            self.spawn(|inner| async move { inner.meet().await });
        }
        chosen
    }

    /// «Сменить»: снова экран входа.
    pub fn sign_out(&self) {
        lock(&self.inner.store).sign_out();
        self.inner.person_changed();
    }

    /// Убрать человека с этого компьютера и отключить компьютер от его аккаунта.
    pub fn forget(&self, user_id: &str) {
        let user_id = user_id.to_string();
        self.spawn(|inner| async move {
            inner.sign_in.forget(&user_id).await;
            inner.person_changed();
        });
    }

    /// Раздел «Обучение» выбранному человеку закрыт: заниматься можно, но сайт не примет итоги.
    pub fn section_closed(&self) -> bool {
        let Some(current) = self.current() else {
            return false;
        };
        lock(&self.inner.heard).closed.contains(&current.user_id)
    }

    /// Курсы выбранного человека. `None` — сайт ещё не сказал.
    pub fn courses(&self) -> Option<Vec<Course>> {
        let current = self.current()?;
        lock(&self.inner.heard).courses.get(&current.user_id).cloned()
    }

    /// Спросить сайт о курсах, если давно не спрашивали.
    pub fn refresh(&self) {
        self.spawn(|inner| async move { inner.meet().await });
    }

    /// Уроки этой программы — для каталога на сайте.
    pub fn set_catalog(&self, lessons: Vec<CatalogLesson>) {
        lock(&self.inner.heard).catalog = lessons;
    }

    // --- очередь ---------------------------------------------------------------------------

    pub fn queue(&self) -> Queue {
        self.inner.outbox.queue()
    }

    /// Урок положил итог в папку очереди: заглянуть туда сейчас.
    pub fn kick(&self) {
        self.inner.outbox.kick();
    }

    /// Человек просит отправить сейчас.
    pub fn send_now(&self) {
        self.inner.outbox.retry_now();
    }

    /// Что стало с элементом очереди.
    pub fn delivery(&self, id: &str) -> Option<Status> {
        outbox::status(self.inner.outbox.dir(), id)
    }

    /// Что закрыл в курсах итог урока с этим номером.
    pub fn credited(&self, id: &str) -> Option<Credited> {
        lock(&self.inner.heard).credited.get(id).copied()
    }

    // --- журнал и обращения ------------------------------------------------------------------

    /// Журнал: по нему пишет и окно, и обработчик падений.
    pub fn journal(&self) -> Arc<Journal> {
        self.inner.journal.clone()
    }

    pub fn log(&self) -> Arc<Log> {
        self.inner.log.clone()
    }

    /// Записано то, что человек сразу пойдёт смотреть в MChat: отправить журнал через несколько
    /// секунд, а не в очередные пять минут.
    pub fn journal_soon(&self) {
        self.inner.soon.notify_one();
    }

    pub fn sending(&self) -> Sending {
        self.inner.upload.view()
    }

    pub fn set_sending(&self, on: bool) {
        self.inner.upload.set_on(on);
    }

    pub fn notice_seen(&self) {
        self.inner.upload.notice_seen();
    }

    /// Что можно приложить к обращению.
    pub fn issue_parts(&self) -> Vec<Attached> {
        self.inner.issues.parts()
    }

    /// Отправить обращение. `about` — что знает о себе окно: проект, звук, урок; без личного.
    pub fn report(&self, report: &Report, about: Map<String, Value>) -> Result<String, String> {
        let mut context = self.inner.about();
        context.extend(about);
        let id = self
            .inner
            .issues
            .create(report, context, |item| self.inner.outbox.enqueue(item))?;
        self.inner.log.say(&format!("обращение {}: в очереди", &id[..8]));
        self.send_now();
        Ok(id)
    }

    /// Где обращение сейчас.
    pub fn issue_sent(&self, id: &str) -> Sent {
        self.inner.issues.sent(self.inner.outbox.dir(), id)
    }

    /// Сохранить обращение папкой на рабочий стол (или в другую папку).
    pub fn save_issue(&self, id: &str, target: &Path) -> Result<PathBuf, String> {
        self.inner.issues.save(id, target)
    }

    // --- обновление --------------------------------------------------------------------------

    pub fn update(&self) -> Update {
        self.inner.updater.view()
    }

    pub fn check_updates(&self) {
        // кнопка меняется сразу, а не когда до проверки дойдёт фоновый поток
        if let Some(address) = self.inner.updater.start_check(true) {
            self.spawn(|inner| async move { inner.updater.finish_check(&address).await });
        }
    }

    /// Человек увидел, что программа обновилась.
    pub fn update_seen(&self) {
        self.inner.updater.forget_installed();
    }

    pub fn download_update(&self) {
        self.inner.updater.forget_error();
        self.spawn(|inner| async move { inner.updater.download().await });
    }

    /// Запустить скачанный установщик. Удалось — программу нужно сразу закрыть. `launch` запускает
    /// файл установщика и говорит ему, куда писать свой лог; обычно это [`crate::update::launch`].
    pub fn install_update(&self, launch: impl Fn(&Path, &Path) -> std::io::Result<()>) -> Result<(), String> {
        self.inner.updater.install(launch)
    }

    // --- записи ------------------------------------------------------------------------------

    pub fn media(&self) -> Media {
        self.inner.media.view()
    }

    pub fn check_media(&self) {
        self.spawn(|inner| async move { inner.media.check().await });
    }

    /// Скачать записи: названные или все.
    pub fn download_media(&self, wanted: Option<Vec<String>>) {
        self.spawn(|inner| async move { inner.media.start(wanted.as_deref()) });
    }

    pub fn stop_media(&self) {
        self.inner.media.stop();
    }

    // --- чат с ИИ и слух ---------------------------------------------------------------------

    /// Открыт ли выбранному человеку чат с ИИ, который нарезает записи.
    pub fn chat_open(&self) -> bool {
        self.inner.chat()
    }

    /// Можно ли записать в журнал, что выбранный человек пишет в этом чате: это решает сайт.
    pub fn words_kept(&self) -> bool {
        lock(&self.inner.store).words()
    }

    /// Чем говорить с ИИ: разговор, флаг «Стоп» и кому отдавать события. Зовут из своего потока: ответ
    /// ждут в нём же, события приходят туда же. Ошибка — слова для человека.
    pub fn agent(&self) -> impl Fn(&Value, &Arc<AtomicBool>, &mut dyn FnMut(Value)) -> Result<(), String> {
        let inner = self.inner.clone();
        let handle: Option<Handle> = self.runtime.as_ref().map(|runtime| runtime.handle().clone());
        move |record, stop, on| {
            let closing = inner.closing.load(Ordering::SeqCst);
            let Some(handle) = handle.as_ref().filter(|_| !closing) else {
                return Err(agent::SAYS_NO_ANSWER.into());
            };
            enum Said {
                Event(Value),
                Over(Result<(), String>),
            }
            let (say, said) = std::sync::mpsc::channel();
            let (inner, record, stop) = (inner.clone(), record.clone(), stop.clone());
            handle.spawn(async move {
                let token = inner.token();
                let mut event = |event| {
                    let _ = say.send(Said::Event(event));
                };
                let over = agent::step(&inner.api, token, &record, &stop, &inner.log, &mut event).await;
                let _ = say.send(Said::Over(over));
            });
            loop {
                match said.recv() {
                    Ok(Said::Event(event)) => on(event),
                    Ok(Said::Over(over)) => return over,
                    // программа закрывается посреди ответа
                    Err(_) => return Err(agent::SAYS_NO_ANSWER.into()),
                }
            }
        }
    }

    /// Слух: скачан ли он и как идёт скачивание.
    pub fn ears(&self) -> Ears {
        self.inner.ears.view()
    }

    /// Папка с файлами слуха: её называют программе, которая слушает.
    pub fn ears_dir(&self) -> PathBuf {
        self.inner.ears.dir().to_path_buf()
    }

    pub fn download_ears(&self) {
        self.spawn(|inner| async move { inner.ears.start() });
    }

    pub fn stop_ears(&self) {
        self.inner.ears.stop();
    }

    // --- вопрос ИИ ---------------------------------------------------------------------------

    /// Чем спрашивать ИИ из урока. Зовут из своего потока: ответ ждут в нём же.
    pub fn asker(&self) -> impl Fn(&Value) -> Answer + Send + Sync + 'static {
        let inner = self.inner.clone();
        let handle: Option<Handle> = self.runtime.as_ref().map(|runtime| runtime.handle().clone());
        move |question: &Value| {
            let closing = inner.closing.load(Ordering::SeqCst);
            let Some(handle) = handle.as_ref().filter(|_| !closing) else {
                return Answer::Failed(ask::SAYS_NO_ANSWER.into());
            };
            let (answer, answered) = std::sync::mpsc::channel();
            let (inner, question) = (inner.clone(), question.clone());
            handle.spawn(async move {
                let token = inner.token();
                let _ = answer.send(ask::ask(&inner.api, token, &question, &inner.log).await);
            });
            // программа закрывается посреди вопроса — ответа не будет
            answered
                .recv()
                .unwrap_or_else(|_| Answer::Failed(ask::SAYS_NO_ANSWER.into()))
        }
    }

    // --- выход -------------------------------------------------------------------------------

    /// Программа закрывается: записать это и дать последнему уйти, но не дольше нескольких секунд.
    pub fn close(mut self, why: &str) {
        self.inner.closing.store(true, Ordering::SeqCst);
        self.inner.sign_in.cancel();
        self.inner.media.stop();
        self.inner.ears.stop();
        self.inner.log.say(&format!("программа закрывается ({why})"));
        self.inner.journal.close(why);
        if let Some(runtime) = self.runtime.take() {
            runtime.block_on(async {
                let _ = tokio::time::timeout(self.inner.timing.flush, self.inner.flush()).await;
            });
            runtime.shutdown_background();
        }
    }
}

impl Drop for Cloud {
    fn drop(&mut self) {
        // не ждать тех, кто ещё разговаривает с сайтом
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

impl Inner {
    fn started(&self, install_id: &str, os: &str) {
        self.log.say(&format!(
            "MixPilot Studio {} · {os} · установка {install_id}",
            self.api.version()
        ));
        self.person_changed();
        let (release, version) = system::os_release();
        self.journal.event(
            "app.start",
            json!({
                "install": install_id,
                "mode": "editor",
                "os": {
                    "platform": std::env::consts::OS,
                    "version": version,
                    "release": release,
                    "arch": std::env::consts::ARCH,
                },
                "memMb": system::memory_mb(),
                "cpus": system::cores(),
                "cpu": system::processor(),
                "on": {
                    "mchat": self.api.site().is_some(),
                    "updates": self.updater.view().enabled,
                    "media": self.media.view().enabled,
                },
            }),
        );
    }

    fn token(&self) -> Option<String> {
        let store = lock(&self.store);
        let current = store.current()?;
        store.token(&current.user_id)
    }

    fn chat(&self) -> bool {
        lock(&self.store).chat()
    }

    /// Человек вошёл, выбран или ушёл: журнал узнаёт его номер и прячет имена.
    fn person_changed(&self) {
        let (known, current) = {
            let store = lock(&self.store);
            (store.known(), store.current())
        };
        for known in &known {
            let profile = &known.profile;
            self.journal.hide(&profile.display_name);
            self.journal.hide(&profile.folder);
            if let Some(username) = &profile.username {
                self.journal.hide(username);
            }
        }
        self.journal
            .set_user(current.as_ref().map(|current| current.user_id.as_str()));
        // чьи-то итоги могли ждать именно его входа
        if current.is_some() {
            self.outbox.retry_now();
        }
        (self.wake)();
    }

    /// Вход по коду от начала до конца.
    async fn link_up(self: Arc<Self>) {
        let before = lock(&self.store).current().map(|current| current.user_id);
        self.sign_in.clone().start().await;
        let why = match self.sign_in.link() {
            Link::Denied => "denied",
            Link::Expired => "expired",
            Link::Closed => "closed",
            Link::Failed(_) => "failed",
            Link::Idle | Link::Starting | Link::Waiting { .. } => "",
        };
        if !why.is_empty() {
            self.journal.event("signin.failed", json!({ "why": why }));
        }
        let now = lock(&self.store).current();
        if let Some(now) = now.filter(|now| now.fresh || before.as_deref() != Some(&now.user_id)) {
            self.person_changed();
            self.verify(&now.user_id).await;
        }
    }

    async fn verify(&self, user_id: &str) {
        let outcome = self.sign_in.verify(user_id).await;
        self.verified(user_id, outcome);
    }

    fn verified(&self, user_id: &str, outcome: Verify) {
        let changed = {
            let mut heard = lock(&self.heard);
            match outcome {
                Verify::Closed => heard.closed.insert(user_id.to_string()),
                Verify::Good => heard.closed.remove(user_id),
                Verify::Revoked | Verify::Unknown => false,
            }
        };
        if outcome == Verify::Revoked {
            self.person_changed();
        } else if changed {
            (self.wake)();
        }
    }

    /// Проверить выбранного человека, если давно не проверяли: заодно обновятся его курсы.
    async fn meet(&self) {
        let current = lock(&self.store).current();
        if let Some(current) = current {
            if let Some(outcome) = self.sign_in.verify_if_stale(&current.user_id).await {
                self.verified(&current.user_id, outcome);
            }
        }
    }

    /// События частей программы.
    async fn listen(self: Arc<Self>, mut events: UnboundedReceiver<Event>) {
        while let Some(event) = events.recv().await {
            match event {
                Event::Me { user_id, data } => self.clone().heard_of(user_id, &data),
                Event::Settled { item, outcome } => self.settled(&item, &outcome).await,
                Event::Refused { user_id } => self.verify(&user_id).await,
            }
        }
    }

    /// Сайт рассказал о человеке.
    fn heard_of(self: Arc<Self>, user_id: String, data: &Value) {
        // старый сайт про чат не говорит: тогда всё остаётся как было
        let says = |key: &str| data.get(key).and_then(Value::as_bool);
        if let Some(open) = says("agent") {
            // без прямого разрешения слова человека в журнал не идут
            let words = open && says("agentWords").unwrap_or(false);
            lock(&self.store).set_chat(&user_id, open, words);
        }
        let catalog = {
            let mut heard = lock(&self.heard);
            if let Some(list) = courses::parse(data.get("courses")) {
                heard.courses.insert(user_id.clone(), list);
            }
            let wanted = courses::catalog_wanted(data)
                && !heard.catalog_sent
                && !heard.catalog.is_empty()
                && files::now_ms() >= heard.catalog_after;
            if wanted {
                heard.catalog_after = files::now_ms() + CATALOG_HOLD_MS;
            }
            wanted.then(|| heard.catalog.clone())
        };
        (self.wake)();
        if let Some(lessons) = catalog {
            tokio::spawn(async move { self.send_catalog(&user_id, &lessons).await });
        }
    }

    async fn send_catalog(&self, user_id: &str, lessons: &[CatalogLesson]) {
        let Some(token) = lock(&self.store).token(user_id) else {
            return;
        };
        let body = courses::catalog(lessons, self.api.version());
        let reply = self
            .api
            .send(Request::put("catalog").token(Some(token)).json(body))
            .await;
        if reply.ok() {
            lock(&self.heard).catalog_sent = true;
            self.log
                .say(&format!("каталог уроков отправлен: {}", lessons.len()));
        } else {
            self.log
                .say(&format!("каталог уроков не принят: {}", reply.error));
        }
    }

    /// Элемент очереди доставлен или отвергнут.
    async fn settled(&self, item: &Item, outcome: &Outcome) {
        if !outcome.sent {
            self.journal.event(
                "outbox.rejected",
                json!({ "kind": item.kind, "status": outcome.status, "message": outcome.error }),
            );
        } else if item.kind == "result" {
            if let Some(credited) = courses::credited(&outcome.response) {
                lock(&self.heard).credited.insert(item.id.clone(), credited);
            }
            // задания на экране должны узнать о зачёте
            let current = lock(&self.store).current().map(|current| current.user_id);
            if item.user_id.is_some() && current == item.user_id {
                self.verify(&current.unwrap_or_default()).await;
            }
        }
        (self.wake)();
    }

    async fn live(self: Arc<Self>) {
        loop {
            tokio::time::sleep(self.timing.beat).await;
            self.journal.beat();
        }
    }

    async fn send_journal(self: Arc<Self>) {
        tokio::time::sleep(self.timing.journal_first).await;
        loop {
            // очередь уже знает, что связи нет: журнал тоже подождёт
            if !self.outbox.paused() {
                self.upload.pass().await;
            }
            let sent = Instant::now();
            let every = tokio::time::sleep(outbox::jitter(self.timing.journal_every));
            tokio::select! {
                () = every => {}
                () = self.soon.notified() => {
                    let rest = self.timing.journal_rest.saturating_sub(sent.elapsed());
                    tokio::time::sleep(rest.max(self.timing.journal_soon)).await;
                }
            }
        }
    }

    async fn watch_updates(self: Arc<Self>) {
        loop {
            self.updater.check(false).await;
            tokio::time::sleep(update::CHECK_EVERY).await;
        }
    }

    /// Дать уйти тому, что готово.
    async fn flush(&self) {
        self.outbox.kick();
        let empty = async {
            loop {
                let left = files::names(self.outbox.dir())
                    .iter()
                    .filter(|name| name.ends_with(".json"))
                    .count();
                let queue = self.outbox.queue();
                if left <= queue.waiting || self.outbox.paused() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        let journal = async {
            if !self.outbox.paused() {
                self.upload.pass().await;
            }
        };
        tokio::join!(empty, journal);
    }

    /// Сведения о программе для обращения: числа и слова из списка, ничего личного.
    fn about(&self) -> Map<String, Value> {
        let (known, current) = {
            let store = lock(&self.store);
            (store.known(), store.current())
        };
        let link = match self.sign_in.link() {
            Link::Idle => "idle",
            Link::Starting => "starting",
            Link::Waiting { .. } => "waiting",
            Link::Denied => "denied",
            Link::Expired => "expired",
            Link::Closed => "closed",
            Link::Failed(_) => "failed",
        };
        let free = system::free_space(&self.data);
        let (queue, update, media, ears, sending) = (
            self.outbox.queue(),
            self.updater.view(),
            self.media.view(),
            self.ears.view(),
            self.upload.view(),
        );
        let missing = media.missing(None);
        let about = json!({
            "version": self.api.version(),
            "run": self.journal.run(),
            "memMb": system::memory_mb(),
            "cpus": system::cores(),
            "freeMb": free.map(|bytes| bytes / 1024 / 1024),
            "signIn": {
                "known": known.len(),
                "linked": known.iter().filter(|known| known.linked).count(),
                "chosen": current.is_some(),
                "link": link,
            },
            "outbox": {
                "pending": queue.pending,
                "waiting": queue.waiting,
                "offline": !queue.offline.is_empty(),
            },
            "journal": { "on": sending.on, "trouble": !sending.trouble.is_empty() },
            "update": {
                "latest": update.latest,
                "available": update.available,
                "failed": !update.error.is_empty(),
                "checked": update.check_error.is_empty(),
            },
            "media": {
                "known": media.known,
                "missingFiles": missing.files,
                "missingBytes": missing.bytes,
                "failed": !media.error.is_empty(),
            },
            "chat": { "open": self.chat(), "ears": ears.ready, "earsFailed": !ears.error.is_empty() },
        });
        match about {
            Value::Object(about) => about,
            _ => Map::new(),
        }
    }
}
