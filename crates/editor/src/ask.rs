//! Вопрос ИИ из подсказки урока: окошко «Задать вопрос ИИ» внизу подсказок урока-знакомства.
//!
//! Редактор в интернет не ходит и токена ученика не знает. Вопрос он отдаёт программе MixPilot на
//! этом же компьютере — `POST` по адресу из переменной [`ASK_URL_ENV`], — а она спрашивает сайт
//! MChat от имени вошедшего ученика. Отвечает ИИ сайта и только о звуке и о программе: правила
//! ответа живут на сайте. Здесь — запись вопроса (`mixpilot.ask`), справка о программе для ИИ
//! ([`about`]) и маленький клиент HTTP, который говорит только с этим компьютером.
//!
//! Разговор хранит окно: каждый вопрос уходит вместе с прежними вопросами и ответами у этой
//! подсказки, сайт ничего не помнит. Ученик видит ответ или одну строку о том, почему его нет:
//! эти слова присылает MixPilot, а редактор говорит сам, только когда не достучался до него.

use crate::commands::Command;
use mixpilot_ui::os;
use serde_json::{json, Value};
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Переменная окружения с адресом, куда слать вопросы. Её ставит MixPilot, когда открывает урок.
/// Нет её — нет и окошка: спросить некого (пробный режим, MixPilot без вопросов ИИ).
pub const ASK_URL_ENV: &str = "MIXPILOT_ASK_URL";
/// Запись вопроса, как её ждут MixPilot и MChat.
pub const ASK_SCHEMA: &str = "mixpilot.ask";
/// Самый длинный вопрос в знаках: длиннее окошко набрать не даёт, а сайт не принимает.
pub const QUESTION_MAX: usize = 1000;
/// Сколько прежних реплик уходит с вопросом: ИИ хватает последних.
const TURNS_SENT: usize = 12;
/// Реплика разговора, подсказка и справка не длиннее этого: так же их режет сайт.
const TURN_MAX: usize = 4000;
const HINT_MAX: usize = 6000;
const ABOUT_MAX: usize = 16_000;
/// Запись целиком: сайт принимает до 64 КБ, а прежние реплики разговора можно и не слать.
const RECORD_MAX: usize = 60 * 1024;
/// MixPilot на этом компьютере принимает соединение сразу: не принял — его нет.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
/// MixPilot ждёт сайт минуту, сайт ждёт ИИ 45 секунд: дольше ждать нечего.
const REPLY_TIMEOUT: Duration = Duration::from_secs(75);
/// Ответ MixPilot читается до этого размера: ответ ИИ — несколько абзацев.
const REPLY_MAX: usize = 512 * 1024;
/// Слова MixPilot о том, почему ответа нет, — одна строка.
const MESSAGE_MAX: usize = 300;

/// Что видит ученик, когда до MixPilot не достучаться: окно урока пережило программу.
pub const NO_MIXPILOT: &str = "Нет связи с MixPilot. Откройте MixPilot и спросите ещё раз.";
/// Что видит ученик, когда ответа нет, а MixPilot своих слов не прислал.
pub const NO_ANSWER: &str = "Нет ответа от сервера ИИ. Спросите ещё раз чуть позже.";

/// Чем кончился вопрос.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    /// Ответ ИИ. `off_topic` — вопрос не о звуке и не о программе, и ответ — одна фраза об этом.
    Answer { text: String, off_topic: bool },
    /// Ответа нет: слова для ученика.
    Failed(String),
}

/// Кто сказал реплику разговора.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Speaker {
    Student,
    Ai,
}

/// Реплика разговора у подсказки.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    pub speaker: Speaker,
    pub text: String,
}

/// Где задан вопрос: урок и подсказка, которую ученик читает.
#[derive(Debug, Clone, Copy)]
pub struct Place<'a> {
    pub lesson_id: &'a str,
    pub lesson_title: &'a str,
    pub hint_title: &'a str,
    pub hint_text: &'a str,
}

/// Кто отвечает на вопрос: получает запись `mixpilot.ask` (JSON) и возвращает ответ. Зовётся в
/// своём потоке и может думать долго. Настоящий — [`mixpilot`], тесты ставят свой.
pub type Transport = Arc<dyn Fn(&str) -> Reply + Send + Sync>;

/// Обрезать текст до `max` знаков.
fn cut(text: &str, max: usize) -> String {
    let text = text.trim();
    match text.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", text[..at].trim_end()),
        None => text.to_string(),
    }
}

/// Запись `mixpilot.ask`: где спросили, справка о программе, прежний разговор и вопрос.
/// Прежних реплик уходит не больше [`TURNS_SENT`], и то если запись не выходит за [`RECORD_MAX`]:
/// иначе отпадают самые старые, парами, чтобы разговор начинался с вопроса.
pub fn record(place: &Place, history: &[Turn], question: &str) -> String {
    let mut from = history.len().saturating_sub(TURNS_SENT);
    // реплики идут парами «вопрос — ответ»: разговор для ИИ начинается с вопроса
    if history.get(from).is_some_and(|turn| turn.speaker == Speaker::Ai) {
        from += 1;
    }
    loop {
        let body = build(place, &history[from..], question);
        if body.len() <= RECORD_MAX || from >= history.len() {
            return body;
        }
        from = (from + 2).min(history.len());
    }
}

fn build(place: &Place, history: &[Turn], question: &str) -> String {
    let mut messages: Vec<Value> = history
        .iter()
        .map(|turn| {
            let role = match turn.speaker {
                Speaker::Student => "user",
                Speaker::Ai => "assistant",
            };
            json!({ "role": role, "text": cut(&turn.text, TURN_MAX) })
        })
        .collect();
    messages.push(json!({ "role": "user", "text": cut(question, QUESTION_MAX) }));
    json!({
        "schema": ASK_SCHEMA,
        "v": 1,
        "app": { "name": "mixpilot-editor", "version": env!("CARGO_PKG_VERSION") },
        "lesson": { "id": cut(place.lesson_id, 120), "title": cut(place.lesson_title, 200) },
        "hint": { "title": cut(place.hint_title, 200), "text": cut(place.hint_text, HINT_MAX) },
        "about": cut(&about(), ABOUT_MAX),
        "messages": messages,
    })
    .to_string()
}

/// Задать вопрос в своём потоке. Ответ придёт в возвращённый `Receiver`, а `wake` разбудит окно,
/// чтобы оно его показало. Поток не запустился — `Receiver` сразу без отправителя.
pub fn send(transport: &Transport, record: String, wake: impl Fn() + Send + 'static) -> Receiver<Reply> {
    let (tx, rx) = channel();
    let transport = transport.clone();
    let started = std::thread::Builder::new()
        .name("mixpilot-ask".into())
        .spawn(move || {
            let reply = transport(&record);
            let _ = tx.send(reply);
            wake();
        });
    if let Err(why) = started {
        eprintln!("Вопрос ИИ не ушёл: поток не запустился ({why})");
    }
    rx
}

/// Кому слать вопросы по переменной [`ASK_URL_ENV`]. Нет её или адрес не годится — некому: тогда
/// и окошка нет, а почему — в стандартный вывод ошибок.
pub fn from_env(env: &dyn Fn(&str) -> Option<String>) -> Option<Transport> {
    let url = env(ASK_URL_ENV).filter(|url| !url.trim().is_empty())?;
    match mixpilot(&url) {
        Ok(transport) => Some(transport),
        Err(why) => {
            eprintln!("Вопросы ИИ выключены: {why} ({ASK_URL_ENV}={url})");
            None
        }
    }
}

/// Слать вопросы программе MixPilot по адресу `url`: `http://127.0.0.1:<порт>/<путь>`. Адрес
/// только этого компьютера: текст урока и вопросы ученика редактор никуда больше не отдаёт.
pub fn mixpilot(url: &str) -> Result<Transport, String> {
    let target = Target::parse(url)?;
    Ok(Arc::new(move |record: &str| target.post(record)))
}

/// Куда слать вопросы.
#[derive(Debug, Clone)]
struct Target {
    /// Для заголовка `Host`: как в адресе.
    host: String,
    addrs: Vec<SocketAddr>,
    path: String,
}

impl Target {
    fn parse(url: &str) -> Result<Target, String> {
        let rest = url
            .trim()
            .strip_prefix("http://")
            .ok_or("адрес вопросов не начинается с http://")?;
        let (authority, path) = match rest.find('/') {
            Some(at) => (&rest[..at], &rest[at..]),
            None => (rest, "/"),
        };
        if authority.is_empty() || authority.contains('@') {
            return Err("в адресе вопросов нет компьютера".into());
        }
        if !path.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("в пути адреса вопросов пробелы или чужие знаки".into());
        }
        let has_port = match authority.strip_prefix('[') {
            Some(v6) => v6.split_once(']').is_some_and(|(_, tail)| tail.starts_with(':')),
            None => authority.contains(':'),
        };
        let with_port = if has_port {
            authority.to_string()
        } else {
            format!("{authority}:80")
        };
        let addrs: Vec<SocketAddr> = with_port
            .to_socket_addrs()
            .map_err(|why| format!("адрес вопросов не читается: {why}"))?
            .collect();
        if addrs.is_empty() || !addrs.iter().all(|addr| addr.ip().is_loopback()) {
            return Err("адрес вопросов не на этом компьютере".into());
        }
        Ok(Target {
            host: authority.to_string(),
            addrs,
            path: path.to_string(),
        })
    }

    fn connect(&self) -> Option<TcpStream> {
        self.addrs
            .iter()
            .find_map(|addr| TcpStream::connect_timeout(addr, CONNECT_TIMEOUT).ok())
    }

    fn post(&self, record: &str) -> Reply {
        let Some(mut stream) = self.connect() else {
            return Reply::Failed(NO_MIXPILOT.into());
        };
        let deadline = Instant::now() + REPLY_TIMEOUT;
        let head = format!(
            "POST {} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nAccept: application/json\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n",
            self.path,
            self.host,
            record.len()
        );
        let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
        let sent = stream
            .write_all(head.as_bytes())
            .and_then(|()| stream.write_all(record.as_bytes()))
            .and_then(|()| stream.flush());
        if sent.is_err() {
            return Reply::Failed(NO_MIXPILOT.into());
        }
        match read_reply(&mut stream, deadline) {
            Some(raw) => reply_of(&raw),
            None => Reply::Failed(NO_ANSWER.into()),
        }
    }
}

/// Прочитать ответ целиком: до конца соединения или до длины из `Content-Length`. Не уложился
/// в срок, оборвалось или слишком длинный — `None`.
fn read_reply(stream: &mut TcpStream, deadline: Instant) -> Option<Vec<u8>> {
    let mut raw = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    loop {
        let left = deadline.checked_duration_since(Instant::now())?;
        if left.is_zero() {
            return None;
        }
        stream.set_read_timeout(Some(left)).ok()?;
        match stream.read(&mut chunk) {
            Ok(0) => return Some(raw),
            Ok(n) => {
                raw.extend_from_slice(&chunk[..n]);
                if raw.len() > REPLY_MAX {
                    return None;
                }
                if complete(&raw) {
                    return Some(raw);
                }
            }
            Err(why) if why.kind() == ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
}

/// Ответ HTTP по частям.
struct Response<'a> {
    status: u16,
    /// Заголовки; имена строчными.
    headers: Vec<(String, String)>,
    /// Что пришло после заголовков.
    body: &'a [u8],
}

impl Response<'_> {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// Длина тела из `Content-Length`.
    fn length(&self) -> Option<usize> {
        self.header("content-length")?.parse().ok()
    }
}

/// Разделить ответ HTTP на код, заголовки и тело. Заголовки ещё не пришли — `None`.
fn split(raw: &[u8]) -> Option<Response<'_>> {
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&raw[..end]);
    let mut lines = head.split("\r\n");
    let status = lines.next()?.split_whitespace().nth(1)?.parse().ok()?;
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_string()))
        .collect();
    Some(Response {
        status,
        headers,
        body: &raw[end + 4..],
    })
}

/// Пришёл ли ответ целиком, когда его длина известна заранее.
fn complete(raw: &[u8]) -> bool {
    split(raw).is_some_and(|response| response.length().is_some_and(|len| response.body.len() >= len))
}

/// Тело, присланное кусками (`Transfer-Encoding: chunked`), одним куском.
fn unchunk(mut body: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let line_end = body.windows(2).position(|w| w == b"\r\n")?;
        let size_text = std::str::from_utf8(&body[..line_end]).ok()?;
        let size = usize::from_str_radix(size_text.split(';').next()?.trim(), 16).ok()?;
        body = &body[line_end + 2..];
        if size == 0 {
            return Some(out);
        }
        out.extend_from_slice(body.get(..size)?);
        body = body.get(size + 2..)?;
    }
}

/// Что ответил MixPilot: ответ ИИ или его слова о том, почему ответа нет.
fn reply_of(raw: &[u8]) -> Reply {
    let Some(response) = split(raw) else {
        return Reply::Failed(NO_ANSWER.into());
    };
    let chunked = response
        .header("transfer-encoding")
        .is_some_and(|v| v.eq_ignore_ascii_case("chunked"));
    let body = if chunked {
        unchunk(response.body)
    } else {
        let len = response.length().unwrap_or(response.body.len());
        Some(response.body[..len.min(response.body.len())].to_vec())
    };
    let data: Value = body
        .and_then(|body| serde_json::from_slice(&body).ok())
        .unwrap_or(Value::Null);
    let said = |key: &str| {
        data.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
    };
    if response.status == 200 {
        return match said("answer") {
            Some(text) => Reply::Answer {
                text: text.to_string(),
                off_topic: data.get("offTopic").and_then(Value::as_bool) == Some(true),
            },
            None => Reply::Failed(NO_ANSWER.into()),
        };
    }
    Reply::Failed(said("message").map_or_else(|| NO_ANSWER.to_string(), |text| cut(text, MESSAGE_MAX)))
}

/// Меню окна и их команды: из них справка о программе для ИИ. Порядок — как в меню окна
/// (`app.rs`, `menu`); проверка ниже следит, чтобы ни одна команда не потерялась.
const MENUS: [(&str, &[Command], &str); 7] = [
    (
        "Файл",
        &[
            Command::New,
            Command::Open,
            Command::Save,
            Command::SaveAs,
            Command::CollectMedia,
            Command::ProjectSettings,
            Command::Export,
            Command::Quit,
        ],
        "",
    ),
    (
        "Правка",
        &[
            Command::Undo,
            Command::Redo,
            Command::Delete,
            Command::RippleDelete,
            Command::DeleteTimeSelection,
            Command::SelectAll,
        ],
        "галочки «Привязка к маркерам и краям» и «Автокроссфейд на стыках»",
    ),
    (
        "Вид",
        &[
            Command::ZoomIn,
            Command::ZoomOut,
            Command::ZoomFit,
            Command::TracksTaller,
            Command::TracksLower,
            Command::TracksFit,
            Command::TracksNormal,
            Command::Mixer,
            Command::Chat,
            Command::Results,
        ],
        "«Масштаб окна» (размер всего окна и текста), галочка «Спектрограмма вместо волны»",
    ),
    (
        "Вставка",
        &[
            Command::Import,
            Command::Marker,
            Command::NamedMarker,
            Command::Region,
            Command::NewTrack,
        ],
        "",
    ),
    (
        "Элемент",
        &[
            Command::Split,
            Command::SplitAtSelection,
            Command::MoveToCursor,
            Command::RenameItem,
            Command::Normalize,
        ],
        "",
    ),
    (
        "Дорожка",
        &[
            Command::NewTrack,
            Command::RenameTrack,
            Command::RemoveTrack,
            Command::VolumeEnvelope,
            Command::Effects,
            Command::TrackDelay,
            Command::MasterEffects,
        ],
        "галочка «Готова к записи» у выбранной дорожки",
    ),
    (
        "Транспорт",
        &[
            Command::PlayStop,
            Command::StopReturn,
            Command::GoStart,
            Command::GoEnd,
            Command::GoToTime,
            Command::Repeat,
            Command::Record,
        ],
        "повтор в меню — галочка «Повтор по кругу»; «Вход для записи» — с какого микрофона или звуковой \
         карты писать; «Задержка записи…» — измерить, на сколько записанное опаздывает к музыке",
    ),
];

/// Окно и слова программы: ИИ отвечает о MixPilot Studio только по ней и по подсказке урока.
const WINDOW: &str = "\
MixPilot Studio — звуковой редактор, в нём идёт курс «Звукоредактор»: монтаж записей на дорожках, \
громкость, панорама, эффекты, экспорт готового файла. Проект — файл .mixproj; записи в нём — \
файлы WAV, MP3, M4A, FLAC, OGG, WMA, AIFF и почти любые другие, а из видео берётся звук (импорт — Ctrl+I или \
перетащить файл на ленту). Сжатый файл перед этим несколько секунд распаковывается, сам он не меняется. Готовый \
файл — экспорт в WAV (Ctrl+E). Длинную запись рекордер делит на несколько файлов: их перетаскивают на ленту \
вместе или папкой, и они ложатся подряд на одну дорожку. Продолжение можно перетащить и позже: оно ложится сразу \
за началом.

Окно сверху вниз:
- Строка меню: домик (начальный экран: уроки курса и свои проекты), Файл, Правка, Вид, Вставка, Элемент, \
Дорожка, Транспорт, Справка (сообщить о проблеме, обновление); во время урока ещё «Урок» (отчёт, папка ученика). Справа в строке меню — куда идёт звук и частота проекта с его длиной; щелчок по частоте \
открывает «Параметры проекта» (Alt+Enter).
- Слева под меню — панель инструментов, две строки значков. Верхняя: новый проект, открыть, сохранить, \
параметры проекта, отменить, вернуть, импорт, экспорт. Нижняя: привязка, кроссфейд, разрезать, удалить, \
удалить область, маркер, регион, огибающая. Название и клавиши значка — в подсказке под указателем.
- Справа от панели инструментов — линейка времени: щелчок ставит курсор, протяжка мышью выделяет время; на \
линейке маркеры и регионы.
- Под линейкой — строка мастера: кнопка M (заглушить весь звук проекта), FX — эффекты мастера (те же, что \
у дорожек, но для всего звука проекта сразу; Shift+F), громкость мастера в дБ, индикатор уровня.
- Ниже — дорожки. Слева у каждой панель дорожки: имя (двойной щелчок — переименовать), M — заглушить \
дорожку, S — соло (слышны только дорожки с соло), FX — эффекты дорожки (эквалайзер, шумоподавление, гейт, \
компрессор, де-эссер, лимитер, ревербератор; клавиша F), громкость дорожки в дБ и её ползунок (двойной щелчок — 0 дБ), ручка панорамы (звук влево или \
вправо в стерео; двойной щелчок — центр), кнопка огибающей громкости, индикатор уровня. Справа от панелей — \
лента с элементами. Под дорожками — кнопка «+ Новая дорожка» (Ctrl+T).
- Галочка над номером дорожки выделяет дорожку. Так выделяют несколько и удаляют их разом клавишей Delete, вместе \
с элементами; Ctrl+Z вернёт. С Shift галочки встают подряд, Ctrl+A выделяет все дорожки и элементы, Escape и \
щелчок по ленте снимают галочки. Удалить элементы, а дорожки оставить — Ctrl+A, потом Shift+Delete.
- Красная кнопка под номером дорожки готовит её к записи. Тогда под дорожкой появляется полоса входа: какой \
вход пишется (микрофон или звуковая карта, один на всю программу), какой его канал или пара каналов, уровень \
входа и слова о том, хорош ли он. Ниже красной кнопки — часы: щелчок по ним ставит задержку дорожки.
- Под лентой — полоса прокрутки, справа от неё кнопки масштаба: мельче, крупнее, весь проект. Слева, под \
панелями дорожек, — высота дорожек: ниже, ползунок (двойной щелчок — обычная высота), выше и все дорожки на \
экране.
- Высоту всех дорожек сразу меняют Ctrl + колесо над лентой или панелями, Ctrl+↑ и Ctrl+↓, ползунок под \
панелями; высоту одной дорожки — протяжка за нижний край её панели (двойной щелчок по краю — как у \
остальных). Чем ниже дорожка, тем меньше кнопок на её панели: прячутся огибающая, панорама и часы задержки, \
потом громкость и красная кнопка. Они вернутся, когда дорожка станет выше, а пока есть в микшере (Ctrl+M) и в \
меню «Дорожка». На звук высота не влияет.
- Мышь: зажатым колёсиком двигают всё поле — нажать его на ленте или на панелях дорожек и вести в любую \
сторону, вбок едет время, вверх и вниз дорожки. Колесо над лентой меняет масштаб вокруг указателя, Shift + \
колесо прокручивает время, колесо над панелями дорожек листает дорожки, Alt + колесо над элементом меняет его \
громкость.
- Трекпад MacBook: двумя пальцами ведут всё поле — вверх и вниз едут дорожки, вбок время; щипок (развести или \
свести два пальца) меняет масштаб. На сенсорной панели ноутбука с Windows два пальца работают как колесо мыши.
- Внизу — транспорт: в начало (Home), стоп (Shift+Пробел: звук останавливается, курсор возвращается туда, \
откуда начали слушать), пуск (Пробел), пауза (курсор остаётся на месте), запись (красная кнопка, Ctrl+R; \
закончить — ещё раз Ctrl+R или Пробел), повтор (R: по кругу в выделенном \
времени, а без выделения — по всему проекту), в конец (End). Рядом часы — место курсора (двойной щелчок или \
Ctrl+J — набрать время), выделенное время и кнопка «Микшер» (Ctrl+M).
- Микшер — полоса внизу окна: у каждой дорожки ручка панорамы, поле задержки, фейдер громкости, кнопки M, S, \
FX, красная кнопка записи и индикатор уровня, слева мастер с кнопками M и FX.
- Чат с ИИ — панель справа от ленты (Ctrl+L или кнопка «Чат» внизу). ИИ слушает запись служения, предлагает \
план номеров, нарезает его по дорожкам и делает mp3. Чат есть только у тех, кому его открыли на сайте MChat; во \
время урока его нет.

Слова программы:
- Дорожка — строка ленты со своей громкостью, панорамой и кнопками M, S, FX.
- Элемент — кусок записи на дорожке. Его передвигают мышью, за края подрезают начало и конец. Ручки фейдов — \
в полосе имени элемента, у его углов: фейд в начале — плавное появление звука, в конце — затухание. Пока \
тянут, у указателя видно новое место и в скобках — на сколько оно ушло от прежнего. Правая \
кнопка по элементу — меню: громкость элемента, заглушить элемент, режим каналов, нормализовать, \
переименовать (F2), разрезать по курсору, переместить к курсору; над фейдом — форма фейда.
- Запись на дорожку — звук со входа пишется под музыку, начиная с курсора, на дорожки с нажатой красной \
кнопкой, а если таких нет — на выбранную или на новую. После остановки он ложится на дорожку элементом (отмена — \
Ctrl+Z), файл WAV лежит в папке «Записи» рядом с проектом. Пока идёт запись, прежний звук этой дорожки молчит, \
а монтаж ждёт. Уровень входа программа не меняет: его ставят на звуковой карте или в настройках звука системы так, \
чтобы громкие места доходили примерно до −12 дБ, а цифра пика не краснела. Себя через программу во время записи не \
слышно: слушают наушники звуковой карты. Музыку при записи с микрофона тоже слушают в наушниках: из колонок она \
попадёт в запись.
- Задержка записи — на сколько записанное ложится позже музыки: звуковая карта сообщает компьютеру не всю свою \
задержку. Её измеряют один раз для своих выхода и входа (меню «Транспорт», «Задержка записи…»): Studio играет \
шесть щелчков, слышит их через вход и показывает число, а кнопка «Применить задержку» включает его. Дальше Studio \
сама ставит каждую новую запись на место; записанное раньше не сдвигается. Задержка сохраняется в программе и \
действует с этой звуковой картой во всех проектах. Измерить заново нужно, только если сменили вход, выход, размер \
буфера карты или подключили другое аудиоустройство. Пока задержка не настроена, о ней напоминает окошко: когда у \
дорожки нажали красную кнопку и перед самой записью. В нём «Измерить», «Позже» и галочка «Больше не напоминать».
- Задержка дорожки — сдвиг всего звука дорожки в миллисекундах, до секунды: минус — раньше, плюс — позже. Элементы \
на ленте стоят, где стояли. Число тянут в сторону или набирают, двойной щелчок убирает задержку. Она нужна, когда \
дорожка звучит не вровень с остальными: старая запись опоздала или микрофон стоял дальше других.
- Курсор — вертикальная линия на ленте: с него начинается звук, по нему режут элементы (S).
- Выделение времени — промежуток, протянутый мышью по линейке. Его удаляют со всех дорожек, подтягивая всё, \
что правее (Ctrl+Delete), делают из него регион (Shift+R), режут по его краям (Shift+S), слушают по кругу.
- Маркер — флажок на линейке (M; Shift+M — сразу с именем). Регион — отрезок времени с именем: имя даёт \
двойной щелчок.
- Огибающая громкости (V) — линия под дорожкой, по которой её громкость меняется во времени; двойной щелчок \
по линии ставит точку. Скрытая огибающая всё равно звучит.
- Мастер — весь звук проекта сразу: дорожки складываются, сумма идёт через эффекты мастера, потом через \
его громкость — и в звуковую карту, и в готовый файл.
- Удалить с подтягиванием (Shift+Delete) — элемент уходит, всё правее на дорожке сдвигается влево на его \
место.
- Кроссфейд — стык, где два куска заходят друг на друга, чтобы стык не щёлкал. Автокроссфейд делает его на \
стыке после «Удалить выделенную область».
- Привязка — края элементов, маркеры, края выделения и курсор прилипают к маркерам, краям регионов и \
элементов, курсору и началу проекта; Alt на время жеста меняет её.
- Нормализовать — громкость элемента станет такой, что его пик встанет на −1 дБFS.
- Спектрограмма (меню «Вид») — вместо волны: по высоте частоты, внизу низкие, вверху высокие; чем ярче, тем \
громче. Звон микрофона — яркая черта поперёк записи, гул сети — черта у самого низа.
- Измерения готового файла (меню «Вид»): длина, громкость по EBU R 128 в LUFS, истинный пик.
- Собрать записи в папку проекта — скопировать записи, что лежат вне папки проекта, в неё.";

/// Справка о программе для ИИ: окно, слова программы, меню и клавиши.
pub fn about() -> String {
    let mut text = os::keys(WINDOW).into_owned();
    text.push_str("\n\nМеню и клавиши:");
    for (menu, commands, more) in MENUS {
        let items: Vec<String> = commands
            .iter()
            .map(|command| match command.shortcut_text() {
                Some(keys) => format!("{} ({keys})", command.label()),
                None => command.label().to_string(),
            })
            .collect();
        text.push_str(&format!("\n- {menu}: {}", items.join(", ")));
        if !more.is_empty() {
            text.push_str(&format!("; {more}"));
        }
        text.push('.');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufRead;
    use std::net::TcpListener;

    const PLACE: Place = Place {
        lesson_id: "intro-ui-01",
        lesson_title: "Окно: что где",
        hint_title: "Меню",
        hint_text: "Вверху окна — меню.",
    };

    fn turn(speaker: Speaker, text: &str) -> Turn {
        Turn {
            speaker,
            text: text.into(),
        }
    }

    fn parsed(record: &str) -> Value {
        serde_json::from_str(record).expect("запись — JSON")
    }

    #[test]
    fn the_record_carries_the_place_the_reference_and_the_talk() {
        let history = [
            turn(Speaker::Student, "Что такое меню?"),
            turn(Speaker::Ai, "Строка команд вверху окна."),
        ];
        let v = parsed(&record(&PLACE, &history, "  А где «Файл»?  "));
        assert_eq!(v["schema"], "mixpilot.ask");
        assert_eq!(v["v"], 1);
        assert_eq!(v["app"]["name"], "mixpilot-editor");
        assert_eq!(v["app"]["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(
            v["lesson"],
            json!({ "id": "intro-ui-01", "title": "Окно: что где" })
        );
        assert_eq!(
            v["hint"],
            json!({ "title": "Меню", "text": "Вверху окна — меню." })
        );
        assert!(v["about"]
            .as_str()
            .unwrap()
            .starts_with("MixPilot Studio — звуковой редактор"));
        assert_eq!(
            v["messages"],
            json!([
                { "role": "user", "text": "Что такое меню?" },
                { "role": "assistant", "text": "Строка команд вверху окна." },
                { "role": "user", "text": "А где «Файл»?" },
            ])
        );
    }

    #[test]
    fn a_long_talk_sends_only_its_last_turns_and_still_starts_with_a_question() {
        let history: Vec<Turn> = (0..30)
            .map(|i| {
                if i % 2 == 0 {
                    turn(Speaker::Student, &format!("вопрос {i}"))
                } else {
                    turn(Speaker::Ai, &format!("ответ {i}"))
                }
            })
            .collect();
        let v = parsed(&record(&PLACE, &history, "ещё"));
        let messages = v["messages"].as_array().unwrap();
        assert_eq!(messages.len(), TURNS_SENT + 1);
        assert_eq!(messages[0], json!({ "role": "user", "text": "вопрос 18" }));
        // без последнего ответа (ИИ не ответил) разговор всё равно начинается с вопроса
        let v = parsed(&record(&PLACE, &history[..29], "ещё"));
        assert_eq!(v["messages"][0]["role"], "user");
        // огромные ответы: запись не выходит за предел, старое отпадает
        let huge: Vec<Turn> = (0..12)
            .map(|i| {
                if i % 2 == 0 {
                    turn(Speaker::Student, "вопрос")
                } else {
                    turn(Speaker::Ai, &"очень длинный ответ ".repeat(400))
                }
            })
            .collect();
        let body = record(&PLACE, &huge, "ещё");
        assert!(body.len() <= RECORD_MAX, "{}", body.len());
        let v = parsed(&body);
        let messages = v["messages"].as_array().unwrap();
        assert_eq!(messages[0]["role"], "user");
        assert!(messages[1]["text"].as_str().unwrap().chars().count() <= TURN_MAX + 1);
        assert_eq!(messages.last().unwrap()["text"], "ещё");
    }

    #[test]
    fn the_reference_names_every_command_with_its_keys_and_fits_the_site() {
        let text = about();
        for command in Command::ALL {
            let listed = MENUS.iter().any(|(_, commands, _)| commands.contains(&command));
            assert!(listed, "{command:?} нет ни в одном меню справки");
            assert!(text.contains(command.label()), "{command:?}");
            if let Some(keys) = command.shortcut_text() {
                assert!(
                    text.contains(&format!("{} ({keys})", command.label())),
                    "{command:?}"
                );
            }
        }
        assert!(text.contains("- Правка: Отменить (Ctrl+Z), Вернуть (Ctrl+Shift+Z)"));
        assert!(text.chars().count() <= ABOUT_MAX, "{}", text.chars().count());
    }

    #[test]
    fn questions_go_only_to_this_computer() {
        assert!(Target::parse("http://127.0.0.1:3150/api/editor/ask").is_ok());
        assert!(Target::parse("http://localhost:3150/api/editor/ask").is_ok());
        assert!(Target::parse("http://[::1]:3150/api/editor/ask").is_ok());
        let target = Target::parse("http://127.0.0.1/ask").unwrap();
        assert_eq!(target.addrs[0].port(), 80);
        for bad in [
            "https://127.0.0.1:3150/api/editor/ask",
            "http://192.0.2.1:3150/api/editor/ask",
            "http://user@127.0.0.1:3150/ask",
            "http://127.0.0.1:3150/a b",
            "127.0.0.1:3150/api/editor/ask",
            "http:///ask",
        ] {
            assert!(Target::parse(bad).is_err(), "{bad}");
        }
        assert!(from_env(&|_| None).is_none());
        assert!(from_env(&|_| Some("http://192.0.2.1/ask".into())).is_none());
        assert!(from_env(&|name| (name == ASK_URL_ENV).then(|| "http://127.0.0.1:1/ask".into())).is_some());
    }

    #[test]
    fn replies_of_mixpilot_are_read() {
        let body = r#"{"answer":"Дорожка — строка ленты.","offTopic":false}"#;
        // длина — по Content-Length: что пришло после тела, не читается
        let raw = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}лишнее",
            body.len()
        );
        assert_eq!(
            reply_of(raw.as_bytes()),
            Reply::Answer {
                text: "Дорожка — строка ленты.".into(),
                off_topic: false
            }
        );
        let body = r#"{"answer":"Этот вопрос не относится к теме звука.","offTopic":true}"#;
        let raw = format!(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n",
            body.len()
        );
        assert_eq!(
            reply_of(raw.as_bytes()),
            Reply::Answer {
                text: "Этот вопрос не относится к теме звука.".into(),
                off_topic: true
            }
        );
        let body =
            r#"{"error":"offline","message":"Нет интернета. Подключитесь к интернету и спросите ещё раз."}"#;
        let raw = format!(
            "HTTP/1.1 503 Service Unavailable\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        assert_eq!(
            reply_of(raw.as_bytes()),
            Reply::Failed("Нет интернета. Подключитесь к интернету и спросите ещё раз.".into())
        );
        for raw in [
            "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 5\r\n\r\noops!".to_string(),
            "HTTP/1.1 200 OK\r\nContent-Length: 13\r\n\r\n{\"answer\":\"\"}".to_string(),
            "мусор".to_string(),
        ] {
            assert_eq!(reply_of(raw.as_bytes()), Reply::Failed(NO_ANSWER.into()), "{raw}");
        }
    }

    /// Подставной MixPilot на свободном порту: принимает один вопрос, отдаёт запрос через канал
    /// и отвечает `reply` (`None` — закрывает соединение без ответа).
    fn fake_mixpilot(reply: Option<String>) -> (String, Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/api/editor/ask", listener.local_addr().unwrap());
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            let mut head = String::new();
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
                head.push_str(&line);
                if line == "\r\n" {
                    break;
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            tx.send(format!("{head}{}", String::from_utf8(body).unwrap()))
                .unwrap();
            if let Some(reply) = reply {
                let mut stream = stream;
                stream.write_all(reply.as_bytes()).unwrap();
            }
        });
        (url, rx)
    }

    #[test]
    fn a_question_goes_to_mixpilot_on_this_computer_and_the_answer_comes_back() {
        let body = r#"{"answer":"Соло — слушать только эту дорожку.","offTopic":false}"#;
        let (url, asked) = fake_mixpilot(Some(format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )));
        let transport = mixpilot(&url).unwrap();
        let record = record(&PLACE, &[], "Что такое соло?");
        let reply = send(&transport, record.clone(), || {}).recv().unwrap();
        assert_eq!(
            reply,
            Reply::Answer {
                text: "Соло — слушать только эту дорожку.".into(),
                off_topic: false
            }
        );
        let request = asked.recv().unwrap();
        assert!(
            request.starts_with("POST /api/editor/ask HTTP/1.1\r\n"),
            "{request}"
        );
        assert!(request.contains("Content-Type: application/json\r\n"));
        assert!(request.ends_with(&record));
    }

    #[test]
    fn without_mixpilot_the_student_is_told_to_open_it() {
        // порт, на котором никто не слушает
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let transport = mixpilot(&format!("http://127.0.0.1:{port}/api/editor/ask")).unwrap();
        assert_eq!(transport("{}"), Reply::Failed(NO_MIXPILOT.into()));
    }

    #[test]
    fn a_connection_closed_without_a_reply_is_no_answer() {
        let (url, asked) = fake_mixpilot(None);
        assert_eq!(mixpilot(&url).unwrap()("{}"), Reply::Failed(NO_ANSWER.into()));
        assert!(asked.recv().unwrap().ends_with("{}"));
    }
}
