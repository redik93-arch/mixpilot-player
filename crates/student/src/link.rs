//! Связь окна с программой MixPilot: WebSocket для состояния, позиции и команд, HTTP для списков
//! и настроек — так же, как у страницы ученика в браузере.
//!
//! Окно не ждёт сеть ни в одном кадре: всё, что приходит от программы, складывается в очередь
//! событий, и окно разбирает её в начале кадра. Связь держит свой поток: пропала — через секунду
//! он подключается снова.

use crate::http::{self, Address};
use crate::model::{
    CheckItem, CheckResult, CoursesReply, IssueDraft, IssueState, LessonListItem, ServerMessage, Setting,
    Summary,
};
use crate::rf::song::{self, Loaded, SongAsk};
use mixpilot_rf::Pack;
use mixpilot_video::mp4::{self, Timeline};
use mixpilot_video::Source;
use serde_json::{json, Value};
use std::io;
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;
use tungstenite::{Message, WebSocket};

/// Через сколько подключаться снова, когда связи нет.
const RETRY: Duration = Duration::from_secs(1);
/// Как часто поток связи проверяет, нет ли команды от окна.
const POLL: Duration = Duration::from_millis(20);
/// Сколько окно, которое закрывают, ждёт, пока программа примет «окно закрыто».
const GOODBYE: Duration = Duration::from_secs(2);

/// Что окно просит у программы по HTTP. Ответ приходит событием.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// Список уроков.
    Lessons,
    /// Выбрать режим занятий; `None` — вернуться к выбору.
    Mode(Option<String>),
    /// Настройка с первого экрана: кто считает звук дома, чем стенд играет записи, в чём работать
    /// в курсе «Звукоредактор».
    Setting(Setting, String),
    /// Настройка со стартового экрана стенда. Ответ — состояние программы и `reaperOpen`:
    /// открыт ли REAPER, который не пустит свой плеер к звуковой карте пульта.
    Stand(StandCall),
    /// Текст теории урока.
    Theory { lesson: String, file: String },
    /// Кнопка входа через MChat.
    Account(AccountCall),
    /// Задания из курсов вошедшего ученика.
    Courses,
    /// Спросить сайт о заданиях из курсов заново.
    RefreshCourses,
    /// Журнал работы программы в MChat.
    Journal(JournalCall),
    /// Кнопки обновления, записей уроков, точки доступа, сохранения обращения.
    Call(Call),
    /// Что уйдёт вместе с обращением; `selfcheck` — обращение пишут с экрана самопроверки.
    IssueDraft { selfcheck: bool },
    /// Отправить обращение «Сообщить о проблеме».
    SendIssue(Issue),
    /// Что с отправленным обращением.
    IssueState(String),
    /// Самопроверка программы: ход и итог приходят событиями по мере проверки.
    SelfCheck,
    /// Задержка до программы: лучший из трёх запросов.
    Latency,
    /// Курс «Звукоредактор» в REAPER: кнопка урока, преподавателя или пробы стенда.
    Editor(EditorCall),
    /// Картинка урока по её адресу у программы: экскурсия шага.
    Image(String),
    /// Скачать звук по адресу у программы в файл, чтобы послушать: результат ученика или эталон.
    Clip { path: String, to: PathBuf },
    /// Площадки тренажёра «Радиосистемы» и запись, которую поют певцы.
    RfPack,
    /// Голоса и фон для звука тренажёра: ход приходит событиями, в конце — готовые дорожки.
    RfSong(SongAsk),
    /// Сводка закончившегося урока: уровни по метрам и пульт в конце урока.
    Summary,
}

/// Кнопки курса «Звукоредактор» в REAPER, как у страницы ученика (`EditorHome.tsx` и
/// `EditorLesson.tsx` программы MixPilot). Действия преподавателя несут PIN, если программа его
/// требует: сверяет его программа.
#[derive(Debug, Clone, PartialEq)]
pub enum EditorCall {
    /// «Проверить»: свежий снимок проекта, а если шаг смотрит на результат — рендер и измерение.
    Check,
    /// Следующая подсказка шага; кончились — теория.
    Hint,
    /// «Показать решение»: эталон преподавателя во вкладке REAPER рядом. `force` — преподаватель
    /// показывает его сразу, не дожидаясь неудач.
    Solution { force: bool, pin: Option<String> },
    /// Вернуться на вкладку своего проекта в REAPER.
    Back,
    /// «Дальше» (или конец урока). `force` — преподаватель пропускает шаг.
    Next { force: bool, pin: Option<String> },
    /// Ответы мини-теста шага (`step`) или теста после урока: номер варианта или `None`.
    Quiz {
        step: Option<String>,
        answers: Vec<Option<usize>>,
    },
    /// «Сохранить как эталон»: проект, открытый сейчас в REAPER, — эталон урока.
    Reference { lesson: String, pin: String },
    /// Проба стенда: инспектор записывает снимок прямо сейчас.
    Snapshot,
    /// Проба стенда: рендер открытого проекта и измерение двумя способами.
    Render,
}

/// Сколько ждать ответа на кнопку курса «Звукоредактор»: «Проверить», эталон и рендер-проба
/// рендерят проект в REAPER, а это минуты (программа сама ждёт рендер до трёх минут).
const EDITOR_WAIT: Duration = Duration::from_secs(200);

/// Сколько ждать звука, который скачивается послушать: запись урока бывает на десятки мегабайт.
const CLIP_WAIT: Duration = Duration::from_secs(60);

impl EditorCall {
    /// Куда и что отправить.
    fn post(&self) -> (&'static str, Value) {
        let pin = |pin: &Option<String>| pin.clone().map_or(Value::Null, Value::String);
        match self {
            EditorCall::Check => ("/api/editor/check", json!({})),
            EditorCall::Hint => ("/api/editor/hint", json!({})),
            EditorCall::Solution { force, pin: code } => (
                "/api/editor/solution",
                json!({ "force": force, "pin": pin(code) }),
            ),
            EditorCall::Back => ("/api/editor/back", json!({})),
            EditorCall::Next { force, pin: code } => {
                ("/api/editor/next", json!({ "force": force, "pin": pin(code) }))
            }
            EditorCall::Quiz { step, answers } => {
                let mut body = json!({ "answers": answers });
                if let Some(step) = step {
                    body["step"] = json!(step);
                }
                ("/api/editor/quiz", body)
            }
            EditorCall::Reference { lesson, pin } => {
                ("/api/editor/reference", json!({ "lessonId": lesson, "pin": pin }))
            }
            EditorCall::Snapshot => ("/api/inspector/cmd", json!({ "cmd": "snapshot" })),
            EditorCall::Render => ("/api/inspector/render", json!({ "bounds": "project" })),
        }
    }
}

/// Кнопки, на которые программа отвечает своим состоянием.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    /// Проверить, нет ли новой версии.
    CheckUpdate,
    /// Скачать и поставить новую версию.
    InstallUpdate,
    /// Сверить записи уроков на диске.
    CheckMedia,
    DownloadMedia,
    CancelMedia,
    /// Включить точку доступа Windows для планшета.
    HotspotStart,
    HotspotStop,
    /// «Починить раздачу адресов».
    HotspotRepair,
    /// «Подготовить компьютер» (`loopback` — с адаптером-заглушкой) или «Разрешить» в брандмауэре.
    HotspotPrepare {
        loopback: bool,
    },
    /// Сохранить обращение папкой на рабочий стол.
    SaveIssue(String),
    /// Открыть страницу ученика в браузере так же, как это делает MixPilot при запуске: окном без
    /// адресной строки. Курс «Звукоредактор» пока ведёт она, а стенд — когда ученик сам попросил.
    OpenPage,
}

/// Сколько ждать ответа на кнопки прямого подключения планшета. Программа отвечает на них, когда
/// Windows включила или выключила точку доступа (включение — до 150 с, выключение — до 40 с), а
/// «Подготовить компьютер» и «Починить раздачу адресов» сначала ждут ответа человека на «Разрешить?»
/// и своей настройки (до 240 с) и потом включают точку доступа заново.
const HOTSPOT_WAIT: Duration = Duration::from_secs(480);

impl Call {
    /// Сколько ждать ответа программы.
    fn wait(&self) -> Duration {
        match self {
            Call::HotspotStart | Call::HotspotStop | Call::HotspotRepair | Call::HotspotPrepare { .. } => {
                HOTSPOT_WAIT
            }
            _ => http::TIMEOUT,
        }
    }

    /// Куда и что отправить.
    fn post(&self) -> (String, Value) {
        let path = match self {
            Call::CheckUpdate => "/api/update/check",
            Call::InstallUpdate => "/api/update/install",
            Call::CheckMedia => "/api/media/check",
            Call::DownloadMedia => "/api/media/download",
            Call::CancelMedia => "/api/media/cancel",
            Call::HotspotStart => "/api/hotspot/start",
            Call::HotspotStop => "/api/hotspot/stop",
            Call::HotspotRepair => "/api/hotspot/repair",
            Call::HotspotPrepare { loopback } => {
                return ("/api/hotspot/prepare".into(), json!({ "loopback": loopback }));
            }
            Call::SaveIssue(id) => return (format!("/api/issue/{}/save", http::component(id)), json!({})),
            Call::OpenPage => "/api/window/page",
        };
        (path.into(), json!({}))
    }
}

/// Настройки стенда со стартового экрана стенда, как у страницы ученика: программа записывает
/// их в свой config.json и сразу переподключает пульт или плеер.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StandCall {
    /// Чем играть записи: `native` — свой плеер MixPilot, `reaper` — REAPER.
    Player(String),
    /// Адрес пульта Ui24R в сети.
    MixerHost(String),
}

impl StandCall {
    fn body(&self) -> Value {
        match self {
            StandCall::Player(player) => json!({ "standPlayer": player }),
            StandCall::MixerHost(host) => json!({ "mixerHost": host }),
        }
    }
}

/// Обращение «Сообщить о проблеме».
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Issue {
    /// Что случилось.
    pub text: String,
    /// Как связаться.
    pub contact: String,
    /// Приложить журнал работы.
    pub journal: bool,
    /// Приложить текстовый лог программы.
    pub log: bool,
    /// Итог самопроверки, если обращение пишут с её экрана.
    pub selfcheck: Option<Value>,
}

/// Ход самопроверки.
#[derive(Debug, Clone, PartialEq)]
pub enum CheckEvent {
    /// Сколько всего проверок.
    Total(u32),
    /// Что проверяется сейчас.
    Stage(String),
    /// Проверка готова.
    Item(CheckItem),
    /// Всё проверено.
    Done(CheckResult),
    /// Проверка не прошла до конца: почему.
    Failed(String),
}

/// Кнопки входа через MChat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountCall {
    /// «Войти через MChat»: получить код и ждать подтверждения на сайте.
    Link,
    /// Убрать код с экрана.
    Cancel,
    /// Выбрать себя из списка тех, кто уже входил на этом компьютере (без интернета).
    Select(String),
    /// «Сменить ученика»: никто не вошёл, список остаётся.
    SignOut,
    /// «Выйти и забыть на этом компьютере»: отключить компьютер на сайте и убрать из списка.
    Forget(String),
}

/// Журнал работы программы в MChat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JournalCall {
    /// Предупреждение об отправке прочитано.
    Seen,
    /// Отправлять журнал или нет.
    Send(bool),
    /// «Не отправлять» в предупреждении: выключить отправку, и предупреждение прочитано.
    Refuse,
}

/// Что пришло от программы.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Связь появилась (`true`) или пропала.
    Link(bool),
    Message(ServerMessage),
    Lessons(Result<Vec<LessonListItem>, String>),
    /// Режим или настройка звука сохранены (или нет, и почему).
    Saved(Result<(), String>),
    Theory(Result<String, String>),
    /// Задания из курсов MChat.
    Courses(Result<CoursesReply, String>),
    /// Программа ответила на кнопку: что она ответила (или почему не вышло).
    Done(Request, Result<Value, String>),
    /// Что уйдёт вместе с обращением.
    IssueDraft(Result<IssueDraft, String>),
    /// Что с отправленным обращением.
    IssueState(Result<IssueState, String>),
    /// Ход самопроверки.
    Check(CheckEvent),
    /// Задержка до программы, мс; `None` — программа не ответила.
    Latency(Option<f64>),
    /// Картинка урока: адрес и сама картинка (или почему её нет).
    Image(String, Result<Picture, String>),
    /// Звук скачан: адрес и файл (или почему не вышло).
    Clip(String, Result<PathBuf, String>),
    /// Площадки тренажёра «Радиосистемы» (или почему их нет).
    RfPack(Result<Pack, String>),
    /// Сводка закончившегося урока (или почему её нет).
    Summary(Result<Summary, String>),
    /// Голоса тренажёра грузятся: сколько дорожек готово из скольких.
    RfSongProgress(u32, u32),
    /// Голоса тренажёра готовы (что не загрузилось, поёт синтезатор).
    RfSong(Loaded),
}

/// Картинка, готовая к показу: ширина, высота и точки RGBA по строкам.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub size: [usize; 2],
    pub rgba: Vec<u8>,
}

impl Picture {
    /// Разобрать PNG (или JPEG) из ответа программы.
    pub fn decode(bytes: &[u8]) -> Result<Picture, String> {
        let image = image::load_from_memory(bytes).map_err(|e| format!("картинка не читается: {e}"))?;
        let rgba = image.to_rgba8();
        let size = [rgba.width() as usize, rgba.height() as usize];
        Ok(Picture {
            size,
            rgba: rgba.into_raw(),
        })
    }
}

/// Чем открывать видео урока: путь на сервере программы → кадры. Вызывается в потоке видео.
pub type VideoOpener = Arc<dyn Fn(&str) -> Result<Box<dyn Source>, String> + Send + Sync>;

/// Программа MixPilot, с которой говорит окно. В тестах её роль играет сам тест.
pub trait Server {
    /// Всё, что пришло с прошлого раза.
    fn events(&mut self) -> Vec<Event>;
    /// Команда по WebSocket. Связи нет — команда пропадает, как у страницы в браузере: нажатие,
    /// сделанное без связи, не должно сработать через минуту, когда связь вернётся.
    fn send(&mut self, command: Value);
    /// Запрос по HTTP.
    fn request(&mut self, request: Request);
    /// Адрес страницы программы для браузера.
    fn url(&self, path: &str) -> String;
    /// Чем открывать видео урока.
    fn video(&self) -> VideoOpener;
    /// Окно закрывают крестиком: сказать программе, что ученик ушёл, — она закончит урок и
    /// выйдет, если окно не вернётся за несколько секунд. Перезапуск окна выходом не считается:
    /// новое окно называет себя сразу.
    fn closing(&mut self);
}

/// Имя окна для программы, одно на запуск: «окно закрыто» программа принимает только от окна,
/// которое назвалось ей по WebSocket, — так чужая страница не закроет MixPilot.
pub fn window_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u32(std::process::id());
    if let Ok(now) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        hasher.write_u128(now.as_nanos());
    }
    format!("window-{:016x}", hasher.finish())
}

/// Настоящая программа MixPilot на этом компьютере.
pub struct Remote {
    address: Address,
    /// Имя окна для программы.
    window: String,
    events: Receiver<Event>,
    sender: Sender<Event>,
    commands: Sender<String>,
    wake: Arc<dyn Fn() + Send + Sync>,
    stop: Arc<AtomicBool>,
}

impl Remote {
    /// Начать связь с программой. `wake` будит окно, когда что-то пришло.
    pub fn connect(address: Address, wake: Arc<dyn Fn() + Send + Sync>) -> Remote {
        let (sender, events) = mpsc::channel();
        let (commands, queue) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let window = window_id();
        {
            let (address, sender, wake, stop) = (address.clone(), sender.clone(), wake.clone(), stop.clone());
            // окно называет себя программе на каждой новой связи: так программа знает, что окно
            // ученика открыто, и после крестика не ждёт его зря. `app` — это окно, а не страница
            // в браузере: запуск MixPilot с ярлыка тогда не открывает второе, а показывает это
            let hello = json!({ "type": "window", "id": window, "app": "native" }).to_string();
            std::thread::Builder::new()
                .name("связь с MixPilot".into())
                .spawn(move || keep_linked(&address, &hello, &sender, &queue, &*wake, &stop))
                .expect("поток связи");
        }
        Remote {
            address,
            window,
            events,
            sender,
            commands,
            wake,
            stop,
        }
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Server for Remote {
    fn events(&mut self) -> Vec<Event> {
        self.events.try_iter().collect()
    }

    fn send(&mut self, command: Value) {
        let _ = self.commands.send(command.to_string());
    }

    fn request(&mut self, request: Request) {
        let (address, sender, wake) = (self.address.clone(), self.sender.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let tell = |event: Event| {
                let sent = sender.send(event).is_ok();
                if sent {
                    wake();
                }
                sent
            };
            match request {
                Request::SelfCheck => self_check(&address, &tell),
                Request::RfSong(ask) => {
                    let loaded = song::load(&address, &ask, &|done, total| {
                        tell(Event::RfSongProgress(done, total));
                    });
                    tell(Event::RfSong(loaded));
                }
                request => {
                    tell(answer(&address, request));
                }
            }
        });
    }

    fn url(&self, path: &str) -> String {
        self.address.url(path)
    }

    fn video(&self) -> VideoOpener {
        let address = self.address.clone();
        Arc::new(move |path: &str| {
            // заголовок не прочитался — время кадров берём, как его даёт декодер
            let timeline = video_timeline(&address, path).ok().flatten();
            mixpilot_video::open(&address.url(path), timeline)
        })
    }

    fn closing(&mut self) {
        // программы уже нет — сказать некому, окно закрывается и так
        let _ = http::post_text(&self.address, "/api/window-closed", &self.window, GOODBYE);
    }
}

/// Время кадров видео по его заголовку MP4: заголовок читается кусками по HTTP.
pub fn video_timeline(address: &Address, path: &str) -> io::Result<Option<Timeline>> {
    let (_, size) = http::get_range(address, path, 0, 16)?;
    mp4::timeline(
        &mut |offset, len| http::get_range(address, path, offset, len as u64).map(|(bytes, _)| bytes),
        size,
    )
}

/// Слова для человека, когда программы нет: соединение с ней не открывается.
pub const GONE: &str =
    "нет связи с программой MixPilot — она остановилась. Запусти MixPilot с ярлыка ещё раз";

/// Слова для человека, когда программа приняла запрос, но не ответила за отведённое время: она
/// работает и занята долгим делом. Сказать тут «остановилась» — неправда: так окно пугало посреди
/// скачивания обновления, хотя программа качала дальше.
pub const SLOW: &str = "программа MixPilot долго не отвечает. Подожди немного и попробуй ещё раз";

/// Что сказать человеку о запросе без ответа: программы нет — или она есть, но не успела ответить.
pub fn unanswered(error: &io::Error) -> String {
    if http::timed_out(error) { SLOW } else { GONE }.to_string()
}

/// Выполнить запрос и сложить ответ в событие.
fn answer(address: &Address, request: Request) -> Event {
    // ответ программы: JSON из тела (пустое тело — `null`) или её слова, что не так
    let call_within = |path: &str, body: Value, wait: Duration| -> Result<Value, String> {
        let response =
            http::post_json_within(address, path, &body.to_string(), wait).map_err(|e| unanswered(&e))?;
        if response.ok() {
            Ok(serde_json::from_slice(&response.body).unwrap_or(Value::Null))
        } else {
            Err(response.error())
        }
    };
    let call = |path: &str, body: Value| call_within(path, body, http::TIMEOUT);
    let post = |path: &str, body: Value| call(path, body).map(|_| ());
    let done = |request: Request, result: Result<Value, String>| Event::Done(request, result);
    match request {
        Request::Lessons => Event::Lessons(
            http::get(address, "/api/lessons")
                .map_err(|e| unanswered(&e))
                .and_then(|response| {
                    if !response.ok() {
                        return Err(response.error());
                    }
                    serde_json::from_slice(&response.body)
                        .map_err(|e| format!("непонятный список уроков: {e}"))
                }),
        ),
        Request::Mode(mode) => Event::Saved(post("/api/mode", json!({ "mode": mode }))),
        Request::Setting(setting, value) => {
            Event::Saved(post(setting.path(), json!({ setting.key(): value })))
        }
        Request::Stand(what) => {
            let result = call("/api/stand-settings", what.body());
            done(Request::Stand(what), result)
        }
        Request::Theory { lesson, file } => Event::Theory(
            http::get(
                address,
                &format!(
                    "/api/theory/{}/{}",
                    http::component(&lesson),
                    http::component(&file)
                ),
            )
            .map_err(|e| unanswered(&e))
            .map(|response| {
                if response.ok() {
                    response.text()
                } else {
                    "Нет файла теории.".to_string()
                }
            }),
        ),
        Request::Account(what) => {
            let result = match &what {
                AccountCall::Link => call("/api/account/link", json!({})),
                AccountCall::Cancel => call("/api/account/link/cancel", json!({})),
                AccountCall::Select(user) => call("/api/account/select", json!({ "userId": user })),
                AccountCall::SignOut => call("/api/account/signout", json!({})),
                AccountCall::Forget(user) => call("/api/account/forget", json!({ "userId": user })),
            };
            done(Request::Account(what), result)
        }
        Request::Courses => Event::Courses(
            http::get(address, "/api/account/courses")
                .map_err(|e| unanswered(&e))
                .and_then(|response| {
                    if !response.ok() {
                        return Err(response.error());
                    }
                    serde_json::from_slice(&response.body)
                        .map_err(|e| format!("непонятный ответ о заданиях из курсов: {e}"))
                }),
        ),
        Request::RefreshCourses => done(
            Request::RefreshCourses,
            call("/api/account/courses/refresh", json!({})),
        ),
        Request::Call(what) => {
            let (path, body) = what.post();
            let result = call_within(&path, body, what.wait());
            done(Request::Call(what), result)
        }
        Request::IssueDraft { selfcheck } => Event::IssueDraft(read(
            address,
            if selfcheck {
                "/api/issue/draft?selfcheck=1"
            } else {
                "/api/issue/draft"
            },
            "что уйдёт с обращением",
        )),
        Request::SendIssue(issue) => {
            let mut body = json!({
                "text": issue.text,
                "contact": issue.contact,
                "attach": { "journal": issue.journal, "log": issue.log, "selfcheck": issue.selfcheck.is_some() },
            });
            if let Some(selfcheck) = &issue.selfcheck {
                body["selfcheck"] = selfcheck.clone();
            }
            let result = call("/api/issue", body);
            done(Request::SendIssue(issue), result)
        }
        Request::IssueState(id) => Event::IssueState(read(
            address,
            &format!("/api/issue/{}", http::component(&id)),
            "что с обращением",
        )),
        Request::Latency => {
            let mut best: Option<f64> = None;
            for _ in 0..3 {
                let started = std::time::Instant::now();
                if http::get(address, "/api/status").is_ok_and(|r| r.ok()) {
                    let ms = started.elapsed().as_secs_f64() * 1000.0;
                    best = Some(best.map_or(ms, |b| b.min(ms)));
                }
            }
            Event::Latency(best)
        }
        // идёт потоком: см. self_check
        Request::SelfCheck => Event::Check(CheckEvent::Failed("самопроверка идёт потоком".into())),
        Request::Editor(what) => {
            let (path, body) = what.post();
            let result = call_within(path, body, EDITOR_WAIT);
            done(Request::Editor(what), result)
        }
        Request::Image(path) => {
            let picture = http::get(address, &path)
                .map_err(|e| unanswered(&e))
                .and_then(|response| {
                    if response.ok() {
                        Picture::decode(&response.body)
                    } else {
                        Err("нет картинки".to_string())
                    }
                });
            Event::Image(path, picture)
        }
        Request::Clip { path, to } => {
            let file = http::get_within(address, &path, CLIP_WAIT)
                .map_err(|e| unanswered(&e))
                .and_then(|response| {
                    if !response.ok() {
                        return Err("файла нет: его ещё не записали".to_string());
                    }
                    if let Some(dir) = to.parent() {
                        std::fs::create_dir_all(dir)
                            .map_err(|e| format!("не создаётся папка {}: {e}", dir.display()))?;
                    }
                    std::fs::write(&to, &response.body)
                        .map_err(|e| format!("не записывается {}: {e}", to.display()))?;
                    Ok(to)
                });
            Event::Clip(path, file)
        }
        Request::RfPack => Event::RfPack(read(address, "/api/rf/pack", "площадки тренажёра")),
        Request::Summary => Event::Summary(read(address, "/api/report/summary", "сводка урока")),
        // ход загрузки идёт событиями: см. `Remote::request`
        Request::RfSong(ask) => Event::RfSong(song::load(address, &ask, &|_, _| {})),
        Request::Journal(what) => {
            let result = match what {
                JournalCall::Seen => call("/api/journal/notice", json!({})),
                JournalCall::Send(on) => call("/api/journal/send", json!({ "on": on })),
                JournalCall::Refuse => call("/api/journal/send", json!({ "on": false }))
                    .and_then(|_| call("/api/journal/notice", json!({}))),
            };
            done(Request::Journal(what), result)
        }
    }
}

/// Ответ программы на `GET` нужного вида; не вышло — слова для человека.
fn read<T: serde::de::DeserializeOwned>(address: &Address, path: &str, what: &str) -> Result<T, String> {
    let response = http::get(address, path).map_err(|e| unanswered(&e))?;
    if !response.ok() {
        return Err(response.error());
    }
    serde_json::from_slice(&response.body).map_err(|e| format!("непонятный ответ программы ({what}): {e}"))
}

/// Самопроверка программы: строки приходят по мере проверки (server-sent events), итог — в конце.
fn self_check(address: &Address, tell: &dyn Fn(Event) -> bool) {
    let mut finished = false;
    let mut alive = true;
    let result = http::get_events(address, "/api/selfcheck/stream", &mut |event, data| {
        let value: Value = serde_json::from_str(data).unwrap_or(Value::Null);
        let events = match event {
            "progress" => {
                let mut events = Vec::new();
                if let Some(total) = value.get("total").and_then(Value::as_u64) {
                    events.push(CheckEvent::Total(total as u32));
                }
                if let Some(stage) = value.get("stage").and_then(Value::as_str) {
                    events.push(CheckEvent::Stage(stage.to_string()));
                }
                if let Some(item) = value
                    .get("item")
                    .and_then(|i| serde_json::from_value(i.clone()).ok())
                {
                    events.push(CheckEvent::Item(item));
                }
                events
            }
            "done" => {
                finished = true;
                vec![match serde_json::from_value(value) {
                    Ok(result) => CheckEvent::Done(result),
                    Err(e) => CheckEvent::Failed(format!("непонятный итог проверки: {e}")),
                }]
            }
            "error" => {
                finished = true;
                let why = value
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("проверка не прошла до конца");
                vec![CheckEvent::Failed(why.to_string())]
            }
            _ => Vec::new(),
        };
        for event in events {
            alive = alive && tell(Event::Check(event));
        }
        alive && !finished
    });
    if !finished && alive {
        let why = match result {
            Err(e) => unanswered(&e),
            Ok(()) => "связь с программой прервалась".to_string(),
        };
        tell(Event::Check(CheckEvent::Failed(why)));
    }
}

/// Поток связи: подключиться, слушать, отдавать команды; пропала связь — подключиться снова.
fn keep_linked(
    address: &Address,
    hello: &str,
    events: &Sender<Event>,
    queue: &Receiver<String>,
    wake: &(dyn Fn() + Send + Sync),
    stop: &AtomicBool,
) {
    let tell = |event: Event| {
        let sent = events.send(event).is_ok();
        if sent {
            wake();
        }
        sent
    };
    while !stop.load(Ordering::Relaxed) {
        if let Ok(mut socket) = open(address) {
            // команды, нажатые без связи, не выполняются
            while queue.try_recv().is_ok() {}
            if socket.send(Message::text(hello)).is_err() {
                let _ = socket.close(None);
                std::thread::sleep(RETRY);
                continue;
            }
            if !tell(Event::Link(true)) {
                return;
            }
            let alive = serve(&mut socket, queue, &tell, stop);
            let _ = socket.close(None);
            if !tell(Event::Link(false)) || !alive {
                return;
            }
        }
        std::thread::sleep(RETRY);
    }
}

fn open(address: &Address) -> io::Result<WebSocket<TcpStream>> {
    let stream = TcpStream::connect((address.host.as_str(), address.port))?;
    stream.set_nodelay(true)?;
    let url = format!("ws://{}:{}/ws", address.host, address.port);
    let (socket, _) = tungstenite::client(url, stream).map_err(|e| io::Error::other(e.to_string()))?;
    // дальше чтение ждёт недолго: между ожиданиями поток отдаёт команды окна
    socket.get_ref().set_read_timeout(Some(POLL))?;
    Ok(socket)
}

/// Слушать программу, пока связь есть. Возвращает `false`, если окна больше нет и пора
/// заканчивать.
fn serve(
    socket: &mut WebSocket<TcpStream>,
    queue: &Receiver<String>,
    tell: &dyn Fn(Event) -> bool,
    stop: &AtomicBool,
) -> bool {
    loop {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        loop {
            match queue.try_recv() {
                Ok(command) => {
                    if socket.send(Message::text(command)).is_err() {
                        return true;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return false,
            }
        }
        match socket.read() {
            Ok(Message::Text(text)) => {
                let event = match ServerMessage::parse(text.as_str()) {
                    Ok(ServerMessage::Other) => continue,
                    Ok(message) => Event::Message(message),
                    Err(why) => Event::Message(ServerMessage::Error(why)),
                };
                if !tell(event) {
                    return false;
                }
            }
            Ok(Message::Close(_)) => return true,
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
            Err(_) => return true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Запрос без ответа: программы нет — «остановилась», программа молчит — «долго не отвечает».
    #[test]
    fn a_silent_program_is_not_a_stopped_one() {
        assert_eq!(unanswered(&io::Error::from(io::ErrorKind::TimedOut)), SLOW);
        assert_eq!(unanswered(&io::Error::from(io::ErrorKind::WouldBlock)), SLOW);
        assert_eq!(
            unanswered(&io::Error::from(io::ErrorKind::ConnectionRefused)),
            GONE
        );
        assert_eq!(unanswered(&io::Error::from(io::ErrorKind::ConnectionReset)), GONE);
        assert_eq!(
            unanswered(&io::Error::new(io::ErrorKind::InvalidData, "ответ оборвался")),
            GONE
        );
    }

    /// Кнопки прямого подключения ждут ответа столько, сколько программа может их выполнять:
    /// подготовка компьютера (до 240 с) и включение точки доступа после неё (до 150 с). Остальным
    /// хватает обычного срока.
    #[test]
    fn slow_buttons_get_time_to_answer() {
        let hotspot = [
            Call::HotspotStart,
            Call::HotspotStop,
            Call::HotspotRepair,
            Call::HotspotPrepare { loopback: true },
        ];
        for call in hotspot {
            assert!(call.wait() >= Duration::from_secs(240 + 150), "{call:?}");
        }
        let quick = [
            Call::CheckUpdate,
            Call::InstallUpdate,
            Call::CheckMedia,
            Call::DownloadMedia,
            Call::CancelMedia,
            Call::SaveIssue("x".into()),
            Call::OpenPage,
        ];
        for call in quick {
            assert_eq!(call.wait(), http::TIMEOUT, "{call:?}");
        }
    }
}
