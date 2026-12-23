//! Что присылает программа MixPilot: её состояние, урок, ход занятия и пульт.
//!
//! Типы повторяют то, что получает страница ученика в браузере (`app/ui/src/types.ts` программы
//! MixPilot). Поля, которых окно не знает, пропускаются, а недостающие берутся пустыми: так окно
//! переживает и программу новее себя, и программу старше.

use crate::course::{lenient, EditorLesson, EditorSession, ProjectState};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::Value;
use std::collections::BTreeMap;

/// `null` в поле, у которого есть значение по умолчанию, — то же, что поля нет.
fn or_default<'de, D, T>(from: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(from)?.unwrap_or_default())
}

/// Состояние программы: режим, связь с пультом и звуком, транспорт, версия.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Status {
    /// Пробный режим программы: пульт и звук ненастоящие.
    #[serde(deserialize_with = "or_default")]
    pub mock: bool,
    /// Режим занятий: `stand`, `home`, `editor` или `mock`; `None` — ещё не выбран.
    pub mode: Option<String>,
    /// Режимы, которые поставлены на этом компьютере.
    #[serde(deserialize_with = "or_default")]
    pub modes: Vec<String>,
    /// Занимаемся дома, без пульта (и в пробном режиме тоже).
    #[serde(deserialize_with = "or_default")]
    pub home: bool,
    /// Курс «Звукоредактор».
    #[serde(deserialize_with = "or_default")]
    pub editor: bool,
    /// Пульт на связи (дома — виртуальный пульт программы).
    #[serde(deserialize_with = "or_default")]
    pub mixer: bool,
    /// Плеер готов играть.
    #[serde(deserialize_with = "or_default")]
    pub player: bool,
    #[serde(deserialize_with = "or_default")]
    pub playing: bool,
    #[serde(deserialize_with = "or_default")]
    pub pos: f64,
    /// Своя программа звука: какая звуковая карта открыта или почему она не готова.
    pub audio: Option<Audio>,
    /// Кто считает звук дома: `native` — своя программа MixPilot, `browser` — страница в браузере.
    pub home_sound: Option<String>,
    /// В чём ученик работает в курсе «Звукоредактор»: `native` — MixPilot Studio, свой редактор,
    /// `reaper` — REAPER.
    pub editor_app: Option<String>,
    /// Чем стенд играет записи: `native` — свой плеер MixPilot, `reaper` — REAPER.
    pub stand_player: Option<String>,
    /// Урок, открытый в программе.
    pub lesson: Option<String>,
    /// Ход занятия: `ready`, `running`, `finished`.
    pub session: Option<String>,
    pub version: Option<String>,
    /// Порт, на котором программа ждёт браузер и окно.
    pub port: Option<u16>,
    /// Программа принимает фейдер в децибелах (`mixer-set-db`): окно может двигать фейдеры. У
    /// программы старше этого поля нет, и фейдеры в окне только показывают.
    #[serde(deserialize_with = "or_default")]
    pub mixer_set_db: bool,
    /// Программа присылает панель канала (`mixer-detail`): EQ, гейт, компрессор и посылы
    /// крутят в окне. У программы старше этого поля их крутят на странице `/mixer`.
    #[serde(deserialize_with = "or_default")]
    pub mixer_detail: bool,
    /// Программа присылает панели эффектов FX 1–4 (`mixer-detail` с `fx`): тип, пресет, ручки,
    /// темп. У программы старше этого поля эффекты крутят на странице `/mixer`.
    #[serde(deserialize_with = "or_default")]
    pub mixer_fx: bool,
    /// Программа присылает панель мастера (`mixer-detail` с `master`): EQ на 31 полосу и
    /// компрессор мастера. Есть, только когда мастер считает программа звука, которая это умеет.
    #[serde(deserialize_with = "or_default")]
    pub mixer_master: bool,
    /// Де-эссер каналов слышен: его считает программа звука дома. У программы старше этого поля его
    /// нет.
    #[serde(deserialize_with = "or_default")]
    pub mixer_deesser: bool,
    /// Вход через MChat (MixPilot 0.9.0 и новее): кто вошёл, кто входил раньше, идёт ли вход по
    /// коду. У программы старше поля нет, и ученик называет себя сам.
    pub account: Option<Account>,
    /// Журнал работы программы в MChat: уходит ли, видели ли предупреждение.
    pub journal: Option<Journal>,
    /// Очередь отправки в MChat: итоги уроков, которые ещё не ушли.
    pub outbox: Option<Outbox>,
    /// Итог последнего урока для MChat; `None` — урок шёл без входа или его ещё не было.
    pub result: Option<LessonResult>,
    /// Адреса этого компьютера в сети: по ним планшет открывает пульт.
    #[serde(deserialize_with = "or_default")]
    pub hosts: Vec<String>,
    /// Копия интерфейса Ui24R для планшета (порт 3001): есть ли она и сколько планшетов открыли.
    pub ui24: Option<Ui24>,
    /// Обновление программы.
    pub update: Option<Update>,
    /// Записи уроков по сети.
    pub media: Option<Media>,
    /// Прямое подключение планшета: точка доступа Windows.
    pub hotspot: Option<Hotspot>,
    /// Сколько окон ученика сейчас открыто: это окно, страницы ученика в браузере. Нет поля —
    /// программа старая и окна не считает.
    pub windows: Option<u32>,
    /// Адрес пульта Ui24R стенда, как он записан в настройках программы.
    pub mixer_host: Option<String>,
    /// Стенд: записи играют, а пульт не получает звук с компьютера по USB. `None` — всё в
    /// порядке.
    pub usb_silent: Option<UsbSilent>,
    /// Действия преподавателя закрыты PIN-кодом (config.json программы: `teacherPin`). Самого кода
    /// окно не знает: его вводят, и программа сверяет.
    #[serde(deserialize_with = "or_default")]
    pub teacher_pin: bool,
    /// Курс «Звукоредактор» в MixPilot Studio: где программа редактора и есть ли она.
    pub editor_exe: Option<EditorExe>,
    /// Последнее окно MixPilot Studio, которое открыла программа: урок, ученик, закрыто ли.
    pub editor_run: Option<EditorRun>,
    /// Курс «Звукоредактор» в REAPER: инспектор проекта внутри REAPER, который пишет снимки
    /// проекта для проверок.
    pub inspector: Option<Inspector>,
}

/// Программа MixPilot Studio, своего редактора MixPilot.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct EditorExe {
    #[serde(deserialize_with = "or_default")]
    pub path: String,
    #[serde(deserialize_with = "or_default")]
    pub found: bool,
}

/// Окно MixPilot Studio с уроком, которое открыла программа.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EditorRun {
    #[serde(deserialize_with = "or_default")]
    pub lesson_id: String,
    #[serde(deserialize_with = "or_default")]
    pub title: String,
    #[serde(deserialize_with = "or_default")]
    pub student: String,
    #[serde(deserialize_with = "or_default")]
    pub regime: String,
    /// Когда окно открылось, мс с 1970 года.
    #[serde(deserialize_with = "or_default")]
    pub started_at: f64,
    /// Когда окно закрыли; `None` — оно открыто.
    pub exited_at: Option<f64>,
    pub exit_code: Option<i64>,
    /// Программа редактора не запустилась: почему.
    pub error: Option<String>,
}

impl EditorRun {
    /// Окно MixPilot Studio с уроком открыто сейчас.
    pub fn open(&self) -> bool {
        self.exited_at.is_none() && self.error.is_none()
    }
}

/// Инспектор проекта в REAPER: пишет ли он снимки и как давно писал последний.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Inspector {
    /// Файл снимка.
    pub file: Option<String>,
    /// Секунд с последнего снимка; `None` — снимка нет (программа шлёт `Infinity`, а в JSON
    /// это `null`).
    pub age_seconds: Option<f64>,
    /// Инспектор жив: снимок свежий.
    #[serde(deserialize_with = "or_default")]
    pub alive: bool,
    pub seq: Option<u64>,
    /// Версия REAPER.
    pub reaper: Option<String>,
    /// Сколько миллисекунд собирался последний снимок.
    pub build_ms: Option<f64>,
    pub error: Option<String>,
}

/// Стенд: Ui24R перестал получать звук с компьютера по USB. Так бывает после сброса USB, и
/// помогает только выключить пульт по питанию.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct UsbSilent {
    /// С какого времени, мс от 1970 года по часам компьютера.
    #[serde(deserialize_with = "or_default")]
    pub since: f64,
    /// Сколько входов пульта должны звучать.
    #[serde(deserialize_with = "or_default")]
    pub channels: u32,
    /// Место записи, секунды.
    #[serde(deserialize_with = "or_default")]
    pub pos: f64,
}

/// Копия интерфейса Ui24R для планшета.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Ui24 {
    #[serde(deserialize_with = "or_default")]
    pub port: u16,
    #[serde(deserialize_with = "or_default")]
    pub ready: bool,
    #[serde(deserialize_with = "or_default")]
    pub clients: u32,
}

/// Обновление программы.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Update {
    /// Адрес обновлений задан.
    #[serde(deserialize_with = "or_default")]
    pub enabled: bool,
    #[serde(deserialize_with = "or_default")]
    pub current: String,
    pub latest: Option<String>,
    /// Есть версия новее этой.
    #[serde(deserialize_with = "or_default")]
    pub available: bool,
    /// Что нового.
    pub notes: Option<String>,
    /// Страница загрузки.
    pub page: Option<String>,
    /// Размер установщика, байт.
    pub size: Option<f64>,
    /// `idle`, `checking`, `downloading`, `starting` (Windows спрашивает разрешение), `installing`,
    /// `error`.
    #[serde(deserialize_with = "or_default")]
    pub phase: String,
    /// Сколько скачано, от 0 до 1.
    #[serde(deserialize_with = "or_default")]
    pub progress: f64,
    pub error: Option<String>,
}

impl Update {
    /// Установщик скачивается или ставится: второй раз не нажать.
    pub fn busy(&self) -> bool {
        matches!(self.phase.as_str(), "downloading" | "starting" | "installing")
    }
}

/// Записи уроков по сети: чего не хватает на диске и как идёт скачивание.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Media {
    /// Адрес записей задан.
    #[serde(deserialize_with = "or_default")]
    pub enabled: bool,
    #[serde(deserialize_with = "or_default")]
    pub missing: Vec<MissingGroup>,
    #[serde(deserialize_with = "or_default")]
    pub missing_files: u32,
    #[serde(deserialize_with = "or_default")]
    pub missing_bytes: f64,
    /// `idle`, `checking`, `downloading`, `error`.
    #[serde(deserialize_with = "or_default")]
    pub phase: String,
    #[serde(deserialize_with = "or_default")]
    pub done_bytes: f64,
    #[serde(deserialize_with = "or_default")]
    pub need_bytes: f64,
    /// Что качается сейчас.
    pub current: Option<String>,
    pub error: Option<String>,
    /// Скорость, байт/с.
    pub speed: Option<f64>,
    /// Связь рвалась: что программа делает.
    pub retry: Option<String>,
}

/// Группа записей, которой не хватает: песня или материалы урока.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MissingGroup {
    #[serde(deserialize_with = "or_default")]
    pub group: String,
    #[serde(deserialize_with = "or_default")]
    pub bytes: f64,
}

/// Прямое подключение планшета: точка доступа Windows.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Hotspot {
    /// Включать умеем (Windows).
    #[serde(deserialize_with = "or_default")]
    pub supported: bool,
    /// `off`, `starting`, `on`, `stopping`, `error`.
    #[serde(deserialize_with = "or_default")]
    pub phase: String,
    /// Точку доступа включили из MixPilot.
    #[serde(deserialize_with = "or_default")]
    pub wanted: bool,
    /// Её включил MixPilot и выключит, когда программа закроется.
    #[serde(deserialize_with = "or_default")]
    pub owned: bool,
    pub ssid: Option<String>,
    pub passphrase: Option<String>,
    /// Строка QR-кода «подключиться к этой сети Wi-Fi».
    pub wifi_qr: Option<String>,
    /// Адрес компьютера в сети точки доступа.
    pub host: Option<String>,
    /// Сколько устройств подключено.
    #[serde(deserialize_with = "or_default")]
    pub clients: u32,
    /// Через точку доступа раздаётся и интернет.
    #[serde(deserialize_with = "or_default")]
    pub internet: bool,
    /// Почему не включилась: `no-network`, `wifi-off`, `no-wifi`, `policy`, `powershell`, `unknown`.
    pub problem: Option<String>,
    pub error: Option<String>,
    /// Подробности для преподавателя.
    pub detail: Option<String>,
    /// Адаптер-заглушка стоит.
    pub loopback: Option<bool>,
    /// Брандмауэр: `ok`, `blocked`, `unknown`.
    pub firewall: Option<String>,
    /// Идёт «Подготовить компьютер».
    #[serde(deserialize_with = "or_default")]
    pub preparing: bool,
    /// Итог последней подготовки.
    pub prepared: Option<String>,
    /// Раздача адресов: `ok` или `broken`.
    pub dhcp: Option<String>,
    pub dhcp_why: Option<String>,
    /// Включённые VPN.
    #[serde(deserialize_with = "or_default")]
    pub vpn: Vec<String>,
    /// Что ещё может мешать: сторонние файрволы.
    #[serde(deserialize_with = "or_default")]
    pub blockers: Vec<String>,
    /// Подключилось устройство без адреса.
    #[serde(deserialize_with = "or_default")]
    pub orphan: bool,
    /// Адрес компьютера — запасной 169.254.…
    #[serde(deserialize_with = "or_default")]
    pub link_local: bool,
}

/// Строка самопроверки: что проверили и что вышло.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct CheckItem {
    #[serde(deserialize_with = "or_default")]
    pub id: String,
    /// Раздел: «Пульт», «Плеер», «Звук», «Уроки», «Приложение»…
    #[serde(deserialize_with = "or_default")]
    pub group: String,
    #[serde(deserialize_with = "or_default")]
    pub title: String,
    /// `ok`, `warn`, `fail`, `skip`.
    #[serde(deserialize_with = "or_default")]
    pub status: String,
    #[serde(deserialize_with = "or_default")]
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub advice: Option<String>,
}

/// Итог самопроверки программы.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CheckResult {
    /// Когда (ISO).
    #[serde(deserialize_with = "or_default")]
    pub at: String,
    /// Сколько шла, мс.
    #[serde(deserialize_with = "or_default")]
    pub ms: f64,
    #[serde(deserialize_with = "or_default")]
    pub items: Vec<CheckItem>,
}

/// Что уйдёт вместе с обращением: журнал, логи, итог проверки.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct IssueDraft {
    #[serde(deserialize_with = "or_default")]
    pub files: Vec<IssueFile>,
    /// Адрес MChat задан: обращение можно отправить.
    #[serde(deserialize_with = "or_default")]
    pub enabled: bool,
}

/// Файл, который можно приложить к обращению.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct IssueFile {
    /// `journal`, `log` или `selfcheck`.
    #[serde(deserialize_with = "or_default")]
    pub key: String,
    #[serde(deserialize_with = "or_default")]
    pub name: String,
    #[serde(deserialize_with = "or_default")]
    pub bytes: f64,
}

/// Что с отправленным обращением.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct IssueState {
    /// `queued`, `sent`, `failed`, `unknown`.
    #[serde(deserialize_with = "or_default")]
    pub state: String,
    /// Номер обращения в MChat.
    pub number: Option<u64>,
    #[serde(deserialize_with = "or_default")]
    pub files_sent: u32,
    #[serde(deserialize_with = "or_default")]
    pub files_total: u32,
    /// Файлы, которые не ушли, и почему.
    #[serde(deserialize_with = "or_default")]
    pub skipped: Vec<Skipped>,
    pub error: Option<String>,
    /// Очередь отправки в MChat: почему сейчас не уходит.
    pub outbox: Option<Outbox>,
}

/// Файл обращения, который не ушёл.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Skipped {
    #[serde(deserialize_with = "or_default")]
    pub name: String,
    #[serde(deserialize_with = "or_default")]
    pub why: String,
}

/// Настройка с первого экрана, которую программа запоминает в своём config.json: на странице
/// ученика это выборы «Дома звук считает», «На стенде записи играет» и «В курсе «Звукоредактор»
/// работаем».
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Setting {
    /// Кто считает звук дома: `native` — своя программа MixPilot, `browser` — браузер.
    HomeSound,
    /// Чем стенд играет записи: `native` — свой плеер MixPilot, `reaper` — REAPER.
    StandPlayer,
    /// В чём работать в курсе «Звукоредактор»: `native` — MixPilot Studio, `reaper` — REAPER.
    EditorApp,
}

impl Setting {
    /// Куда программа принимает эту настройку.
    pub fn path(self) -> &'static str {
        match self {
            Setting::HomeSound => "/api/home-settings",
            Setting::StandPlayer => "/api/stand-settings",
            Setting::EditorApp => "/api/editor-settings",
        }
    }

    /// Имя настройки в запросе и в состоянии программы.
    pub fn key(self) -> &'static str {
        match self {
            Setting::HomeSound => "homeSound",
            Setting::StandPlayer => "standPlayer",
            Setting::EditorApp => "editorApp",
        }
    }
}

impl Status {
    /// Что сейчас выбрано в настройке. Без выбора программа считает так же, как её страница:
    /// звук — браузер, плеер стенда и редактор — REAPER.
    pub fn setting(&self, setting: Setting) -> &str {
        let (value, native, otherwise) = match setting {
            Setting::HomeSound => (&self.home_sound, "native", "browser"),
            Setting::StandPlayer => (&self.stand_player, "native", "reaper"),
            Setting::EditorApp => (&self.editor_app, "native", "reaper"),
        };
        if value.as_deref() == Some(native) {
            native
        } else {
            otherwise
        }
    }

    /// Дома звук считает своя программа MixPilot: окну ученика больше ничего не нужно.
    pub fn native_sound(&self) -> bool {
        self.home_sound.as_deref() == Some("native")
    }

    /// Занимаемся со стендом: настоящий пульт Ui24R, записи играет свой плеер MixPilot или
    /// REAPER. Пробный режим со стендом (пульт и плеер ненастоящие) — тоже стенд.
    pub fn stand(&self) -> bool {
        self.mode.is_some() && !self.home && !self.editor
    }

    /// Записи стенда играет свой плеер MixPilot, а не REAPER: у программы есть его звуковая
    /// карта (или слова, почему она не открылась).
    pub fn own_player(&self) -> bool {
        self.audio.is_some()
    }

    /// Курс «Звукоредактор» идёт в MixPilot Studio, своём редакторе MixPilot, а не в REAPER.
    pub fn own_editor(&self) -> bool {
        self.editor_app.as_deref() == Some("native")
    }

    /// Окно MixPilot Studio с уроком открыто сейчас.
    pub fn editor_open(&self) -> bool {
        self.editor_run.as_ref().is_some_and(EditorRun::open)
    }

    /// Вход через MChat обязателен, а никто не вошёл: дальше экрана входа программа не пускает.
    pub fn needs_sign_in(&self) -> bool {
        self.account
            .as_ref()
            .is_some_and(|a| a.required && a.active.is_none())
    }

    /// Вход через MChat, если он нужен в этом запуске программы (не нужен он только в пробном
    /// режиме без адреса MChat).
    pub fn sign_in(&self) -> Option<&Account> {
        self.account.as_ref().filter(|a| a.required)
    }

    /// Ученик, который вошёл через MChat; `None` — никто не вошёл или вход не нужен.
    pub fn signed_in(&self) -> Option<&Person> {
        self.sign_in().and_then(|a| a.active.as_ref())
    }
}

/// Вход через MChat. Токенов здесь нет: окно знает только, кто вошёл.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Account {
    /// Без входа урок не начнётся.
    #[serde(deserialize_with = "or_default")]
    pub required: bool,
    /// Адрес MChat задан: войти можно.
    #[serde(deserialize_with = "or_default")]
    pub enabled: bool,
    /// Сайт для подписи: «mchat-ai.com».
    pub site: Option<String>,
    /// Кто вошёл.
    pub active: Option<Person>,
    /// Кто входил на этом компьютере, недавние первыми.
    #[serde(deserialize_with = "or_default")]
    pub profiles: Vec<Profile>,
    /// Вход по коду.
    #[serde(deserialize_with = "or_default")]
    pub link: Link,
    /// Задания из курсов вошедшего: номер изменения и спрашивают ли сайт сейчас. Сами задания —
    /// отдельным запросом.
    pub courses: Option<CoursesState>,
}

/// Ученик, который вошёл.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Person {
    #[serde(deserialize_with = "or_default")]
    pub user_id: String,
    #[serde(deserialize_with = "or_default")]
    pub display_name: String,
    pub username: Option<String>,
}

/// Ученик, который уже входил на этом компьютере.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Profile {
    #[serde(deserialize_with = "or_default")]
    pub user_id: String,
    #[serde(deserialize_with = "or_default")]
    pub display_name: String,
    pub username: Option<String>,
    /// Компьютер подключён к ученику; `false` — его отключили на сайте, нужен вход заново.
    #[serde(deserialize_with = "or_default")]
    pub linked: bool,
}

/// Вход по коду: код на экране, ученик подтверждает его со своего телефона.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Link {
    /// `idle` — входа никто не просил; `starting` — просим код у сайта; `waiting` — код на
    /// экране; `denied` — на сайте нажали «Это не я»; `expired` — код истёк; `closed` — раздел
    /// «Обучение» закрыт; `error` — сайт отказал.
    #[serde(deserialize_with = "or_default")]
    pub phase: String,
    /// «1234-5678».
    pub code: Option<String>,
    /// Адрес для QR-кода.
    pub url: Option<String>,
    /// Где код вводят руками.
    pub manual_url: Option<String>,
    /// Когда код истечёт, мс с 1970 года.
    pub expires_at: Option<f64>,
    /// Почему не вышло или почему ждём дольше обычного.
    pub note: Option<String>,
}

/// Задания из курсов: что о них известно.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct CoursesState {
    /// Номер изменения: сменился — задания пора перечитать.
    #[serde(deserialize_with = "or_default")]
    pub rev: u64,
    /// Сайт спрашивают сейчас.
    #[serde(deserialize_with = "or_default")]
    pub checking: bool,
    /// Сайт о них уже ответил в этом запуске программы.
    #[serde(deserialize_with = "or_default")]
    pub known: bool,
}

/// Журнал работы программы в MChat.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Journal {
    /// Есть адрес MChat.
    #[serde(deserialize_with = "or_default")]
    pub enabled: bool,
    /// Человек не против: журнал уходит.
    #[serde(deserialize_with = "or_default")]
    pub on: bool,
    /// Предупреждение об отправке уже видели.
    #[serde(deserialize_with = "or_default")]
    pub notice_seen: bool,
    /// Когда журнал ушёл в последний раз (ISO).
    pub last_sent_at: Option<String>,
    /// Почему сейчас не уходит.
    pub error: Option<String>,
}

/// Очередь отправки в MChat.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Outbox {
    #[serde(deserialize_with = "or_default")]
    pub enabled: bool,
    /// Лежат в очереди.
    #[serde(deserialize_with = "or_default")]
    pub pending: u32,
    /// Из них ждут входа ученика.
    #[serde(deserialize_with = "or_default")]
    pub waiting: u32,
    /// Почему сейчас не отправляется.
    pub error: Option<String>,
}

/// Итог урока для MChat.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LessonResult {
    /// `queued` — в очереди, `sent` — принят сайтом, `failed` — не собран или сайт отказал.
    #[serde(deserialize_with = "or_default")]
    pub state: String,
    pub error: Option<String>,
    /// В очереди и ждёт входа: компьютер отключили от ученика на сайте.
    #[serde(deserialize_with = "or_default")]
    pub needs_sign_in: bool,
    /// Сайт засчитал практику.
    pub credited: Option<Credited>,
}

/// Что засчитал сайт: сколько уроков курсов закрылось и сколько курсов пройдено целиком.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Credited {
    #[serde(deserialize_with = "or_default")]
    pub lessons: u32,
    #[serde(deserialize_with = "or_default")]
    pub courses: u32,
}

/// Задания из курсов MChat (`GET /api/account/courses`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CoursesReply {
    /// Чьи это задания.
    pub user_id: Option<String>,
    /// `None` — сайт в этом запуске о них ещё не ответил.
    pub list: Option<Vec<Course>>,
    /// Когда сайт ответил, мс с 1970 года.
    pub at: Option<f64>,
}

/// Курс с практикой в MixPilot.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Course {
    #[serde(deserialize_with = "or_default")]
    pub id: String,
    #[serde(deserialize_with = "or_default")]
    pub title: String,
    /// Страница курса на сайте.
    pub url: Option<String>,
    /// Курс пройден целиком.
    #[serde(deserialize_with = "or_default")]
    pub completed: bool,
    #[serde(deserialize_with = "or_default")]
    pub progress: Progress,
    /// Задания по порядку курса.
    #[serde(deserialize_with = "or_default")]
    pub practice: Vec<CourseTask>,
}

/// Прогресс курса, как его считает сайт.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Progress {
    #[serde(deserialize_with = "or_default")]
    pub done: u32,
    #[serde(deserialize_with = "or_default")]
    pub total: u32,
    #[serde(deserialize_with = "or_default")]
    pub percent: f64,
}

/// Задание курса: пройти урок MixPilot.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CourseTask {
    /// Урок MixPilot.
    #[serde(deserialize_with = "or_default")]
    pub lesson: String,
    /// Название урока по каталогу сайта.
    pub title: Option<String>,
    /// Урок курса на сайте.
    #[serde(deserialize_with = "or_default")]
    pub course_lesson: CourseLesson,
    /// `passed` — сдано, `open` — можно проходить, `locked` — урок курса ещё закрыт.
    #[serde(deserialize_with = "or_default")]
    pub state: String,
    /// Когда сдано (ISO).
    pub passed_at: Option<String>,
}

/// Урок курса на сайте.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CourseLesson {
    #[serde(deserialize_with = "or_default")]
    pub id: String,
    #[serde(deserialize_with = "or_default")]
    pub title: String,
    pub url: Option<String>,
}

/// Своя программа звука MixPilot.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Audio {
    #[serde(deserialize_with = "or_default")]
    pub ready: bool,
    pub device: Option<String>,
    pub version: Option<String>,
    pub problem: Option<String>,
}

/// Урок из списка уроков (`/api/lessons`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LessonListItem {
    #[serde(deserialize_with = "or_default")]
    pub id: String,
    #[serde(deserialize_with = "or_default")]
    pub title: String,
    /// `operator` — урок звукооператора, `editor` — урок курса «Звукоредактор».
    pub kind: Option<String>,
    /// Урок не читается: что в нём не так.
    pub error: Option<String>,
    /// Курс «Звукоредактор»: модуль курса, «1. Монтаж».
    pub module: Option<String>,
    /// Курс «Звукоредактор» в REAPER: эталон преподавателя записан.
    #[serde(deserialize_with = "or_default")]
    pub reference: bool,
    /// Курс «Звукоредактор» в MixPilot Studio: решение преподавателя записано.
    #[serde(rename = "ownReference", deserialize_with = "or_default")]
    pub own_reference: bool,
}

impl LessonListItem {
    /// Урок звукооператора: дома и на стенде.
    pub fn for_operator(&self) -> bool {
        self.kind.as_deref() != Some("editor")
    }

    /// Урок курса «Звукоредактор».
    pub fn for_editor(&self) -> bool {
        !self.for_operator()
    }

    /// Название в списке уроков: у курса «Звукоредактор» — с модулем, как на странице ученика.
    pub fn full_title(&self) -> String {
        match self.module.as_deref().filter(|m| !m.is_empty()) {
            Some(module) => format!("{module} · {}", self.title),
            None => self.title.clone(),
        }
    }
}

/// Открытый урок звукооператора: шаги по времени песни, маркеры, видео.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Lesson {
    /// `editor` у урока курса «Звукоредактор»; у урока звукооператора поля нет.
    pub kind: Option<String>,
    #[serde(deserialize_with = "or_default")]
    pub id: String,
    #[serde(deserialize_with = "or_default")]
    pub title: String,
    #[serde(deserialize_with = "or_default")]
    pub description: String,
    /// Длина записи урока, секунды.
    #[serde(deserialize_with = "or_default")]
    pub duration: f64,
    pub video: Option<Video>,
    #[serde(deserialize_with = "or_default")]
    pub steps: Vec<LessonStep>,
    #[serde(deserialize_with = "or_default")]
    pub markers: Vec<Marker>,
}

/// Видео урока: где оно стоит на ленте песни.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Video {
    /// С какой секунды песни видео начинается.
    #[serde(deserialize_with = "or_default")]
    pub position: f64,
    /// Сколько секунд видео пропущено в начале.
    #[serde(deserialize_with = "or_default")]
    pub soffs: f64,
    #[serde(deserialize_with = "or_default")]
    pub url: String,
}

/// Шаг урока на ленте песни.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LessonStep {
    #[serde(deserialize_with = "or_default")]
    pub id: String,
    #[serde(deserialize_with = "or_default")]
    pub title: String,
    #[serde(deserialize_with = "or_default")]
    pub from: f64,
    #[serde(deserialize_with = "or_default")]
    pub to: f64,
}

/// Маркер или регион проекта.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Marker {
    #[serde(deserialize_with = "or_default")]
    pub name: String,
    #[serde(deserialize_with = "or_default")]
    pub pos: f64,
    pub end: Option<f64>,
    #[serde(deserialize_with = "or_default")]
    pub is_region: bool,
}

/// Ход занятия: позиция, шаги и проверки.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Session {
    #[serde(deserialize_with = "or_default")]
    pub student: String,
    #[serde(deserialize_with = "or_default")]
    pub lesson_id: String,
    #[serde(deserialize_with = "or_default")]
    pub lesson_title: String,
    /// `editor` у урока курса «Звукоредактор».
    #[serde(deserialize_with = "or_default")]
    pub mode: String,
    /// `ready`, `running` или `finished`.
    #[serde(deserialize_with = "or_default")]
    pub status: String,
    #[serde(deserialize_with = "or_default")]
    pub pos: f64,
    #[serde(deserialize_with = "or_default")]
    pub playing: bool,
    /// Транспорт хоть раз запускали: до этого окно подсказывает нажать «Старт».
    #[serde(deserialize_with = "or_default")]
    pub ever_played: bool,
    /// Запись доиграла до конца, урок ещё не закончен.
    #[serde(deserialize_with = "or_default")]
    pub at_end: bool,
    /// Пульт поставили в стартовое состояние урока.
    #[serde(deserialize_with = "or_default")]
    pub start_applied: bool,
    #[serde(deserialize_with = "or_default")]
    pub duration: f64,
    /// Шаг, который идёт сейчас; −1 — позиция вне шагов.
    #[serde(deserialize_with = "or_default")]
    pub active_step: i64,
    #[serde(deserialize_with = "or_default")]
    pub steps: Vec<SessionStep>,
    #[serde(deserialize_with = "or_default")]
    pub checks: Vec<Check>,
    /// Где лежит отчёт закончившегося урока.
    pub report_file: Option<String>,
    /// Урок курса «Звукоредактор» в REAPER: его ход целиком (шаги с заданиями, проверки,
    /// результат, тест). У урока звукооператора — `None`.
    #[serde(skip)]
    pub editor: Option<Box<EditorSession>>,
}

impl Session {
    pub fn running(&self) -> bool {
        self.status == "running"
    }

    pub fn finished(&self) -> bool {
        self.status == "finished"
    }

    /// Урок курса «Звукоредактор».
    pub fn for_editor(&self) -> bool {
        self.mode == "editor"
    }

    /// Проверки шага.
    pub fn checks_of<'a>(&'a self, step: &'a str) -> impl Iterator<Item = &'a Check> + 'a {
        self.checks.iter().filter(move |c| c.step_id == step)
    }

    /// Итог шага по его проверкам: как раскрасить шаг на полосе урока.
    pub fn verdict(&self, step: &str) -> Option<CheckStatus> {
        let statuses: Vec<CheckStatus> = self.checks_of(step).map(|c| c.status).collect();
        if statuses.is_empty() {
            return None;
        }
        let all = |pred: fn(CheckStatus) -> bool| statuses.iter().all(|s| pred(*s));
        if statuses.contains(&CheckStatus::Fail) {
            Some(CheckStatus::Fail)
        } else if statuses.contains(&CheckStatus::Warn) {
            Some(CheckStatus::Warn)
        } else if all(|s| s == CheckStatus::Skipped) {
            Some(CheckStatus::Skipped)
        } else if all(|s| matches!(s, CheckStatus::Ok | CheckStatus::Skipped)) {
            Some(CheckStatus::Ok)
        } else {
            None
        }
    }
}

/// Шаг занятия.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SessionStep {
    #[serde(deserialize_with = "or_default")]
    pub id: String,
    #[serde(deserialize_with = "or_default")]
    pub title: String,
    #[serde(deserialize_with = "or_default")]
    pub text: String,
    #[serde(deserialize_with = "or_default")]
    pub from: f64,
    #[serde(deserialize_with = "or_default")]
    pub to: f64,
    /// Какой раз шаг проходят: перемотали назад — попытка вторая.
    #[serde(deserialize_with = "or_default")]
    pub attempt: u32,
}

/// Чем кончилась проверка.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckStatus {
    /// Шаг ещё не начался.
    #[default]
    Pending,
    /// Шаг идёт, программа смотрит.
    Watching,
    Ok,
    Fail,
    Warn,
    /// Шаг пропустили перемоткой.
    Skipped,
    /// Программа прислала то, чего окно не знает.
    #[serde(other)]
    Unknown,
}

/// Проверка шага.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Check {
    #[serde(deserialize_with = "or_default")]
    pub id: String,
    #[serde(deserialize_with = "or_default")]
    pub step_id: String,
    /// `hard` — обязательная, `soft` — мягкая.
    #[serde(deserialize_with = "or_default")]
    pub severity: String,
    #[serde(deserialize_with = "or_default")]
    pub message: String,
    /// Файл теории, который стоит открыть, если проверка не прошла.
    pub theory: Option<String>,
    /// Чего ждём.
    #[serde(deserialize_with = "or_default")]
    pub target: String,
    #[serde(deserialize_with = "or_default")]
    pub status: CheckStatus,
    /// Что есть сейчас.
    #[serde(deserialize_with = "or_default")]
    pub value: String,
    #[serde(deserialize_with = "or_default")]
    pub detail: String,
    /// Вид проверки: `fader`, `reaction` и другие.
    #[serde(rename = "type", deserialize_with = "or_default")]
    pub kind: String,
    /// Время реакции, с (у проверки `reaction`).
    pub reaction: Option<f64>,
    /// Когда проверка решилась, с от начала записи.
    pub decided_at: Option<f64>,
}

impl Check {
    pub fn soft(&self) -> bool {
        self.severity == "soft"
    }
}

/// Сводка закончившегося урока, как её пишет программа рядом с отчётом (`GET /api/report/summary`):
/// сколько раз трогали пульт, уровни по метрам и пульт в конце урока. Шаги и проверки окно
/// берёт из хода урока.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Summary {
    /// Движений на пульте за урок.
    #[serde(deserialize_with = "or_default")]
    pub changes: u32,
    pub stand: Option<StandSnapshot>,
}

/// Пульт в конце урока: каналы урока, возвраты эффектов, мастер — и сколько раз ученик трогал
/// каждый.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct StandSnapshot {
    #[serde(deserialize_with = "or_default")]
    pub channels: Vec<SnapshotChannel>,
    #[serde(deserialize_with = "or_default")]
    pub fx: Vec<SnapshotFx>,
    #[serde(deserialize_with = "or_default")]
    pub master: SnapshotMaster,
    /// Уровни за урок по метрам; нет метров — `None`.
    pub levels: Option<Levels>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct SnapshotChannel {
    #[serde(deserialize_with = "or_default")]
    pub index: u32,
    #[serde(deserialize_with = "or_default")]
    pub name: String,
    /// Фейдер, дБ.
    #[serde(deserialize_with = "level")]
    pub fader: f64,
    #[serde(deserialize_with = "or_default")]
    pub mute: bool,
    /// HPF, Гц; 0 — выключен.
    #[serde(deserialize_with = "or_default")]
    pub hpf: f64,
    /// Гейн, дБ; `None` — у канала его нет.
    pub gain: Option<f64>,
    #[serde(deserialize_with = "or_default")]
    pub changes: u32,
}

impl Default for SnapshotChannel {
    fn default() -> Self {
        SnapshotChannel {
            index: 0,
            name: String::new(),
            fader: SILENCE_DB,
            mute: false,
            hpf: 0.0,
            gain: None,
            changes: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct SnapshotFx {
    #[serde(deserialize_with = "or_default")]
    pub index: u32,
    #[serde(deserialize_with = "or_default")]
    pub preset: String,
    #[serde(deserialize_with = "level")]
    pub fader: f64,
    #[serde(deserialize_with = "or_default")]
    pub mute: bool,
    #[serde(deserialize_with = "or_default")]
    pub changes: u32,
}

impl Default for SnapshotFx {
    fn default() -> Self {
        SnapshotFx {
            index: 0,
            preset: String::new(),
            fader: SILENCE_DB,
            mute: false,
            changes: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct SnapshotMaster {
    #[serde(deserialize_with = "level")]
    pub fader: f64,
    #[serde(deserialize_with = "or_default")]
    pub changes: u32,
}

impl Default for SnapshotMaster {
    fn default() -> Self {
        SnapshotMaster {
            fader: SILENCE_DB,
            changes: 0,
        }
    }
}

/// Уровни за урок по метрам: входы урока и мастер.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Levels {
    #[serde(deserialize_with = "or_default")]
    pub channels: Vec<LevelRow>,
    #[serde(deserialize_with = "or_default")]
    pub master: LevelRow,
}

/// Уровень одного входа за урок: пик и среднее при сигнале (дБFS), сколько раз клиповал.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct LevelRow {
    #[serde(deserialize_with = "or_default")]
    pub name: String,
    #[serde(deserialize_with = "level")]
    pub peak: f64,
    #[serde(deserialize_with = "level")]
    pub avg: f64,
    #[serde(deserialize_with = "or_default")]
    pub clips: u32,
    /// Сигнал за урок вообще был.
    #[serde(deserialize_with = "or_default")]
    pub signal: bool,
}

impl Default for LevelRow {
    fn default() -> Self {
        LevelRow {
            name: String::new(),
            peak: SILENCE_DB,
            avg: SILENCE_DB,
            clips: 0,
            signal: false,
        }
    }
}

impl LevelRow {
    /// Совет по уровню, как в отчёте: перегруз — убавить гейн, тихо — прибавить.
    pub fn advice(&self) -> Option<&'static str> {
        if self.clips > 0 {
            Some("перегруз — убавить гейн")
        } else if self.signal && self.avg < -30.0 {
            Some("тихо — прибавить гейн")
        } else {
            None
        }
    }
}

/// −∞ дБ в сообщениях программы: в JSON нет бесконечности, программа пишет −200.
pub const SILENCE_DB: f64 = -200.0;

/// Уровень в дБ; `null` — тишина.
fn level<'de, D: Deserializer<'de>>(from: D) -> Result<f64, D::Error> {
    Ok(Option::<f64>::deserialize(from)?.unwrap_or(SILENCE_DB))
}

/// Пульт урока, как его видит страница ученика: каналы урока, возвраты эффектов, мастер. Дома
/// это виртуальный пульт программы.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Mirror {
    #[serde(deserialize_with = "or_default")]
    pub master: MasterStrip,
    #[serde(deserialize_with = "or_default")]
    pub fx: Vec<FxStrip>,
    #[serde(deserialize_with = "or_default")]
    pub channels: Vec<ChannelStrip>,
}

/// Мастер: фейдер и метр после него, дБ (метр — дБFS).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct MasterStrip {
    #[serde(deserialize_with = "level")]
    pub fader: f64,
    #[serde(deserialize_with = "or_default")]
    pub mute: bool,
    #[serde(deserialize_with = "level")]
    pub meter: f64,
    /// Пик за последние 3 с.
    #[serde(deserialize_with = "level")]
    pub peak: f64,
    #[serde(deserialize_with = "or_default")]
    pub clip: bool,
    /// Уровень до EQ и компрессора мастера, дБFS.
    #[serde(deserialize_with = "level")]
    pub pre: f64,
    /// Сжатие компрессора мастера сейчас, доля 0…1 (×20 дБ).
    #[serde(deserialize_with = "or_default")]
    pub gr: f64,
    /// EQ мастера включён и что-то меняет.
    #[serde(deserialize_with = "or_default")]
    pub eq: bool,
    /// Компрессор мастера включён.
    #[serde(deserialize_with = "or_default")]
    pub comp: bool,
}

impl Default for MasterStrip {
    fn default() -> MasterStrip {
        MasterStrip {
            fader: SILENCE_DB,
            mute: false,
            meter: SILENCE_DB,
            peak: SILENCE_DB,
            clip: false,
            pre: SILENCE_DB,
            gr: 0.0,
            eq: false,
            comp: false,
        }
    }
}

/// Возврат эффекта: FX 1–4 пульта.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct FxStrip {
    /// Номер эффекта на пульте, с единицы.
    #[serde(deserialize_with = "or_default")]
    pub index: u32,
    /// Пресет эффекта, как он назван на пульте.
    #[serde(deserialize_with = "or_default")]
    pub preset: String,
    /// Вид эффекта словами: «реверб», «дилей»…
    #[serde(rename = "type", deserialize_with = "or_default")]
    pub kind: String,
    #[serde(deserialize_with = "level")]
    pub fader: f64,
    #[serde(deserialize_with = "or_default")]
    pub mute: bool,
    #[serde(deserialize_with = "level")]
    pub meter: f64,
}

impl Default for FxStrip {
    fn default() -> FxStrip {
        FxStrip {
            index: 0,
            preset: String::new(),
            kind: String::new(),
            fader: SILENCE_DB,
            mute: false,
            meter: SILENCE_DB,
        }
    }
}

/// Канал урока на пульте.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ChannelStrip {
    /// Номер канала на пульте, с единицы.
    #[serde(deserialize_with = "or_default")]
    pub index: u32,
    /// Имя канала в уроке.
    #[serde(deserialize_with = "or_default")]
    pub name: String,
    /// Имя канала на самом пульте.
    #[serde(deserialize_with = "or_default")]
    pub mixer_name: String,
    #[serde(deserialize_with = "level")]
    pub fader: f64,
    #[serde(deserialize_with = "or_default")]
    pub mute: bool,
    /// Гейн, дБ; `None` — гейна у канала нет.
    pub gain: Option<f64>,
    /// `reaper` — громкость дорожки записи в плеере (её крутят здесь), `preamp` — преамп
    /// пульта (только показываем).
    pub gain_kind: Option<String>,
    /// Откуда в канал идёт звук.
    #[serde(deserialize_with = "or_default")]
    pub source: String,
    /// Метр после фейдера, дБFS.
    #[serde(deserialize_with = "level")]
    pub meter: f64,
    /// Метр на входе канала, дБFS.
    #[serde(deserialize_with = "level")]
    pub pre: f64,
    /// Пик на входе за последние 3 с.
    #[serde(deserialize_with = "level")]
    pub peak: f64,
    #[serde(deserialize_with = "or_default")]
    pub clip: bool,
    #[serde(deserialize_with = "or_default")]
    pub solo: bool,
    /// Сжатие компрессора сейчас, доля 0…1 (×20 дБ), как метр сжатия на странице `/mixer`.
    #[serde(deserialize_with = "or_default")]
    pub gr: f64,
    /// В канале включён EQ и хоть одна полоса не в нуле.
    #[serde(deserialize_with = "or_default")]
    pub eq: bool,
    /// В канале включён компрессор.
    #[serde(deserialize_with = "or_default")]
    pub comp: bool,
    /// В канале включён гейт.
    #[serde(deserialize_with = "or_default")]
    pub gate: bool,
    /// В канале включён де-эссер.
    #[serde(deserialize_with = "or_default")]
    pub deesser: bool,
    /// На сколько де-эссер сейчас убавляет середину своей полосы, доля 0…1 (×20 дБ).
    #[serde(deserialize_with = "or_default")]
    pub deesser_gr: f64,
    /// Срез HPF, Гц; 0 — выключен.
    #[serde(deserialize_with = "or_default")]
    pub hpf: f64,
}

impl Default for ChannelStrip {
    fn default() -> ChannelStrip {
        ChannelStrip {
            index: 0,
            name: String::new(),
            mixer_name: String::new(),
            fader: SILENCE_DB,
            mute: false,
            gain: None,
            gain_kind: None,
            source: String::new(),
            meter: SILENCE_DB,
            pre: SILENCE_DB,
            peak: SILENCE_DB,
            clip: false,
            solo: false,
            gr: 0.0,
            eq: false,
            comp: false,
            gate: false,
            deesser: false,
            deesser_gr: 0.0,
            hpf: 0.0,
        }
    }
}

impl ChannelStrip {
    /// Как подписать канал: имя в уроке, имя на пульте или номер.
    pub fn label(&self) -> String {
        [&self.name, &self.mixer_name]
            .into_iter()
            .find(|s| !s.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| format!("CH {}", self.index))
    }
}

/// Панель канала виртуального пульта (дома): EQ, гейт, компрессор, де-эссер, посылы на эффекты,
/// панорама и фаза. Ручки окно крутит их положениями 0…1 (`raw`, команда `mixer-set`, как страница
/// `/mixer`), а единицы для подписей и кривых присылает программа: шкалы пульта считает она.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct ChannelDetail {
    /// Номер канала на пульте, с единицы.
    #[serde(deserialize_with = "or_default")]
    pub channel: u32,
    #[serde(deserialize_with = "or_default")]
    pub name: String,
    /// Положения ручек канала 0…1 по ключам пульта (`i.2.eq.b1.freq`).
    #[serde(deserialize_with = "or_default")]
    pub raw: BTreeMap<String, f64>,
    /// Ручки, которые ходят не по всему 0…1: ключ → (от, до).
    #[serde(deserialize_with = "or_default")]
    pub limits: BTreeMap<String, [f64; 2]>,
    #[serde(deserialize_with = "or_default")]
    pub units: DetailUnits,
}

/// Что показывает панель канала, в единицах.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct DetailUnits {
    #[serde(deserialize_with = "or_default")]
    pub eq: EqUnits,
    #[serde(deserialize_with = "or_default")]
    pub gate: GateUnits,
    #[serde(deserialize_with = "or_default")]
    pub comp: CompUnits,
    /// Де-эссер; `None` — программа звука его не умеет, и ручек у него нет.
    pub deesser: Option<DeesserUnits>,
    #[serde(deserialize_with = "or_default")]
    pub sends: Vec<SendUnits>,
    /// −100 (лево)…100 (право).
    #[serde(deserialize_with = "or_default")]
    pub pan: f64,
    #[serde(deserialize_with = "or_default")]
    pub invert: bool,
}

/// EQ канала: срезы HPF и LPF (Гц, 0 — выключен; крутизна 12 или 24 дБ на октаву) и полосы.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EqUnits {
    #[serde(deserialize_with = "or_default")]
    pub on: bool,
    #[serde(deserialize_with = "or_default")]
    pub hpf: f64,
    #[serde(deserialize_with = "or_default")]
    pub hpf_slope: u32,
    #[serde(deserialize_with = "or_default")]
    pub lpf: f64,
    #[serde(deserialize_with = "or_default")]
    pub lpf_slope: u32,
    #[serde(deserialize_with = "or_default")]
    pub bands: Vec<Band>,
}

/// Полоса EQ: частота, усиление и добротность.
#[derive(Debug, Clone, Copy, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Band {
    #[serde(deserialize_with = "or_default")]
    pub hz: f64,
    #[serde(deserialize_with = "or_default")]
    pub db: f64,
    #[serde(deserialize_with = "or_default")]
    pub q: f64,
}

/// Гейт: порог и глубина, дБ; атака, удержание и восстановление, мс.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct GateUnits {
    #[serde(deserialize_with = "or_default")]
    pub on: bool,
    #[serde(deserialize_with = "or_default")]
    pub threshold: f64,
    #[serde(deserialize_with = "or_default")]
    pub depth: f64,
    #[serde(deserialize_with = "or_default")]
    pub attack: f64,
    #[serde(deserialize_with = "or_default")]
    pub hold: f64,
    #[serde(deserialize_with = "or_default")]
    pub release: f64,
}

/// Компрессор: порог и выход, дБ; атака и восстановление, мс; `ratio` `None` — ∞:1.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct CompUnits {
    #[serde(deserialize_with = "or_default")]
    pub on: bool,
    #[serde(deserialize_with = "or_default")]
    pub threshold: f64,
    pub ratio: Option<f64>,
    #[serde(deserialize_with = "or_default")]
    pub attack: f64,
    #[serde(deserialize_with = "or_default")]
    pub release: f64,
    #[serde(deserialize_with = "or_default")]
    pub out: f64,
    #[serde(deserialize_with = "or_default")]
    pub soft: bool,
}

/// Де-эссер: середина полосы, Гц; порог, дБ; `ratio` `None` — ∞:1. По добротности полосы `q` и
/// концам хода ручки частоты `range`, Гц, окно рисует вырез и кладёт на него ручку.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct DeesserUnits {
    #[serde(deserialize_with = "or_default")]
    pub on: bool,
    #[serde(deserialize_with = "or_default")]
    pub hz: f64,
    #[serde(deserialize_with = "or_default")]
    pub threshold: f64,
    pub ratio: Option<f64>,
    #[serde(deserialize_with = "or_default")]
    pub q: f64,
    #[serde(deserialize_with = "or_default")]
    pub range: [f64; 2],
    /// Положения частоты, порога и ratio после сброса, 0…1.
    pub reset: Option<[f64; 3]>,
}

/// Посыл канала на эффект: номер эффекта с единицы, имя пресета, уровень (`None` — −∞).
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct SendUnits {
    #[serde(deserialize_with = "or_default")]
    pub fx: u32,
    #[serde(deserialize_with = "or_default")]
    pub name: String,
    pub db: Option<f64>,
    #[serde(deserialize_with = "or_default")]
    pub on: bool,
    #[serde(deserialize_with = "or_default")]
    pub post: bool,
}

/// Панель мастера виртуального пульта (дома): графический EQ на 31 полосу с HPF и LPF и
/// компрессор, у каждой стороны свои ручки; стороны можно связать. Ручки ходят положениями 0…1
/// (`raw`, ключи пульта `m.eq.peak.l.17`, `m.dyn.r.ratio`), единицы — от программы.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct MasterDetail {
    #[serde(deserialize_with = "or_default")]
    pub name: String,
    #[serde(deserialize_with = "or_default")]
    pub raw: BTreeMap<String, f64>,
    #[serde(deserialize_with = "or_default")]
    pub limits: BTreeMap<String, [f64; 2]>,
    #[serde(deserialize_with = "or_default")]
    pub units: MasterUnits,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct MasterUnits {
    #[serde(deserialize_with = "or_default")]
    pub eq: MasterEq,
    #[serde(deserialize_with = "or_default")]
    pub comp: MasterComp,
}

/// EQ мастера: включён ли, связаны ли стороны, добротность полос, ход полосы ±`range` дБ и
/// стороны L и R.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct MasterEq {
    #[serde(deserialize_with = "or_default")]
    pub on: bool,
    #[serde(deserialize_with = "or_default")]
    pub linked: bool,
    #[serde(deserialize_with = "or_default")]
    pub q: f64,
    #[serde(deserialize_with = "or_default")]
    pub range: f64,
    #[serde(deserialize_with = "or_default")]
    pub sides: Vec<GeqSide>,
}

/// Сторона EQ мастера: срезы HPF и LPF (Гц, 0 — выключен) и полосы.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct GeqSide {
    #[serde(deserialize_with = "or_default")]
    pub hpf: f64,
    #[serde(deserialize_with = "or_default")]
    pub lpf: f64,
    #[serde(deserialize_with = "or_default")]
    pub bands: Vec<GeqBand>,
}

/// Полоса графического EQ: частота и усиление.
#[derive(Debug, Clone, Copy, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct GeqBand {
    #[serde(deserialize_with = "or_default")]
    pub hz: f64,
    #[serde(deserialize_with = "or_default")]
    pub db: f64,
}

/// Компрессор мастера: включён ли, связаны ли стороны, ручки сторон L и R.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct MasterComp {
    #[serde(deserialize_with = "or_default")]
    pub on: bool,
    #[serde(deserialize_with = "or_default")]
    pub linked: bool,
    #[serde(deserialize_with = "or_default")]
    pub sides: Vec<CompUnits>,
}

/// Панель эффекта FX 1–4 виртуального пульта (дома): тип, пресет, ручки и темп. Какие у эффекта
/// ручки, как они подписаны и какие у него пресеты, говорит программа; окно крутит ручки
/// положениями 0…1 (`raw`, ключи `f.<номер с нуля>.<part>`).
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FxDetail {
    /// Номер эффекта на пульте, с единицы.
    #[serde(deserialize_with = "or_default")]
    pub fx: u32,
    #[serde(deserialize_with = "or_default")]
    pub kind: u32,
    /// Вид эффекта словами: «реверб», «дилей»…
    #[serde(deserialize_with = "or_default")]
    pub kind_name: String,
    /// Какие виды может играть этот эффект.
    #[serde(deserialize_with = "or_default")]
    pub kinds: Vec<FxKind>,
    /// Пресет, как он назван на пульте; пустой — ручки после смены вида.
    #[serde(deserialize_with = "or_default")]
    pub preset: String,
    /// Ручки пресета крутили.
    #[serde(deserialize_with = "or_default")]
    pub changed: bool,
    /// Заводские пресеты этого вида.
    #[serde(deserialize_with = "or_default")]
    pub presets: Vec<String>,
    #[serde(deserialize_with = "or_default")]
    pub raw: BTreeMap<String, f64>,
    #[serde(deserialize_with = "or_default")]
    pub knobs: Vec<FxKnob>,
    /// Эффект в единицах, как его играет программа звука: по нему рисуется экран эффекта.
    #[serde(deserialize_with = "or_default")]
    pub effect: FxEffect,
    /// Темп и доли такта (у дилея).
    pub tempo: Option<FxTempo>,
    #[serde(deserialize_with = "or_default")]
    pub note: String,
    /// Ручки слышны: звук считает программа, которая играет эффекты с ручками.
    #[serde(deserialize_with = "or_default")]
    pub heard: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct FxKind {
    #[serde(deserialize_with = "or_default")]
    pub kind: u32,
    #[serde(deserialize_with = "or_default")]
    pub name: String,
}

/// Ручка эффекта: какая (`par1`…), подпись, значение словами, что делает, положение по двойному
/// щелчку.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct FxKnob {
    #[serde(deserialize_with = "or_default")]
    pub part: String,
    #[serde(deserialize_with = "or_default")]
    pub label: String,
    #[serde(deserialize_with = "or_default")]
    pub text: String,
    #[serde(deserialize_with = "or_default")]
    pub hint: String,
    #[serde(deserialize_with = "or_default")]
    pub reset: f64,
}

/// Эффект в единицах: реверб и room (`hall`, `room`) — время спада на серединах и верхах (с),
/// басы хвоста к середине (дБ), фильтры (Гц), предзадержка (с); дилей (`echo`) — время повтора (с)
/// и обратная связь (1 — удержание); хорус (`chorus`) — детюн (центы) и плотность (0…1). Без
/// `bass` — прежняя программа звука: у неё низы стихают за своё время, `lowDecay`.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FxEffect {
    #[serde(deserialize_with = "or_default")]
    pub kind: String,
    #[serde(deserialize_with = "or_default")]
    pub decay: f64,
    #[serde(deserialize_with = "or_default")]
    pub low_decay: f64,
    pub bass: Option<f64>,
    #[serde(deserialize_with = "or_default")]
    pub high_decay: f64,
    #[serde(deserialize_with = "or_default")]
    pub lowpass: f64,
    #[serde(deserialize_with = "or_default")]
    pub highpass: f64,
    #[serde(deserialize_with = "or_default")]
    pub predelay: f64,
    #[serde(deserialize_with = "or_default")]
    pub seconds: f64,
    #[serde(deserialize_with = "or_default")]
    pub feedback: f64,
    #[serde(deserialize_with = "or_default")]
    pub detune: f64,
    #[serde(deserialize_with = "or_default")]
    pub density: f64,
}

/// Темп дилея: BPM, удар словами, идёт ли время от доли такта, доля и её время словами, доли
/// такта на выбор.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct FxTempo {
    #[serde(deserialize_with = "or_default")]
    pub bpm: f64,
    #[serde(deserialize_with = "or_default")]
    pub beat: String,
    #[serde(deserialize_with = "or_default")]
    pub div: bool,
    pub ratio: Option<String>,
    pub time: Option<String>,
    #[serde(deserialize_with = "or_default")]
    pub ratios: Vec<FxRatio>,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct FxRatio {
    #[serde(deserialize_with = "or_default")]
    pub name: String,
    #[serde(deserialize_with = "or_default")]
    pub on: bool,
}

/// Панель от программы: канала, мастера или эффекта.
#[derive(Debug, Clone, PartialEq)]
pub enum Detail {
    Channel(Box<ChannelDetail>),
    Master(Box<MasterDetail>),
    Fx(Box<FxDetail>),
}

/// Сообщение программы по WebSocket.
#[derive(Debug, Clone, PartialEq)]
pub enum ServerMessage {
    /// Первое сообщение после подключения: всё сразу.
    Hello {
        status: Box<Status>,
        lesson: Option<Box<Lesson>>,
        /// Урок курса «Звукоредактор», если открыт он.
        editor_lesson: Option<Box<EditorLesson>>,
        session: Option<Box<Session>>,
        mirror: Option<Box<Mirror>>,
        /// Снимок проекта от инспектора REAPER (курс «Звукоредактор»).
        project: Option<Box<ProjectState>>,
        pos: Option<f64>,
        play: bool,
    },
    /// Что-то поменялось: состояние программы, ход занятия и пульт. Приходит и само, пять раз в
    /// секунду: так двигаются метры.
    State {
        status: Box<Status>,
        session: Option<Box<Session>>,
        mirror: Option<Box<Mirror>>,
    },
    /// Открыт другой урок (или никакой): урок звукооператора или курса «Звукоредактор».
    Lesson {
        lesson: Option<Box<Lesson>>,
        editor: Option<Box<EditorLesson>>,
    },
    /// Новый снимок проекта, открытого в REAPER.
    Project(Option<Box<ProjectState>>),
    /// Позиция плеера.
    Pos { pos: f64, play: bool },
    /// Команда окна не выполнилась.
    Error(String),
    /// Показать окно поверх остальных: MixPilot запустили с ярлыка, а окно уже открыто.
    Front,
    /// Панель, на которую окно подписалось (канала, мастера или эффекта); `None` — панели нет
    /// (не дома).
    MixerDetail(Option<Detail>),
    /// Сообщения для пульта, для страницы звука и прочее, что окну не нужно.
    Other,
}

impl ServerMessage {
    /// Разобрать текст сообщения. Сообщение, которое не разобралось, — ошибка со словами для
    /// человека.
    pub fn parse(text: &str) -> Result<ServerMessage, String> {
        let value: Value =
            serde_json::from_str(text).map_err(|e| format!("непонятное сообщение программы: {e}"))?;
        let field = |name: &str| value.get(name).cloned().unwrap_or(Value::Null);
        let play = field("play").as_bool().unwrap_or(false);
        Ok(match value.get("type").and_then(Value::as_str) {
            Some("hello") => {
                let (lesson, editor_lesson) = lesson(field("lesson"))?;
                ServerMessage::Hello {
                    status: typed(field("status"), "состояние программы")?,
                    lesson,
                    editor_lesson,
                    session: session(field("session"))?,
                    mirror: typed(field("mirror"), "состояние пульта")?,
                    project: project(field("project"))?,
                    pos: field("pos").as_f64(),
                    play,
                }
            }
            Some("state") => ServerMessage::State {
                status: typed(field("status"), "состояние программы")?,
                session: session(field("session"))?,
                mirror: typed(field("mirror"), "состояние пульта")?,
            },
            Some("lesson") => {
                let (lesson, editor) = lesson(field("lesson"))?;
                ServerMessage::Lesson { lesson, editor }
            }
            Some("project") => ServerMessage::Project(project(field("state"))?),
            Some("pos") => ServerMessage::Pos {
                pos: field("pos").as_f64().unwrap_or(0.0),
                play,
            },
            Some("front") => ServerMessage::Front,
            Some("mixer-detail") => ServerMessage::MixerDetail(if value.get("master").is_some() {
                (!field("master").is_null())
                    .then(|| typed(value.clone(), "панель мастера").map(Detail::Master))
                    .transpose()?
            } else if value.get("fx").is_some() {
                (!field("fx").is_null())
                    .then(|| typed(value.clone(), "панель эффекта").map(Detail::Fx))
                    .transpose()?
            } else {
                (!field("channel").is_null())
                    .then(|| typed(value.clone(), "панель канала").map(Detail::Channel))
                    .transpose()?
            }),
            Some("error") => ServerMessage::Error(
                field("message")
                    .as_str()
                    .unwrap_or("ошибка без описания")
                    .to_string(),
            ),
            _ => ServerMessage::Other,
        })
    }
}

/// Поле сообщения нужного вида; не разобралось — слова для человека, что именно.
fn typed<T: DeserializeOwned>(value: Value, what: &str) -> Result<T, String> {
    serde_json::from_value(value).map_err(|e| format!("непонятное {what}: {e}"))
}

/// Урок из сообщения: урок звукооператора или курса «Звукоредактор» — он устроен иначе.
#[allow(clippy::type_complexity)]
fn lesson(value: Value) -> Result<(Option<Box<Lesson>>, Option<Box<EditorLesson>>), String> {
    if value.get("kind").and_then(Value::as_str) == Some("editor") {
        let lesson = lenient(value).map_err(|e| format!("непонятный урок курса «Звукоредактор»: {e}"))?;
        return Ok((None, Some(lesson)));
    }
    let lesson = serde_json::from_value(value).map_err(|e| format!("непонятный урок: {e}"))?;
    Ok((lesson, None))
}

/// Ход урока; у урока курса «Звукоредактор» — ещё и всё, что нужно его экрану.
fn session(value: Value) -> Result<Option<Box<Session>>, String> {
    let mut session: Option<Box<Session>> = typed(value.clone(), "состояние урока")?;
    if let Some(session) = session.as_mut().filter(|s| s.for_editor()) {
        session.editor = Some(
            lenient(value).map_err(|e| format!("непонятное состояние урока курса «Звукоредактор»: {e}"))?,
        );
    }
    Ok(session)
}

/// Снимок проекта от инспектора REAPER.
fn project(value: Value) -> Result<Option<Box<ProjectState>>, String> {
    if value.is_null() {
        return Ok(None);
    }
    lenient(value)
        .map(Some)
        .map_err(|e| format!("непонятный снимок проекта: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_brings_everything_at_once() {
        let text = r#"{"type":"hello","pos":12.5,"play":true,
            "status":{"mock":false,"mode":"home","modes":["stand","home"],"home":true,"editor":false,
                "mixer":true,"player":true,"playing":true,"pos":12.5,"homeSound":"native",
                "audio":{"ready":true,"device":"Динамики","version":"0.1.0","problem":null},
                "lesson":"u1","session":"running","version":"0.8.1","port":3000,"update":{"phase":"idle"}},
            "lesson":{"id":"u1","title":"Урок","description":"","duration":200,"home":true,
                "video":{"position":0,"soffs":1.5,"url":"/media/u1/video"},
                "steps":[{"id":"a","title":"Первый","text":"Текст","from":0,"to":30,"videoFrom":1.5}],
                "markers":[{"name":"Куплет","pos":10,"isRegion":false},{"name":"Припев","pos":40,"end":60,"isRegion":true}]},
            "session":{"student":"Аня","lessonId":"u1","lessonTitle":"Урок","mode":"practice","status":"running",
                "pos":12.5,"playing":true,"everPlayed":true,"atEnd":false,"startApplied":true,"duration":200,
                "activeStep":0,"steps":[{"id":"a","title":"Первый","text":"Текст","from":0,"to":30,"attempt":1}],
                "checks":[{"id":"c1","stepId":"a","type":"fader","severity":"soft","message":"Подними",
                    "target":"−10 дБ","status":"watching","value":"−∞","detail":"","theory":"fader.md"}]},
            "mirror":{"master":{"fader":0}},"project":null}"#;
        let ServerMessage::Hello {
            status,
            lesson,
            session,
            mirror,
            pos,
            play,
            editor_lesson,
            project,
        } = ServerMessage::parse(text).unwrap()
        else {
            panic!("не hello");
        };
        assert!(editor_lesson.is_none() && project.is_none());
        assert_eq!(status.mode.as_deref(), Some("home"));
        assert!(status.home && status.mixer && status.native_sound());
        assert_eq!(status.audio.as_ref().unwrap().device.as_deref(), Some("Динамики"));
        assert_eq!(status.audio.as_ref().unwrap().problem, None);
        assert_eq!((pos, play), (Some(12.5), true));
        let lesson = lesson.unwrap();
        assert_eq!(lesson.video.as_ref().unwrap().soffs, 1.5);
        assert_eq!(lesson.markers[1].end, Some(60.0));
        assert!(lesson.markers[1].is_region);
        let session = session.unwrap();
        assert!(session.running());
        assert_eq!(session.checks[0].status, CheckStatus::Watching);
        assert!(session.checks[0].soft());
        assert_eq!(session.checks[0].theory.as_deref(), Some("fader.md"));
        let mirror = mirror.unwrap();
        assert_eq!(mirror.master.fader, 0.0);
        assert_eq!(mirror.master.meter, SILENCE_DB, "чего нет — тишина");
        assert!(!status.mixer_set_db, "старая программа фейдеры в дБ не принимает");
    }

    #[test]
    fn the_mixer_as_the_page_sees_it() {
        let text = r#"{"type":"state","status":{"mode":"home","home":true,"mixerSetDb":true},"session":null,
            "mirror":{"master":{"fader":-3.5,"mute":false,"meter":-12,"peak":-6.5,"clip":false},
                "fx":[{"index":1,"preset":"Plate","type":"реверб","fader":-200,"mute":true,"meter":-200}],
                "channels":[
                    {"index":1,"name":"Голос","mixerName":"Vox","fader":-6,"mute":false,"solo":false,"hpf":80,
                     "pan":0.5,"gain":3,"gainKind":"reaper","source":"usb.1","meter":-20,"post":-18,"pre":-14,
                     "peak":-9,"clip":false,"quiet":false,"gr":0},
                    {"index":2,"name":"","mixerName":"","fader":null,"mute":true,"gain":null,"gainKind":null,
                     "meter":-200,"pre":-200,"peak":-200,"clip":true}]}}"#;
        let ServerMessage::State { status, mirror, .. } = ServerMessage::parse(text).unwrap() else {
            panic!("не state");
        };
        assert!(status.mixer_set_db);
        let mirror = mirror.unwrap();
        assert_eq!(mirror.master.fader, -3.5);
        assert_eq!(mirror.fx[0].kind, "реверб");
        assert!(mirror.fx[0].mute);
        let voice = &mirror.channels[0];
        assert_eq!(
            (voice.label(), voice.fader, voice.gain),
            ("Голос".to_string(), -6.0, Some(3.0))
        );
        assert_eq!(voice.gain_kind.as_deref(), Some("reaper"));
        assert_eq!((voice.pre, voice.peak, voice.meter), (-14.0, -9.0, -20.0));
        let second = &mirror.channels[1];
        assert_eq!(second.label(), "CH 2");
        assert_eq!(second.fader, SILENCE_DB, "null — фейдер внизу");
        assert!(second.mute && second.clip);
        assert_eq!(second.gain, None);
    }

    #[test]
    fn a_mode_not_chosen_yet_and_no_lesson() {
        let text = r#"{"type":"state","status":{"mode":null,"modes":["stand","home","editor"],
            "home":false,"mixer":false,"lesson":null,"session":null,"audio":null},"session":null}"#;
        let ServerMessage::State {
            status,
            session,
            mirror,
        } = ServerMessage::parse(text).unwrap()
        else {
            panic!("не state");
        };
        assert_eq!(status.mode, None);
        assert_eq!(status.modes.len(), 3);
        assert!(!status.native_sound());
        assert!(session.is_none());
        assert!(mirror.is_none());
    }

    #[test]
    fn the_editor_lesson_comes_apart_from_the_operator_lesson() {
        let text = r#"{"type":"lesson","lesson":{"kind":"editor","id":"e1","title":"Монтаж","module":"1. Монтаж",
            "materialPath":null,"screencast":null,"solutionAfter":3,"ribbon":true,
            "reference":{"available":true,"rpp":true,"wav":"/media/e1/reference","view":null},
            "steps":[{"id":"s","title":"Шаг","text":"","hints":2,"checks":1,"slides":0,"quiz":0}]}}"#;
        let ServerMessage::Lesson { lesson, editor } = ServerMessage::parse(text).unwrap() else {
            panic!("не lesson");
        };
        assert!(lesson.is_none());
        let editor = editor.unwrap();
        assert_eq!((editor.id.as_str(), editor.solution_after), ("e1", 3));
        assert_eq!(editor.reference.wav.as_deref(), Some("/media/e1/reference"));
        assert_eq!(
            ServerMessage::parse(r#"{"type":"lesson","lesson":null}"#).unwrap(),
            ServerMessage::Lesson {
                lesson: None,
                editor: None
            }
        );
    }

    #[test]
    fn the_editor_session_and_the_project_snapshot() {
        let text = r#"{"type":"state","status":{"mode":"editor","editor":true},
            "session":{"mode":"editor","regime":"learn","student":"Аня","lessonId":"e1","lessonTitle":"Монтаж",
                "status":"running","activeStep":0,
                "steps":[{"id":"s","title":"Края","text":"Тяни","status":"active","attempts":2,"failures":1,
                    "hintsTotal":3,"hintsShown":["Наведи мышь"],"slides":[{"image":"img/a.png","text":"Край"}],
                    "quiz":null,"passed":false,"forced":false,"seconds":40}],
                "checks":[{"id":"c","stepId":"s","type":"item","severity":"hard","message":"Начало",
                    "when":"live","target":"у маркера","tracks":[1],"status":"watching","value":"0,5 с","detail":""}],
                "project":{"file":"D:/a.rpp","dir":"D:/","active":true,"openName":"a","alive":true},
                "canAdvance":false,"canShowSolution":false,"solutionShown":false,"checking":false,
                "result":null,"reference":{"available":false,"wav":false,"measure":null},"target":null,
                "lastMessage":"","quiz":null}}"#;
        let ServerMessage::State { session, .. } = ServerMessage::parse(text).unwrap() else {
            panic!("не state");
        };
        let session = session.unwrap();
        assert!(session.for_editor() && session.running());
        let editor = session.editor.as_ref().unwrap();
        let step = editor.step().unwrap();
        assert_eq!((step.attempts, step.hints_left()), (2, 2));
        assert_eq!(step.slides[0].image.as_deref(), Some("img/a.png"));
        assert!(editor.hard_red("s"));
        // урок звукооператора хода урока «Звукоредактора» не несёт
        let text =
            r#"{"type":"state","status":{"mode":"home"},"session":{"mode":"practice","status":"running"}}"#;
        let ServerMessage::State { session, .. } = ServerMessage::parse(text).unwrap() else {
            panic!("не state");
        };
        assert!(session.unwrap().editor.is_none());

        let text = r#"{"type":"project","state":{"v":1,"seq":7,"reaper":"7.2",
            "project":{"name":"a","file":"D:/a.rpp","dirty":true,"srate":48000,"srateUse":true,"length":12.5,
                "lastAction":"Разрез","tabs":1},
            "transport":{"playing":false,"recording":false,"playPos":0,"cursor":3.5,"timeSel":[1,2]},
            "master":{"vol":0,"mute":false,"fx":[]},
            "tracks":[{"index":1,"name":"Речь","vol":-3,"pan":0,"mute":false,"solo":0,"armed":false,
                "fx":[{"index":0,"name":"VST: ReaEQ (Cockos)","enabled":true,"offline":false}],
                "envelopes":[],"sends":[{"dest":null,"vol":0,"mute":false}],
                "items":[{"pos":0.5,"len":10,"fadeIn":0.01,"fadeOut":0.2,"vol":0,"mute":false,"selected":true,
                    "take":{"name":"speech.wav","offs":1,"rate":1,"chanMode":0,"file":"D:/speech.wav"}}]}],
            "markers":[{"idx":1,"name":"начало","pos":1.5,"region":false,"color":0}],
            "render":{"file":"D:/out","pattern":"$project","format":"ZXZh","srate":48000,"channels":2,"bounds":1}}}"#;
        let ServerMessage::Project(Some(project)) = ServerMessage::parse(text).unwrap() else {
            panic!("не project");
        };
        assert_eq!(project.seq, 7);
        assert_eq!(project.transport.selection(), Some((1.0, 2.0)));
        assert_eq!(
            project.tracks[0].items[0].take.as_ref().unwrap().name,
            "speech.wav"
        );
        assert_eq!(project.tracks[0].sends[0].dest, None);
        assert_eq!(project.render.format_name(), "WAV");
        assert_eq!(
            ServerMessage::parse(r#"{"type":"project","state":null}"#).unwrap(),
            ServerMessage::Project(None)
        );
    }

    #[test]
    fn small_messages_and_strangers() {
        assert_eq!(
            ServerMessage::parse(r#"{"type":"pos","pos":3.25,"play":false}"#).unwrap(),
            ServerMessage::Pos {
                pos: 3.25,
                play: false
            }
        );
        assert_eq!(
            ServerMessage::parse(r#"{"type":"error","message":"нет урока"}"#).unwrap(),
            ServerMessage::Error("нет урока".into())
        );
        assert_eq!(
            ServerMessage::parse(r#"{"type":"mixer-change","key":"i.0.mix","value":0.5}"#).unwrap(),
            ServerMessage::Other
        );
        assert_eq!(
            ServerMessage::parse(r#"{"type":"front"}"#).unwrap(),
            ServerMessage::Front
        );
        assert!(ServerMessage::parse("не json").is_err());
        // сколько окон ученика открыто, говорит только новая программа
        let count = |text: &str| match ServerMessage::parse(text).unwrap() {
            ServerMessage::State { status, .. } => status.windows,
            _ => panic!("не state"),
        };
        assert_eq!(
            count(r#"{"type":"state","status":{"mode":"home","windows":2}}"#),
            Some(2)
        );
        assert_eq!(count(r#"{"type":"state","status":{"mode":"home"}}"#), None);
        // проверка с незнакомым итогом не ломает разбор
        let text = r#"{"type":"state","status":{"mode":"home"},"session":{"status":"running",
            "checks":[{"id":"c","stepId":"a","status":"later"}]}}"#;
        let ServerMessage::State { session, .. } = ServerMessage::parse(text).unwrap() else {
            panic!("не state");
        };
        assert_eq!(session.unwrap().checks[0].status, CheckStatus::Unknown);
    }

    #[test]
    fn a_step_verdict_comes_from_its_checks() {
        let check = |step: &str, status| Check {
            step_id: step.into(),
            status,
            ..Check::default()
        };
        let session = Session {
            checks: vec![
                check("a", CheckStatus::Ok),
                check("a", CheckStatus::Warn),
                check("b", CheckStatus::Ok),
                check("b", CheckStatus::Skipped),
                check("c", CheckStatus::Skipped),
                check("d", CheckStatus::Ok),
                check("d", CheckStatus::Watching),
                check("e", CheckStatus::Fail),
                check("e", CheckStatus::Warn),
            ],
            ..Session::default()
        };
        assert_eq!(session.verdict("a"), Some(CheckStatus::Warn));
        assert_eq!(session.verdict("b"), Some(CheckStatus::Ok));
        assert_eq!(session.verdict("c"), Some(CheckStatus::Skipped));
        assert_eq!(session.verdict("d"), None, "шаг ещё идёт");
        assert_eq!(session.verdict("e"), Some(CheckStatus::Fail));
        assert_eq!(session.verdict("нет такого"), None);
    }
}
