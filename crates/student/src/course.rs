//! Урок курса «Звукоредактор» в REAPER, как его присылает программа MixPilot: урок (`lesson` с
//! `kind: editor`), ход урока (сессия с `mode: editor`) и снимок проекта от инспектора REAPER
//! (сообщение `project`).
//!
//! Типы повторяют `EditorLessonInfo`, `EditorSessionState` и `ProjectState` страницы ученика
//! (`app/ui/src/types.ts` программы MixPilot). Поля, которых окно не знает, пропускаются, а
//! недостающие и пустые (`null`) берутся по умолчанию: перед разбором [`lenient`] убирает пустые
//! поля из всего сообщения.

use crate::model::CheckStatus;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::Value;

/// Убрать из объектов поля со значением `null`: у такого поля будет значение по умолчанию, как у
/// поля, которого нет. Числа, которых в JSON нет (−∞ у тишины), программа шлёт как `null`.
pub fn strip_nulls(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|_, v| !v.is_null());
            map.values_mut().for_each(strip_nulls);
        }
        Value::Array(items) => items.iter_mut().for_each(strip_nulls),
        _ => {}
    }
}

/// Разобрать значение, не споткнувшись о пустые поля.
pub fn lenient<T: DeserializeOwned>(mut value: Value) -> Result<T, serde_json::Error> {
    strip_nulls(&mut value);
    serde_json::from_value(value)
}

// --- урок

/// Урок курса «Звукоредактор»: шаги с заданиями, эталон, скринкаст.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EditorLesson {
    pub id: String,
    pub title: String,
    pub description: String,
    /// Модуль курса: «1. Монтаж речи».
    pub module: String,
    /// Запись урока: имя файла и полный путь (его ученик вставляет в REAPER).
    pub material: Option<String>,
    pub material_path: Option<String>,
    /// Адрес скринкаста урока у программы.
    pub screencast: Option<String>,
    pub reference: LessonReference,
    /// После скольких неудачных проверок шага ученику можно показать решение.
    pub solution_after: u32,
    /// Лента проекта рядом с заданием; `false` — в уроках знакомства с REAPER её нет.
    ribbon: Option<bool>,
    pub steps: Vec<LessonStep>,
}

impl EditorLesson {
    /// Показывать ли ленту проекта: по умолчанию да.
    pub fn ribbon(&self) -> bool {
        self.ribbon != Some(false)
    }
}

/// Эталон преподавателя у урока.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LessonReference {
    /// Эталон записан: есть снимок его проекта.
    pub available: bool,
    /// Есть проект эталона: «Показать решение» открывает его в REAPER.
    pub rpp: bool,
    /// Адрес рендера эталона у программы: послушать рядом со своим.
    pub wav: Option<String>,
    /// Элементы и маркеры эталона: «призрак» на ленте проекта ученика.
    pub view: Option<ReferenceView>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ReferenceView {
    pub length: f64,
    pub tracks: Vec<ReferenceTrack>,
    pub markers: Vec<ReferenceMarker>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ReferenceTrack {
    pub index: i64,
    pub name: String,
    pub items: Vec<ReferenceItem>,
}

/// Элемент эталона: где он на ленте и какой кусок записи в нём звучит.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ReferenceItem {
    pub pos: f64,
    pub len: f64,
    pub fade_in: f64,
    pub fade_out: f64,
    pub name: String,
    pub file: String,
    /// С какой секунды записи элемент играет и с какой скоростью.
    pub offs: f64,
    pub rate: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ReferenceMarker {
    pub name: String,
    pub pos: f64,
    pub end: Option<f64>,
    pub region: bool,
}

/// Шаг урока, как его описывает урок.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LessonStep {
    pub id: String,
    pub title: String,
    /// Кусок скринкаста к шагу.
    pub screencast: Option<Fragment>,
}

/// Кусок скринкаста, секунды.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Fragment {
    pub from: f64,
    pub to: f64,
}

// --- ход урока

/// Ход урока курса «Звукоредактор» в REAPER.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EditorSession {
    /// `learn` — «Обучение», `practice` — «Практика», `exam` — «Экзамен».
    pub regime: String,
    pub student: String,
    pub lesson_id: String,
    pub lesson_title: String,
    /// `ready`, `running` или `finished`.
    pub status: String,
    pub active_step: usize,
    pub steps: Vec<EditorStep>,
    pub checks: Vec<EditorCheck>,
    /// Проект ученика: файл, папка и открыт ли он сейчас в REAPER.
    pub project: SessionProject,
    /// Можно идти дальше: в «Обучении» — когда жёсткие проверки шага зелёные.
    pub can_advance: bool,
    pub can_show_solution: bool,
    pub solution_shown: bool,
    /// Идёт «Проверить»: снимок, рендер, измерение.
    pub checking: bool,
    /// Последний рендер ученика.
    pub result: Option<RenderResult>,
    pub reference: SessionReference,
    /// Цель урока по громкости.
    pub target: Option<Target>,
    pub last_message: String,
    /// Небольшой тест после последнего шага.
    pub quiz: Option<Quiz>,
    pub report_file: Option<String>,
}

impl EditorSession {
    pub fn exam(&self) -> bool {
        self.regime == "exam"
    }

    pub fn learn(&self) -> bool {
        self.regime != "practice" && self.regime != "exam"
    }

    /// Название режима для экрана: «Обучение», «Практика», «Экзамен».
    pub fn regime_title(&self) -> &'static str {
        match self.regime.as_str() {
            "exam" => "Экзамен",
            "practice" => "Практика",
            _ => "Обучение",
        }
    }

    pub fn step(&self) -> Option<&EditorStep> {
        self.steps.get(self.active_step)
    }

    /// Шаг последний: «Дальше» заканчивает урок.
    pub fn last_step(&self) -> bool {
        self.active_step + 1 >= self.steps.len()
    }

    pub fn checks_of<'a>(&'a self, step: &'a str) -> impl Iterator<Item = &'a EditorCheck> + 'a {
        self.checks.iter().filter(move |c| c.step_id == step)
    }

    /// У шага есть невыполненные обязательные проверки.
    pub fn hard_red(&self, step: &str) -> bool {
        self.checks_of(step)
            .any(|c| c.severity == "hard" && c.status != CheckStatus::Ok)
    }

    /// В REAPER открыт не проект ученика.
    pub fn foreign(&self) -> bool {
        self.project.file.is_some() && !self.project.active
    }

    pub fn count(&self, status: CheckStatus) -> usize {
        self.checks.iter().filter(|c| c.status == status).count()
    }
}

/// Шаг урока: задание, подсказки, мини-тест, итог.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EditorStep {
    pub id: String,
    pub title: String,
    pub text: String,
    /// Файл теории к шагу.
    pub theory: Option<String>,
    pub screencast: Option<Fragment>,
    /// Экскурсия перед заданием: картинки с подписями.
    pub slides: Vec<Slide>,
    /// Мини-тест после задания.
    pub quiz: Option<Quiz>,
    /// `pending`, `active` или `done`.
    pub status: String,
    /// Сколько раз нажимали «Проверить» и сколько из них с провалом.
    pub attempts: u32,
    pub failures: u32,
    pub hints_total: u32,
    pub hints_shown: Vec<String>,
    /// Шаг зачтён; `forced` — его пропустил преподаватель.
    pub passed: bool,
    pub forced: bool,
    /// Сколько секунд провели на шаге.
    pub seconds: f64,
}

impl EditorStep {
    pub fn done(&self) -> bool {
        self.status == "done"
    }

    pub fn hints_left(&self) -> u32 {
        self.hints_total.saturating_sub(self.hints_shown.len() as u32)
    }
}

/// Картинка экскурсии с подписью.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Slide {
    /// Файл картинки урока: `img/trim-edges.png`.
    pub image: Option<String>,
    pub text: String,
}

/// Проверка шага.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EditorCheck {
    pub id: String,
    pub step_id: String,
    /// `hard` — обязательная, `soft` — мягкая.
    pub severity: String,
    pub message: String,
    pub theory: Option<String>,
    /// `live` — по снимкам проекта, `check` — по результату «Проверить».
    pub when: String,
    /// Чего ждём.
    pub target: String,
    /// Дорожки, на которые смотрит проверка: номер или имя.
    pub tracks: Vec<TrackRef>,
    pub status: CheckStatus,
    /// Что есть сейчас.
    pub value: String,
    pub detail: String,
}

impl EditorCheck {
    pub fn soft(&self) -> bool {
        self.severity == "soft"
    }

    /// Проверка смотрит на готовый файл: она считается только по «Проверить».
    pub fn on_result(&self) -> bool {
        self.when == "check"
    }
}

/// Дорожка: номер или имя.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum TrackRef {
    Index(i64),
    Name(String),
}

/// Проект ученика.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SessionProject {
    pub file: Option<String>,
    pub dir: String,
    /// Проект ученика открыт в REAPER сейчас.
    pub active: bool,
    /// Что открыто в REAPER, если не он.
    pub open_name: String,
    /// Инспектор присылает снимки.
    pub alive: bool,
}

/// Рендер ученика.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct RenderResult {
    pub file: String,
    pub name: String,
    pub measure: Option<Measure>,
    /// Когда сделан: по нему окно отличает новый рендер от старого.
    pub at: String,
    /// Проект менялся после рендера.
    pub stale: bool,
    pub error: Option<String>,
}

/// Эталон в ходе урока: есть ли и что намерено у его рендера.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SessionReference {
    pub available: bool,
    pub wav: bool,
    pub measure: Option<Measure>,
}

/// Цель урока по громкости.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Target {
    pub lufs: Option<f64>,
    pub true_peak: Option<f64>,
}

/// Измерения готового файла. Нет числа — его не намерили (у тишины нет громкости).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Measure {
    pub lufs: Option<f64>,
    pub true_peak: Option<f64>,
    pub peak: Option<f64>,
    pub clips: Option<f64>,
    pub clicks: Option<f64>,
    pub leading_silence: Option<f64>,
    pub trailing_silence: Option<f64>,
    pub duration: Option<f64>,
    pub noise_floor: Option<f64>,
    pub lra: Option<f64>,
}

/// Тест: после урока или мини-тест шага. До ответа у вопросов нет верного ответа и разбора.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Quiz {
    pub total: u32,
    pub answered: bool,
    pub correct: u32,
    pub items: Vec<QuizItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct QuizItem {
    pub q: String,
    pub options: Vec<String>,
    pub chosen: Option<usize>,
    pub answer: Option<usize>,
    pub correct: Option<bool>,
    pub why: String,
}

// --- снимок проекта от инспектора REAPER

/// Проект, открытый в REAPER: дорожки, элементы, маркеры, транспорт, настройки рендера.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ProjectState {
    /// Номер снимка.
    pub seq: u64,
    pub project: ProjectInfo,
    pub transport: Transport,
    pub master: MasterInfo,
    pub tracks: Vec<TrackInfo>,
    pub markers: Vec<MarkerInfo>,
    pub render: RenderInfo,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ProjectInfo {
    pub name: String,
    pub file: String,
    /// Есть несохранённые правки.
    pub dirty: bool,
    pub srate: f64,
    /// Частота проекта включена (иначе работает частота устройства).
    pub srate_use: bool,
    pub length: f64,
    pub last_action: String,
    pub tabs: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Transport {
    pub playing: bool,
    pub recording: bool,
    pub play_pos: f64,
    pub cursor: f64,
    /// Выделение времени: начало и конец; без выделения они равны.
    pub time_sel: Vec<f64>,
}

impl Transport {
    /// Где курсор: во время игры — место воспроизведения.
    pub fn head(&self) -> f64 {
        if self.playing {
            self.play_pos
        } else {
            self.cursor
        }
    }

    pub fn selection(&self) -> Option<(f64, f64)> {
        match self.time_sel.as_slice() {
            [a, b] if b > a => Some((*a, *b)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MasterInfo {
    pub vol: f64,
    pub fx: Vec<FxInfo>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TrackInfo {
    pub index: i64,
    pub name: String,
    /// Громкость, дБ.
    pub vol: f64,
    /// Панорама: −1…1.
    pub pan: f64,
    pub mute: bool,
    pub solo: f64,
    pub armed: bool,
    pub rec_input: f64,
    pub rec_mon: f64,
    pub folder_depth: i64,
    pub fx: Vec<FxInfo>,
    pub envelopes: Vec<EnvelopeInfo>,
    pub sends: Vec<SendInfo>,
    pub items: Vec<ItemInfo>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct FxInfo {
    pub name: String,
    pub enabled: bool,
    pub offline: bool,
}

impl FxInfo {
    /// Имя без рода и автора: «VST: ReaEQ (Cockos)» → «ReaEQ».
    pub fn label(&self) -> String {
        let mut name = self.name.trim();
        if let Some((kind, rest)) = name.split_once(':') {
            let kind = kind.trim().trim_end_matches(['i', 'I']).to_ascii_uppercase();
            if ["VST", "VST3", "JS", "AU", "CLAP", "DX"].contains(&kind.as_str()) {
                name = rest.trim();
            }
        }
        if name.ends_with(')') {
            if let Some(open) = name.rfind('(') {
                name = name[..open].trim_end();
            }
        }
        name.to_string()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct EnvelopeInfo {
    pub name: String,
    pub count: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SendInfo {
    pub dest: Option<i64>,
    pub vol: f64,
    pub mute: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ItemInfo {
    pub pos: f64,
    pub len: f64,
    pub fade_in: f64,
    pub fade_out: f64,
    /// Громкость элемента, дБ.
    pub vol: f64,
    pub mute: bool,
    pub selected: bool,
    pub take: Option<TakeInfo>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TakeInfo {
    pub name: String,
    pub offs: f64,
    pub rate: f64,
    pub chan_mode: i64,
    pub file: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MarkerInfo {
    pub name: String,
    pub pos: f64,
    pub end: Option<f64>,
    pub region: bool,
}

/// Настройки рендера проекта.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct RenderInfo {
    pub file: String,
    pub pattern: String,
    /// Формат в виде REAPER: base64 от перевёрнутого кода кодека.
    pub format: String,
    pub srate: f64,
    pub channels: f64,
    pub bounds: i64,
}

impl RenderInfo {
    /// Формат рендера словом.
    pub fn format_name(&self) -> String {
        match self.format.get(..4) {
            Some("ZXZh") => "WAV".into(),
            Some("bDNw") => "MP3".into(),
            Some("Y2Fs") => "FLAC".into(),
            Some("dmdn") => "OGG".into(),
            Some(sig) => format!("формат {sig}"),
            None => "как в проекте".into(),
        }
    }

    /// Что рендерится.
    pub fn bounds_name(&self) -> String {
        const NAMES: [&str; 6] = [
            "выделение времени (своё)",
            "весь проект",
            "выделение времени",
            "регионы",
            "выделенные элементы",
            "выделенные регионы",
        ];
        usize::try_from(self.bounds)
            .ok()
            .and_then(|i| NAMES.get(i))
            .map_or_else(|| self.bounds.to_string(), |s| s.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn empty_fields_take_defaults() {
        let session: EditorSession = lenient(json!({
            "mode": "editor", "regime": "practice", "status": "running", "activeStep": 1,
            "steps": [{ "id": "a", "title": "Края", "quiz": null, "theory": null, "hintsShown": [] }],
            "checks": [{ "id": "c", "stepId": "a", "status": "fail", "tracks": [1, "Речь"], "theory": null }],
            "project": { "file": null, "dir": "D:\\ученики\\Аня", "active": false, "openName": "", "alive": true },
            "result": { "file": "x.wav", "name": "x.wav", "measure": { "lufs": null, "truePeak": -1.5 }, "at": "t", "stale": false },
            "reference": { "available": false, "wav": false, "measure": null },
            "target": null, "quiz": null, "lastMessage": null,
        }))
        .unwrap();
        assert!(!session.learn() && !session.exam());
        assert_eq!(session.active_step, 1);
        assert_eq!(session.checks[0].status, CheckStatus::Fail);
        assert_eq!(
            session.checks[0].tracks,
            [TrackRef::Index(1), TrackRef::Name("Речь".into())]
        );
        assert!(
            !session.foreign(),
            "проекта ученика ещё нет — чужим ничто не считается"
        );
        let measure = session.result.unwrap().measure.unwrap();
        assert_eq!((measure.lufs, measure.true_peak), (None, Some(-1.5)));
        assert_eq!(session.last_message, "");
    }

    #[test]
    fn the_ribbon_is_shown_unless_the_lesson_says_no() {
        let lesson = |extra: Value| -> EditorLesson {
            let mut v = json!({ "kind": "editor", "id": "e1", "title": "Монтаж" });
            v.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            lenient(v).unwrap()
        };
        assert!(lesson(json!({})).ribbon());
        assert!(lesson(json!({ "ribbon": null })).ribbon());
        assert!(!lesson(json!({ "ribbon": false })).ribbon());
    }

    #[test]
    fn fx_names_lose_kind_and_maker() {
        let label = |name: &str| {
            FxInfo {
                name: name.into(),
                ..Default::default()
            }
            .label()
        };
        assert_eq!(label("VST: ReaEQ (Cockos)"), "ReaEQ");
        assert_eq!(label("VST3: Pro-Q 3 (FabFilter)"), "Pro-Q 3");
        assert_eq!(label("JS: loser/3BandEQ"), "loser/3BandEQ");
        assert_eq!(label("VSTi: ReaSynth (Cockos)"), "ReaSynth");
        assert_eq!(label("Моя цепочка"), "Моя цепочка");
    }

    #[test]
    fn render_settings_in_words() {
        let render = RenderInfo {
            format: "ZXZhdxgAAQ==".into(),
            bounds: 1,
            ..Default::default()
        };
        assert_eq!(render.format_name(), "WAV");
        assert_eq!(render.bounds_name(), "весь проект");
        assert_eq!(RenderInfo::default().format_name(), "как в проекте");
    }
}
