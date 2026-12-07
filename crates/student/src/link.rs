//! Связь окна с программой MixPilot: WebSocket для состояния, позиции и команд, HTTP для списков
//! и настроек — так же, как у страницы ученика в браузере.
//!
//! Окно не ждёт сеть ни в одном кадре: всё, что приходит от программы, складывается в очередь
//! событий, и окно разбирает её в начале кадра. Связь держит свой поток: пропала — через секунду
//! он подключается снова.

use crate::http::{self, Address};
use crate::model::{CoursesReply, LessonListItem, ServerMessage};
use mixpilot_video::mp4::{self, Timeline};
use mixpilot_video::Source;
use serde_json::{json, Value};
use std::io;
use std::net::TcpStream;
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// Список уроков.
    Lessons,
    /// Выбрать режим занятий; `None` — вернуться к выбору.
    Mode(Option<String>),
    /// Кто считает звук дома: `native` или `browser`.
    HomeSound(String),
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
    /// Программа ответила на кнопку входа, журнала или заданий: что она ответила (или почему
    /// не вышло).
    Done(Request, Result<Value, String>),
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
            // ученика открыто, и после крестика не ждёт его зря
            let hello = json!({ "type": "window", "id": window }).to_string();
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
            let event = answer(&address, request);
            if sender.send(event).is_ok() {
                wake();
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

/// Слова для человека, когда программа не отвечает.
pub const GONE: &str =
    "нет связи с программой MixPilot — она остановилась. Запусти MixPilot с ярлыка ещё раз";

/// Выполнить запрос и сложить ответ в событие.
fn answer(address: &Address, request: Request) -> Event {
    // ответ программы: JSON из тела (пустое тело — `null`) или её слова, что не так
    let call = |path: &str, body: Value| -> Result<Value, String> {
        let response = http::post_json(address, path, &body.to_string()).map_err(|_| GONE.to_string())?;
        if response.ok() {
            Ok(serde_json::from_slice(&response.body).unwrap_or(Value::Null))
        } else {
            Err(response.error())
        }
    };
    let post = |path: &str, body: Value| call(path, body).map(|_| ());
    let done = |request: Request, result: Result<Value, String>| Event::Done(request, result);
    match request {
        Request::Lessons => Event::Lessons(
            http::get(address, "/api/lessons")
                .map_err(|_| GONE.to_string())
                .and_then(|response| {
                    if !response.ok() {
                        return Err(response.error());
                    }
                    serde_json::from_slice(&response.body)
                        .map_err(|e| format!("непонятный список уроков: {e}"))
                }),
        ),
        Request::Mode(mode) => Event::Saved(post("/api/mode", json!({ "mode": mode }))),
        Request::HomeSound(sound) => Event::Saved(post("/api/home-settings", json!({ "homeSound": sound }))),
        Request::Theory { lesson, file } => Event::Theory(
            http::get(
                address,
                &format!(
                    "/api/theory/{}/{}",
                    http::component(&lesson),
                    http::component(&file)
                ),
            )
            .map_err(|_| GONE.to_string())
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
                .map_err(|_| GONE.to_string())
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
