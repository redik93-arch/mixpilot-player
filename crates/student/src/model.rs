//! Что присылает программа MixPilot: её состояние, урок, ход занятия и пульт.
//!
//! Типы повторяют то, что получает страница ученика в браузере (`app/ui/src/types.ts` программы
//! MixPilot). Поля, которых окно не знает, пропускаются, а недостающие берутся пустыми: так окно
//! переживает и программу новее себя, и программу старше.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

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
    /// В чём ученик работает в курсе «Звукоредактор»: `native` — свой редактор, `reaper` — REAPER.
    pub editor_app: Option<String>,
    /// Урок, открытый в программе.
    pub lesson: Option<String>,
    /// Ход занятия: `ready`, `running`, `finished`.
    pub session: Option<String>,
    pub version: Option<String>,
    /// Порт, на котором программа ждёт браузер и окно.
    pub port: Option<u16>,
}

impl Status {
    /// Дома звук считает своя программа MixPilot: окну ученика больше ничего не нужно.
    pub fn native_sound(&self) -> bool {
        self.home_sound.as_deref() == Some("native")
    }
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
}

impl LessonListItem {
    /// Урок звукооператора: его ведёт окно ученика.
    pub fn for_operator(&self) -> bool {
        self.kind.as_deref() != Some("editor")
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
}

impl Session {
    pub fn running(&self) -> bool {
        self.status == "running"
    }

    pub fn finished(&self) -> bool {
        self.status == "finished"
    }

    /// Урок курса «Звукоредактор»: его окно ученика не ведёт.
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
}

impl Check {
    pub fn soft(&self) -> bool {
        self.severity == "soft"
    }
}

/// Сообщение программы по WebSocket.
#[derive(Debug, Clone, PartialEq)]
pub enum ServerMessage {
    /// Первое сообщение после подключения: всё сразу.
    Hello {
        status: Box<Status>,
        lesson: Option<Box<Lesson>>,
        session: Option<Box<Session>>,
        pos: Option<f64>,
        play: bool,
    },
    /// Что-то поменялось: состояние программы и ход занятия.
    State {
        status: Box<Status>,
        session: Option<Box<Session>>,
    },
    /// Открыт другой урок (или никакой).
    Lesson(Option<Box<Lesson>>),
    /// Позиция плеера.
    Pos { pos: f64, play: bool },
    /// Команда окна не выполнилась.
    Error(String),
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
            Some("hello") => ServerMessage::Hello {
                status: typed(field("status"), "состояние программы")?,
                lesson: lesson(field("lesson"))?,
                session: typed(field("session"), "состояние урока")?,
                pos: field("pos").as_f64(),
                play,
            },
            Some("state") => ServerMessage::State {
                status: typed(field("status"), "состояние программы")?,
                session: typed(field("session"), "состояние урока")?,
            },
            Some("lesson") => ServerMessage::Lesson(lesson(field("lesson"))?),
            Some("pos") => ServerMessage::Pos {
                pos: field("pos").as_f64().unwrap_or(0.0),
                play,
            },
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

/// Урок из сообщения. Урок курса «Звукоредактор» устроен иначе, и окну он не нужен: его будто
/// нет.
fn lesson(value: Value) -> Result<Option<Box<Lesson>>, String> {
    let lesson: Option<Box<Lesson>> =
        serde_json::from_value(value).map_err(|e| format!("непонятный урок: {e}"))?;
    Ok(lesson.filter(|l| l.kind.as_deref() != Some("editor")))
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
            pos,
            play,
        } = ServerMessage::parse(text).unwrap()
        else {
            panic!("не hello");
        };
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
    }

    #[test]
    fn a_mode_not_chosen_yet_and_no_lesson() {
        let text = r#"{"type":"state","status":{"mode":null,"modes":["stand","home","editor"],
            "home":false,"mixer":false,"lesson":null,"session":null,"audio":null},"session":null}"#;
        let ServerMessage::State { status, session } = ServerMessage::parse(text).unwrap() else {
            panic!("не state");
        };
        assert_eq!(status.mode, None);
        assert_eq!(status.modes.len(), 3);
        assert!(!status.native_sound());
        assert!(session.is_none());
    }

    #[test]
    fn the_editor_lesson_is_not_for_this_window() {
        let text = r#"{"type":"lesson","lesson":{"kind":"editor","id":"e1","title":"Монтаж",
            "steps":[{"id":"s","title":"Шаг","text":"","hints":2,"checks":1,"slides":0,"quiz":0}]}}"#;
        assert_eq!(ServerMessage::parse(text).unwrap(), ServerMessage::Lesson(None));
        assert_eq!(
            ServerMessage::parse(r#"{"type":"lesson","lesson":null}"#).unwrap(),
            ServerMessage::Lesson(None)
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
        assert!(ServerMessage::parse("не json").is_err());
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
