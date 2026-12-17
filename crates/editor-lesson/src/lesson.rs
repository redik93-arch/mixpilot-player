//! Урок: что написано в `lesson.yaml`.
//!
//! Формат тот же, что читает приложение MixPilot (формат v2, `kind: editor`): пока курс
//! переезжает из REAPER в редактор, один и тот же урок открывают обе программы. Два поля урока
//! называют файлы REAPER, и редактор читает их по-своему:
//!
//! - `template: template.rpp` — стартовый проект ученика. Редактор берёт файл с тем же именем и
//!   расширением `.mixproj`, а если его нет, кладёт запись урока целиком на одну дорожку;
//! - `reference: reference.rpp` — решение преподавателя. Редактор держит своё рядом:
//!   `reference.mixproj` и готовый файл `reference.wav`.
//!
//! Чтение строгое: незнакомое поле или значение не того вида — ошибка с местом, а не тихий
//! пропуск. Урок с опечаткой должен сломаться у автора, а не у ученика.

use mixpilot_editor_core::{BandKind, EffectType, Param};
use regex::{Regex, RegexBuilder};
use std::path::{Component, Path, PathBuf};
use yaml_rust2::yaml::Hash;
use yaml_rust2::{Yaml, YamlLoader};

/// Почему урок не прочитался. Текст — для автора урока.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LessonError(pub String);

impl std::fmt::Display for LessonError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LessonError {}

fn fail<T>(text: impl Into<String>) -> Result<T, LessonError> {
    Err(LessonError(text.into()))
}

/// Перечень с именами, как они пишутся в файле урока.
macro_rules! named {
    ($(#[$doc:meta])* $name:ident { $($variant:ident = $text:literal),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            /// Как значение пишется в файле урока.
            pub fn name(self) -> &'static str {
                match self {
                    $($name::$variant => $text),+
                }
            }

            fn parse(text: &str) -> Option<$name> {
                match text {
                    $($text => Some($name::$variant),)+
                    _ => None,
                }
            }

            fn choices() -> String {
                [$($text),+].join(", ")
            }
        }
    };
}

named!(
    /// Жёсткая проверка не пускает дальше, мягкая оставляет замечание.
    Severity { Hard = "hard", Soft = "soft" }
);

named!(
    /// Как урок идёт в окне редактора: панелью справа (`pane`) или подсказками, которые
    /// всплывают у нужного места окна (`tour`): так знакомят с самим окном.
    View { Pane = "pane", Tour = "tour" }
);

named!(
    /// Место окна редактора, у которого всплывает подсказка урока: поле `anchor` у шага и у
    /// картинки с подписью. Части дорожки — у первой дорожки проекта.
    Anchor {
        Menu = "menu",
        MenuFile = "menu-file",
        MenuEdit = "menu-edit",
        MenuView = "menu-view",
        MenuInsert = "menu-insert",
        MenuItem = "menu-item",
        MenuTrack = "menu-track",
        MenuTransport = "menu-transport",
        MenuLesson = "menu-lesson",
        ProjectInfo = "project-info",
        Toolbar = "toolbar",
        ToolNew = "tool-new",
        ToolOpen = "tool-open",
        ToolSave = "tool-save",
        ToolSettings = "tool-settings",
        ToolUndo = "tool-undo",
        ToolRedo = "tool-redo",
        ToolImport = "tool-import",
        ToolExport = "tool-export",
        ToolSnap = "tool-snap",
        ToolCrossfade = "tool-crossfade",
        ToolSplit = "tool-split",
        ToolDelete = "tool-delete",
        ToolDeleteArea = "tool-delete-area",
        ToolMarker = "tool-marker",
        ToolRegion = "tool-region",
        ToolEnvelope = "tool-envelope",
        Ruler = "ruler",
        Master = "master",
        MasterMute = "master-mute",
        MasterVolume = "master-volume",
        MasterMeter = "master-meter",
        Tracks = "tracks",
        NewTrack = "new-track",
        Track = "track",
        TrackName = "track-name",
        Mute = "mute",
        Solo = "solo",
        Fx = "fx",
        Volume = "volume",
        Pan = "pan",
        Envelope = "envelope",
        Meter = "meter",
        Lane = "lane",
        Scrollbar = "scrollbar",
        Zoom = "zoom",
        Transport = "transport",
        Home = "home",
        Stop = "stop",
        Play = "play",
        Pause = "pause",
        Repeat = "repeat",
        End = "end",
        Clock = "clock",
        Selection = "selection",
        MixerButton = "mixer-button",
        Mixer = "mixer",
    }
);

impl Anchor {
    /// Все места окна, по порядку.
    pub const ALL: [Anchor; 57] = [
        Anchor::Menu,
        Anchor::MenuFile,
        Anchor::MenuEdit,
        Anchor::MenuView,
        Anchor::MenuInsert,
        Anchor::MenuItem,
        Anchor::MenuTrack,
        Anchor::MenuTransport,
        Anchor::MenuLesson,
        Anchor::ProjectInfo,
        Anchor::Toolbar,
        Anchor::ToolNew,
        Anchor::ToolOpen,
        Anchor::ToolSave,
        Anchor::ToolSettings,
        Anchor::ToolUndo,
        Anchor::ToolRedo,
        Anchor::ToolImport,
        Anchor::ToolExport,
        Anchor::ToolSnap,
        Anchor::ToolCrossfade,
        Anchor::ToolSplit,
        Anchor::ToolDelete,
        Anchor::ToolDeleteArea,
        Anchor::ToolMarker,
        Anchor::ToolRegion,
        Anchor::ToolEnvelope,
        Anchor::Ruler,
        Anchor::Master,
        Anchor::MasterMute,
        Anchor::MasterVolume,
        Anchor::MasterMeter,
        Anchor::Tracks,
        Anchor::NewTrack,
        Anchor::Track,
        Anchor::TrackName,
        Anchor::Mute,
        Anchor::Solo,
        Anchor::Fx,
        Anchor::Volume,
        Anchor::Pan,
        Anchor::Envelope,
        Anchor::Meter,
        Anchor::Lane,
        Anchor::Scrollbar,
        Anchor::Zoom,
        Anchor::Transport,
        Anchor::Home,
        Anchor::Stop,
        Anchor::Play,
        Anchor::Pause,
        Anchor::Repeat,
        Anchor::End,
        Anchor::Clock,
        Anchor::Selection,
        Anchor::MixerButton,
        Anchor::Mixer,
    ];
}

named!(
    /// Что проверка читает у элемента.
    ItemProp {
        Count = "count",
        Start = "start",
        End = "end",
        Length = "length",
        SrcStart = "srcStart",
        SrcEnd = "srcEnd",
        FadeIn = "fadeIn",
        FadeOut = "fadeOut",
        FadeInShape = "fadeInShape",
        FadeOutShape = "fadeOutShape",
        Vol = "vol",
        TakeVol = "takeVol",
        Mute = "mute",
        ChanMode = "chanMode",
        File = "file",
        Name = "name",
        Takes = "takes",
        Rate = "rate",
    }
);

named!(MarkerProp {
    Exists = "exists",
    Pos = "pos",
    End = "end",
    Length = "length",
    Count = "count",
});

named!(
    /// Что проверка читает у эффекта дорожки.
    FxProp {
        Exists = "exists",
        Enabled = "enabled",
        Position = "position",
        Param = "param",
        Band = "band",
    }
);

named!(
    /// Поле полосы эквалайзера: включена ли, частота, усиление и ширина (`q`, в октавах, как
    /// ширина полосы у эквалайзера REAPER).
    BandField {
        Enabled = "enabled",
        Freq = "freq",
        Gain = "gain",
        Q = "q",
    }
);

/// Параметр эффекта в проверке: по названию или по номеру у эффекта REAPER.
#[derive(Debug, Clone, PartialEq)]
pub enum ParamRef {
    Name(String),
    Number(i64),
}

/// Какие полосы эквалайзера ищет проверка: виды через «|» (`notch|peak` — любая из них) или
/// номер вида, как у эквалайзера REAPER: 0 — ФВЧ, 1 — низкая полка, 2 — полоса, 3 — вырез,
/// 4 — высокая полка, 5 — ФНЧ.
#[derive(Debug, Clone, PartialEq)]
pub struct BandSel {
    pub kinds: Vec<BandKind>,
}

impl BandSel {
    /// Виды словами: «Вырез / Полоса».
    pub fn title(&self) -> String {
        self.kinds
            .iter()
            .map(|kind| kind.title())
            .collect::<Vec<_>>()
            .join(" / ")
    }
}

/// Эффект редактора, который проверка ищет по имени. Уроки называют эффекты по-своему, часто
/// именами эффектов REAPER: эквалайзер узнаётся по «eq» и «эквал», шумоподавление — по «fir»,
/// «denois», «noise» и «шум», гейт — по «gate» и «гейт», де-эссер — по «de-ess», «deess» и
/// «де-эсс», компрессор — по «comp» и «компрес», лимитер — по «limit» и «лимит», ревербератор —
/// по «verb» и «реверб», а любой эффект — по части своего названия в редакторе, русского или
/// английского. `None` — такого эффекта в редакторе нет.
pub fn effect_type_of(name: &str) -> Option<EffectType> {
    let name = name.trim().to_lowercase();
    if name.is_empty() {
        return None;
    }
    let says = |words: &[&str]| words.iter().any(|word| name.contains(word));
    // «noise gate» — гейт, а не шумоподавление
    if says(&["gate", "гейт"]) {
        return Some(EffectType::Gate);
    }
    // де-эссер раньше остальных: его называют и «de-esser (compressor)»
    if says(&["de-ess", "deess", "de ess", "де-эсс", "деэсс", "де эсс"]) {
        return Some(EffectType::DeEsser);
    }
    if says(&["eq", "эквал"]) {
        return Some(EffectType::Equalizer);
    }
    if says(&["fir", "denois", "noise", "шум"]) {
        return Some(EffectType::Denoise);
    }
    if says(&["comp", "компрес"]) {
        return Some(EffectType::Compressor);
    }
    if says(&["limit", "лимит"]) {
        return Some(EffectType::Limiter);
    }
    if says(&["verb", "реверб"]) {
        return Some(EffectType::Reverb);
    }
    EffectType::ALL.into_iter().find(|kind| {
        kind.title().to_lowercase().contains(&name) || kind.english().to_lowercase().contains(&name)
    })
}

/// Параметр эффекта по названию: сначала точное совпадение русского или английского названия
/// (регистр не важен), потом часть названия.
pub fn find_param<'a>(params: &'a [Param], name: &str) -> Option<&'a Param> {
    let name = name.trim().to_lowercase();
    let called = |param: &Param| [param.name, param.english].map(str::to_lowercase);
    params
        .iter()
        .find(|param| called(param).contains(&name))
        .or_else(|| {
            params
                .iter()
                .find(|param| called(param).iter().any(|title| title.contains(&name)))
        })
}

const EFFECTS_THERE: &str =
    "есть эквалайзер, шумоподавление, гейт, компрессор, де-эссер, лимитер и ревербератор";

named!(
    /// Что проверка читает у огибающей: число точек, громкость каждой точки, размах громкости.
    EnvelopeProp {
        Count = "count",
        Value = "value",
        Range = "range",
    }
);

named!(TrackProp {
    Count = "count",
    Exists = "exists",
    Name = "name",
    Vol = "vol",
    Pan = "pan",
    Mute = "mute",
    Solo = "solo",
    Armed = "armed",
    RecInput = "recInput",
    RecMon = "recMon",
    FolderDepth = "folderDepth",
    Sends = "sends",
    SendTo = "sendTo",
    FxCount = "fxCount",
    Items = "items",
});

named!(ProjectProp {
    Srate = "srate",
    Saved = "saved",
    File = "file",
    Folder = "folder",
    Length = "length",
    Tabs = "tabs",
    Tracks = "tracks",
    TimeSel = "timeSel",
    Cursor = "cursor",
    MediaInside = "mediaInside",
});

named!(
    /// Что ученик делал за шаг.
    SeenWhat {
        Playing = "playing",
        Paused = "paused",
        Repeat = "repeat",
        Mute = "mute",
        Solo = "solo",
        Pan = "pan",
        Vol = "vol",
        TimeSel = "timeSel",
        CursorMoved = "cursorMoved",
    }
);

named!(RenderProp {
    Exists = "exists",
    Format = "format",
    Srate = "srate",
    Channels = "channels",
    Bounds = "bounds",
    Normalize = "normalize",
    Dither = "dither",
    Folder = "folder",
    Name = "name",
});

named!(
    /// Что проверка читает в измерении готового файла.
    ResultProp {
        Lufs = "lufs",
        TruePeak = "truePeak",
        Peak = "peak",
        Clips = "clips",
        ClippedSamples = "clippedSamples",
        LeadingSilence = "leadingSilence",
        TrailingSilence = "trailingSilence",
        Duration = "duration",
        NoiseFloor = "noiseFloor",
        Lra = "lra",
        LufsShortTermMax = "lufsShortTermMax",
        LufsMomentaryMax = "lufsMomentaryMax",
        Srate = "srate",
        Channels = "channels",
        Bits = "bits",
        RmsSpread = "rmsSpread",
        DcOffset = "dcOffset",
        Clicks = "clicks",
        ChannelDiff = "channelDiff",
        Correlation = "correlation",
        ChannelMin = "channelMin",
        SpeechBand = "speechBand",
        Hum = "hum",
        Ring = "ring",
        Rings = "rings",
    }
);

named!(SourceProp {
    Removed = "removed",
    Kept = "kept",
    Order = "order",
});

named!(RelativeProp { Vol = "vol", Pan = "pan" });

named!(RenderFormat {
    Wav = "wav",
    Mp3 = "mp3",
    Flac = "flac",
});

named!(RenderBounds {
    Project = "project",
    TimeSel = "timesel",
});

/// Когда проверка считается: по ходу работы или только по кнопке «Проверить».
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    /// По каждой перемене проекта: живые галочки.
    Live,
    /// По готовому файлу, после «Проверить».
    Check,
}

/// Дорожка, на которую смотрит проверка.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrackRef {
    /// Номер сверху вниз, с единицы.
    Number(usize),
    Name(String),
    Master,
}

/// Какие элементы дорожки проверять.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemSel {
    All,
    First,
    Last,
    /// По порядку на ленте, с единицы.
    Nth(usize),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Equals {
    Number(f64),
    Flag(bool),
    Text(String),
}

/// С чем сравнивать «рядом с».
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Near {
    /// С тем же значением в решении преподавателя.
    Reference,
    Value(f64),
}

/// Условие на разницу, а не на само значение.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Versus {
    /// Готовый файл против записи урока.
    Material,
    /// Готовый файл против готового файла преподавателя.
    Reference,
}

/// Условие на значение. Пустое условие выполняется всегда: проверка только показывает значение.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Cond {
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub equals: Option<Equals>,
    /// Образец (регулярное выражение, регистр букв не важен).
    pub matches: Option<String>,
    pub near: Option<Near>,
    pub tolerance: Option<f64>,
    pub vs: Option<Versus>,
}

impl Cond {
    pub fn is_empty(&self) -> bool {
        self.min.is_none()
            && self.max.is_none()
            && self.equals.is_none()
            && self.matches.is_none()
            && self.near.is_none()
    }

    /// То же условие на саму разницу: без пометки, с чем сравнивали.
    pub fn without_versus(&self) -> Cond {
        Cond {
            vs: None,
            ..self.clone()
        }
    }
}

/// Имя огибающей громкости: `Volume`, `Громкость` и похожие. Других огибающих в редакторе нет.
pub fn is_volume_envelope(name: &str) -> bool {
    let name = name.to_lowercase();
    name.contains("volume") || name.contains("громкост")
}

/// Образец из условия `matches`, готовый к сравнению.
pub fn pattern(text: &str) -> Result<Regex, regex::Error> {
    RegexBuilder::new(text).case_insensitive(true).build()
}

#[derive(Debug, Clone, PartialEq)]
pub enum CheckKind {
    Item {
        track: TrackRef,
        item: ItemSel,
        prop: ItemProp,
    },
    /// Промежутки между соседними элементами дорожки, а с `overlap` — их наложения.
    Gap {
        track: TrackRef,
        overlap: bool,
    },
    /// Эффект дорожки по имени: есть ли он, включён ли, где в цепочке (а с `before` — выше ли
    /// другого), его параметр, полоса эквалайзера и её поле.
    Fx {
        track: TrackRef,
        name: String,
        prop: FxProp,
        param: Option<ParamRef>,
        band: Option<BandSel>,
        field: BandField,
        before: Option<String>,
    },
    /// Огибающая дорожки по имени (`Volume`). `from` и `to` — окно в секундах: проверяются
    /// только точки в нём.
    Envelope {
        track: TrackRef,
        name: String,
        prop: EnvelopeProp,
        from: Option<f64>,
        to: Option<f64>,
    },
    /// Маркер, а с `region` — регион.
    Marker {
        region: bool,
        name: Option<String>,
        prop: MarkerProp,
    },
    Track {
        track: Option<TrackRef>,
        prop: TrackProp,
        to: Option<TrackRef>,
    },
    Project {
        prop: ProjectProp,
    },
    /// Какие действия ученик делал (или не делал) за шаг.
    Action {
        names: Vec<String>,
        used: bool,
    },
    Seen {
        what: SeenWhat,
        track: Option<TrackRef>,
    },
    Render {
        prop: RenderProp,
    },
    Result {
        prop: ResultProp,
    },
    /// Разница одного свойства двух дорожек.
    Relative {
        a: (TrackRef, RelativeProp),
        b: (TrackRef, RelativeProp),
    },
    /// Что из записи звучит на дорожке.
    Source {
        track: TrackRef,
        prop: SourceProp,
        /// Отрезки записи в секундах; без них отрезки берутся из решения преподавателя.
        intervals: Option<Vec<(f64, f64)>>,
        file: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    pub id: String,
    pub severity: Severity,
    /// Что должно быть сделано, словами для ученика.
    pub message: String,
    /// Файл теории в папке `theory`, который объясняет эту проверку.
    pub theory: Option<String>,
    pub when: When,
    /// Проверка этого же шага, после которой считается эта (поле `after`): пока та не выполнена,
    /// эта ждёт. Так пишут «верни как было»: «M выключена обратно» ждёт «Кнопку M нажимали» и не
    /// стоит выполненной, пока кнопку ещё не трогали.
    pub after: Option<String>,
    pub cond: Cond,
    pub kind: CheckKind,
}

impl Check {
    /// Вид проверки, как он пишется в файле урока и в отчёте.
    pub fn type_name(&self) -> &'static str {
        match &self.kind {
            CheckKind::Item { .. } => "item",
            CheckKind::Gap { overlap: false, .. } => "gap",
            CheckKind::Gap { overlap: true, .. } => "overlap",
            CheckKind::Fx { .. } => "fx",
            CheckKind::Envelope { .. } => "envelope",
            CheckKind::Marker { region: false, .. } => "marker",
            CheckKind::Marker { region: true, .. } => "region",
            CheckKind::Track { .. } => "track",
            CheckKind::Project { .. } => "project",
            CheckKind::Action { .. } => "action",
            CheckKind::Seen { .. } => "seen",
            CheckKind::Render { .. } => "render",
            CheckKind::Result { .. } => "result",
            CheckKind::Relative { .. } => "relative",
            CheckKind::Source { .. } => "source",
        }
    }

    /// Проверке нужно решение преподавателя.
    pub fn uses_reference(&self) -> bool {
        self.cond.near == Some(Near::Reference)
            || self.cond.vs == Some(Versus::Reference)
            || matches!(
                &self.kind,
                CheckKind::Source { prop, intervals: None, .. } if *prop != SourceProp::Order
            )
    }

    /// Почему редактор пока не может посчитать эту проверку. `None` — может.
    ///
    /// Формат урока описывает и то, чего в редакторе ещё нет: эффекты, огибающие, посылы, запись
    /// со входов. Такой урок читается, но пройти его в редакторе пока нельзя.
    pub fn unsupported(&self) -> Option<String> {
        let master = |track: &TrackRef| {
            (*track == TrackRef::Master)
                .then(|| "у мастера в редакторе только громкость и заглушение".to_string())
        };
        match &self.kind {
            CheckKind::Item { track, prop, .. } => master(track).or_else(|| match prop {
                ItemProp::FadeInShape | ItemProp::FadeOutShape => {
                    Some("формы фейдов в редакторе названы иначе, чем в REAPER".to_string())
                }
                ItemProp::TakeVol => Some("у элемента в редакторе одна громкость (vol)".to_string()),
                _ => None,
            }),
            CheckKind::Gap { track, .. } | CheckKind::Source { track, .. } => master(track),
            CheckKind::Fx {
                track,
                name,
                prop,
                param,
                before,
                ..
            } => {
                if *track == TrackRef::Master {
                    return Some("эффектов у мастера в редакторе нет".to_string());
                }
                let Some(kind) = effect_type_of(name) else {
                    return Some(format!("эффекта «{name}» в редакторе нет: {EFFECTS_THERE}"));
                };
                if let Some(before) = before.as_ref().filter(|before| effect_type_of(before).is_none()) {
                    return Some(format!("эффекта «{before}» в редакторе нет: {EFFECTS_THERE}"));
                }
                match (prop, param) {
                    (FxProp::Param, Some(ParamRef::Number(_))) => Some(
                        "параметр назван номером у эффекта REAPER, а в редакторе параметры ищутся по названию"
                            .to_string(),
                    ),
                    (FxProp::Param, Some(ParamRef::Name(param)))
                        if find_param(&kind.fresh().params(), param).is_none() =>
                    {
                        Some(format!(
                            "у эффекта «{}» в редакторе нет параметра «{param}»",
                            kind.title()
                        ))
                    }
                    (FxProp::Band, _) if kind != EffectType::Equalizer => Some(format!(
                        "полосы в редакторе есть только у эквалайзера, а «{name}» здесь — {}",
                        kind.title().to_lowercase()
                    )),
                    _ => None,
                }
            }
            CheckKind::Envelope { track, name, .. } => master(track).or_else(|| {
                (!is_volume_envelope(name))
                    .then(|| "в редакторе у дорожки есть только огибающая громкости (Volume)".to_string())
            }),
            CheckKind::Marker { .. } | CheckKind::Action { .. } => None,
            CheckKind::Track { track, prop, .. } => match prop {
                TrackProp::Armed | TrackProp::RecInput | TrackProp::RecMon => {
                    Some("записи со входов в редакторе пока нет".to_string())
                }
                TrackProp::FolderDepth => Some("папок дорожек в редакторе пока нет".to_string()),
                TrackProp::Sends | TrackProp::SendTo => Some("посылов в редакторе пока нет".to_string()),
                TrackProp::FxCount => track
                    .as_ref()
                    .filter(|track| **track == TrackRef::Master)
                    .map(|_| "эффектов у мастера в редакторе нет".to_string()),
                TrackProp::Exists | TrackProp::Vol | TrackProp::Mute => None,
                _ => track.as_ref().and_then(master),
            },
            CheckKind::Project { prop } => match prop {
                ProjectProp::Tabs => Some("в редакторе открыт один проект, вкладок нет".to_string()),
                _ => None,
            },
            CheckKind::Seen { what, track } => match what {
                SeenWhat::Paused => Some("паузы в редакторе нет: стоп оставляет курсор на месте".to_string()),
                SeenWhat::Mute | SeenWhat::Vol => None,
                _ => track.as_ref().and_then(master),
            },
            CheckKind::Render { prop } => (*prop != RenderProp::Exists).then(|| {
                "настроек готового файла в редакторе нет: он всегда WAV, стерео, 24 бита, весь проект"
                    .to_string()
            }),
            CheckKind::Result { .. } => None,
            CheckKind::Relative { a, b } => master(&a.0).or_else(|| master(&b.0)),
        }
    }
}

/// Картинка с подписью: объяснение перед заданием шага.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slide {
    /// Файл картинки относительно папки `theory`.
    pub image: Option<String>,
    pub text: String,
    /// У какого места окна подпись всплывает, когда урок идёт подсказками.
    pub anchor: Option<Anchor>,
}

/// Вопрос теста.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub q: String,
    pub options: Vec<String>,
    /// Номер верного варианта, с нуля.
    pub answer: usize,
    /// Разбор: почему верен этот вариант.
    pub why: String,
    pub theory: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub id: String,
    pub title: String,
    /// Задание.
    pub text: String,
    pub theory: Option<String>,
    /// Какой кусок скринкаста урока относится к шагу, секунды.
    pub screencast: Option<(f64, f64)>,
    /// Подсказки по порядку: каждая следующая подробнее.
    pub hints: Vec<String>,
    pub checks: Vec<Check>,
    pub slides: Vec<Slide>,
    /// Мини-тест после задания.
    pub quiz: Vec<Question>,
    /// У какого места окна всплывает задание, когда урок идёт подсказками.
    pub anchor: Option<Anchor>,
}

/// К каким числам ведёт урок в готовом файле.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Target {
    pub lufs: Option<f64>,
    pub true_peak: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RenderSpec {
    pub format: RenderFormat,
    pub srate: Option<u32>,
    pub channels: Option<u16>,
    pub bounds: RenderBounds,
    pub target: Option<Target>,
}

/// Формат записи урока: для подстановок в текст и для «частота проекта как у записи».
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioFormat {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits: u16,
}

/// Что читающий урок спрашивает у диска. Тесты подставляют свой диск.
pub trait Disk {
    fn exists(&self, path: &Path) -> bool;
    /// Формат записи WAV или причина, по которой она не читается.
    fn audio_format(&self, path: &Path) -> Result<AudioFormat, String>;
}

/// Настоящий диск.
pub struct RealDisk;

impl Disk for RealDisk {
    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn audio_format(&self, path: &Path) -> Result<AudioFormat, String> {
        let file = mixpilot_editor_audio::WavFile::open(path).map_err(|e| e.to_string())?;
        let info = file.info();
        Ok(AudioFormat {
            sample_rate: info.sample_rate,
            channels: info.channels,
            bits: info.bits(),
        })
    }
}

/// Где лежит решение преподавателя. Пути названы всегда, записано решение или нет.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferenceFiles {
    /// Проект преподавателя.
    pub project: PathBuf,
    /// Его готовый файл.
    pub wav: PathBuf,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Lesson {
    pub id: String,
    pub title: String,
    pub description: String,
    pub module: String,
    /// Номер в программе курса (1.1, 1.2…); ноль — не задан.
    pub order: f64,
    /// Папка урока.
    pub dir: PathBuf,
    pub theory_dir: PathBuf,
    /// Отпечаток файла урока, 16 знаков SHA-256: по нему видно, какую редакцию урока проходили.
    pub rev: String,
    /// Запись урока.
    pub material: Option<PathBuf>,
    /// У урока свой проект ученика. Без него урок идёт в том проекте, который открыт.
    pub own_project: bool,
    /// Стартовый проект ученика для редактора. Если файла нет, проект собирается из записи.
    pub template: Option<PathBuf>,
    pub reference: ReferenceFiles,
    pub screencast: Option<PathBuf>,
    pub render: Option<RenderSpec>,
    /// После скольких неудачных проверок шага можно посмотреть решение.
    pub solution_after: u32,
    /// Показывать ли ленту проекта рядом с заданием (в редакторе лента видна всегда).
    pub ribbon: bool,
    /// Панелью справа или подсказками поверх окна.
    pub view: View,
    pub steps: Vec<Step>,
    /// Тест после последнего шага.
    pub quiz: Vec<Question>,
}

/// Файл урока в его папке.
pub const FILE: &str = "lesson.yaml";
/// Файл того же урока для этого редактора. Пока курс идёт и в REAPER, и в редакторе, у урока
/// бывают два текста: `lesson.yaml` рассказывает про REAPER, этот — про окно редактора. Папка,
/// id и зачёт в курсе у них общие, а редактор, если этот файл есть, берёт его.
pub const NATIVE_FILE: &str = "lesson.native.yaml";

impl Lesson {
    /// Какой файл урока в папке `dir` читает редактор: свой, если он есть, иначе общий.
    pub fn file_in(dir: &Path) -> PathBuf {
        let native = dir.join(NATIVE_FILE);
        if native.is_file() {
            native
        } else {
            dir.join(FILE)
        }
    }

    /// Прочитать урок из папки.
    pub fn load(dir: &Path) -> Result<Lesson, LessonError> {
        let file = Lesson::file_in(dir);
        let bytes = match std::fs::read(&file) {
            Ok(bytes) => bytes,
            Err(e) => return fail(format!("файл урока {} не читается: {e}", file.display())),
        };
        let Ok(text) = String::from_utf8(bytes.clone()) else {
            return fail(format!(
                "файл урока {} записан не в UTF-8: сохраните его в этой кодировке",
                file.display()
            ));
        };
        let dir = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
        let native = file.file_name().is_some_and(|name| name == NATIVE_FILE);
        let mut lesson = Lesson::parse(&dir, &text, &RealDisk).map_err(|e| {
            if !native {
                return e;
            }
            // ошибка своего файла урока: автор должен знать, что править надо его, а не lesson.yaml
            let why = e.0.strip_prefix("lesson.yaml ").unwrap_or(&e.0);
            LessonError(format!("{NATIVE_FILE}: {why}"))
        })?;
        lesson.rev = crate::stamp::revision(&bytes);
        Ok(lesson)
    }

    /// Разобрать текст урока. `dir` — папка, в которой он лежит: от неё считаются пути к записи,
    /// теории и решению.
    pub fn parse(dir: &Path, text: &str, disk: &dyn Disk) -> Result<Lesson, LessonError> {
        let docs = match YamlLoader::load_from_str(text) {
            Ok(docs) => docs,
            Err(e) => {
                return fail(format!(
                    "lesson.yaml не читается: строка {}, знак {}: {}",
                    e.marker().line(),
                    e.marker().col() + 1,
                    e.info()
                ))
            }
        };
        let Some(doc) = docs.first() else {
            return fail("lesson.yaml пуст");
        };
        let mut lesson = Reader {
            dir,
            disk,
            format: None,
        }
        .lesson(doc)?;
        lesson.rev = crate::stamp::revision(text.as_bytes());
        Ok(lesson)
    }

    pub fn step(&self, id: &str) -> Option<&Step> {
        self.steps.iter().find(|step| step.id == id)
    }

    fn checks(&self) -> impl Iterator<Item = &Check> {
        self.steps.iter().flat_map(|step| step.checks.iter())
    }

    /// Есть проверки, которым нужно решение преподавателя.
    pub fn uses_reference(&self) -> bool {
        self.checks().any(Check::uses_reference)
    }

    /// Есть проверки по готовому файлу: «Проверить» собирает его.
    pub fn uses_render(&self) -> bool {
        self.checks().any(|check| check.when == When::Check)
    }

    /// Есть проверки «против записи урока»: запись нужно измерить.
    pub fn uses_material_measure(&self) -> bool {
        self.checks().any(|check| check.cond.vs == Some(Versus::Material))
    }

    /// Название урока вместе с модулем.
    pub fn full_title(&self) -> String {
        if self.module.is_empty() {
            self.title.clone()
        } else {
            format!("{} · {}", self.module, self.title)
        }
    }

    /// Чего уроку не хватает в редакторе, чтобы его можно было пройти: настройки готового файла,
    /// которых редактор не умеет, и жёсткие проверки, которые он не может посчитать. Мягкие
    /// проверки урок не останавливают: они показываются как непроверяемые.
    pub fn blockers(&self) -> Vec<String> {
        let mut list = Vec::new();
        if let Some(render) = &self.render {
            if render.format != RenderFormat::Wav {
                list.push(format!(
                    "готовый файл урока — {}, а редактор пока пишет только WAV",
                    render.format.name()
                ));
            }
            if render.bounds != RenderBounds::Project {
                list.push("готовый файл урока — выделение времени, а редактор пишет весь проект".to_string());
            }
            if render.channels.is_some_and(|channels| channels != 2) {
                list.push("готовый файл урока — моно, а редактор пишет стерео".to_string());
            }
            if render.srate.is_some() {
                list.push(
                    "у готового файла урока задана частота, а редактор пишет на частоте проекта".into(),
                );
            }
        }
        for step in &self.steps {
            for check in &step.checks {
                if check.severity == Severity::Hard {
                    if let Some(why) = check.unsupported() {
                        list.push(format!("шаг «{}», проверка «{}»: {why}", step.id, check.id));
                    }
                }
            }
        }
        list
    }
}

/// Привести путь к виду без `..` и `.`: по нему записи сравниваются и показываются.
pub fn normalized(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Путь рядом с названным, с другим расширением: `reference.rpp` → `reference.mixproj`.
fn sibling(path: &Path, extension: &str) -> PathBuf {
    path.with_extension(extension)
}

const ID_HINT: &str = "строчные латинские буквы, цифры и дефис, например edit-trim-01";

fn is_id(text: &str) -> bool {
    let mut chars = text.chars();
    let first_ok = chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    first_ok && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Поля одного блока файла урока. Каждое прочитанное поле отмечается; в конце незнакомые поля
/// называются ошибкой.
struct Fields<'a> {
    map: &'a Hash,
    place: String,
    known: Vec<&'static str>,
}

impl<'a> Fields<'a> {
    fn new(yaml: &'a Yaml, place: impl Into<String>) -> Result<Fields<'a>, LessonError> {
        let place = place.into();
        match yaml {
            Yaml::Hash(map) => Ok(Fields {
                map,
                place,
                known: Vec::new(),
            }),
            _ => fail(format!("{place}: здесь нужен блок полей («имя: значение»)")),
        }
    }

    fn get(&mut self, key: &'static str) -> Result<Option<&'a Yaml>, LessonError> {
        self.known.push(key);
        match self.map.get(&Yaml::String(key.to_string())) {
            None => Ok(None),
            Some(Yaml::Null) => fail(format!("{}: поле {key} пустое", self.place)),
            Some(value) => Ok(Some(value)),
        }
    }

    fn need(&mut self, key: &'static str) -> Result<&'a Yaml, LessonError> {
        match self.get(key)? {
            Some(value) => Ok(value),
            None => fail(format!("{}: нет поля {key}", self.place)),
        }
    }

    fn text(&mut self, key: &'static str) -> Result<Option<String>, LessonError> {
        match self.get(key)? {
            None => Ok(None),
            Some(Yaml::String(text)) => Ok(Some(text.clone())),
            Some(_) => fail(format!(
                "{}: в поле {key} нужен текст; число или слово true возьмите в кавычки",
                self.place
            )),
        }
    }

    /// Текст, в котором есть хоть что-то.
    fn words(&mut self, key: &'static str) -> Result<Option<String>, LessonError> {
        match self.text(key)? {
            Some(text) if text.trim().is_empty() => fail(format!("{}: поле {key} пустое", self.place)),
            other => Ok(other),
        }
    }

    fn need_words(&mut self, key: &'static str) -> Result<String, LessonError> {
        match self.words(key)? {
            Some(text) => Ok(text),
            None => fail(format!("{}: нет поля {key}", self.place)),
        }
    }

    fn number(&mut self, key: &'static str) -> Result<Option<f64>, LessonError> {
        match self.get(key)? {
            None => Ok(None),
            Some(value) => match as_number(value) {
                Some(number) => Ok(Some(number)),
                None => fail(format!("{}: в поле {key} нужно число", self.place)),
            },
        }
    }

    fn whole(&mut self, key: &'static str, min: i64) -> Result<Option<i64>, LessonError> {
        match self.get(key)? {
            None => Ok(None),
            Some(value) => match as_whole(value) {
                Some(number) if number >= min => Ok(Some(number)),
                _ => fail(format!(
                    "{}: в поле {key} нужно целое число не меньше {min}",
                    self.place
                )),
            },
        }
    }

    fn flag(&mut self, key: &'static str) -> Result<Option<bool>, LessonError> {
        match self.get(key)? {
            None => Ok(None),
            Some(Yaml::Boolean(flag)) => Ok(Some(*flag)),
            Some(_) => fail(format!("{}: в поле {key} нужно true или false", self.place)),
        }
    }

    fn list(&mut self, key: &'static str) -> Result<Option<&'a Vec<Yaml>>, LessonError> {
        match self.get(key)? {
            None => Ok(None),
            Some(Yaml::Array(list)) => Ok(Some(list)),
            Some(_) => fail(format!("{}: в поле {key} нужен список", self.place)),
        }
    }

    /// Одно из названных слов.
    fn choice<T>(
        &mut self,
        key: &'static str,
        parse: fn(&str) -> Option<T>,
        choices: fn() -> String,
    ) -> Result<Option<T>, LessonError> {
        let Some(value) = self.get(key)? else {
            return Ok(None);
        };
        match value.as_str().and_then(parse) {
            Some(found) => Ok(Some(found)),
            None => fail(format!(
                "{}: в поле {key} стоит {}, а нужно одно из: {}",
                self.place,
                shown(value),
                choices()
            )),
        }
    }

    fn track(&mut self, key: &'static str) -> Result<Option<TrackRef>, LessonError> {
        match self.get(key)? {
            None => Ok(None),
            Some(value) => match track_ref(value) {
                Some(track) => Ok(Some(track)),
                None => fail(format!(
                    "{}: в поле {key} нужна дорожка: номер с единицы, имя или master",
                    self.place
                )),
            },
        }
    }

    fn need_track(&mut self, key: &'static str) -> Result<TrackRef, LessonError> {
        match self.track(key)? {
            Some(track) => Ok(track),
            None => fail(format!("{}: не названа дорожка (поле {key})", self.place)),
        }
    }

    /// Все поля прочитаны: что осталось, того формат не знает.
    fn finish(self) -> Result<(), LessonError> {
        for key in self.map.keys() {
            let Yaml::String(name) = key else {
                return fail(format!(
                    "{}: имя поля должно быть словом, а стоит {}",
                    self.place,
                    shown(key)
                ));
            };
            if !self.known.contains(&name.as_str()) {
                return fail(format!(
                    "{}: незнакомое поле {name}. Поля здесь: {}",
                    self.place,
                    self.known.join(", ")
                ));
            }
        }
        Ok(())
    }
}

/// Полосы, которые ищет проверка: `band` словами через «|» или номером вида.
fn band_sel(value: &Yaml, place: &str) -> Result<BandSel, LessonError> {
    let words = || {
        BandKind::ALL
            .iter()
            .map(|kind| kind.code())
            .collect::<Vec<_>>()
            .join(", ")
    };
    match value {
        Yaml::String(text) => {
            let mut kinds = Vec::new();
            for word in text.split('|') {
                match BandKind::from_code(word) {
                    Some(kind) => kinds.push(kind),
                    None => {
                        return fail(format!(
                            "{place}: в поле band незнакомый вид полосы «{}»; есть {}, а несколько видов пишутся через «|»",
                            word.trim(),
                            words()
                        ))
                    }
                }
            }
            Ok(BandSel { kinds })
        }
        other => match as_whole(other) {
            Some(number) if (0..BandKind::ALL.len() as i64).contains(&number) => Ok(BandSel {
                kinds: vec![BandKind::ALL[number as usize]],
            }),
            _ => fail(format!(
                "{place}: в поле band нужен вид полосы ({}) или его номер от 0 до 5",
                words()
            )),
        },
    }
}

fn as_number(value: &Yaml) -> Option<f64> {
    let number = match value {
        Yaml::Integer(i) => *i as f64,
        Yaml::Real(_) => value.as_f64()?,
        _ => return None,
    };
    number.is_finite().then_some(number)
}

fn as_whole(value: &Yaml) -> Option<i64> {
    match value {
        Yaml::Integer(i) => Some(*i),
        Yaml::Real(_) => {
            let number = value.as_f64()?;
            (number.is_finite() && number.fract() == 0.0 && number.abs() < 1e15).then_some(number as i64)
        }
        _ => None,
    }
}

fn track_ref(value: &Yaml) -> Option<TrackRef> {
    match value {
        Yaml::Integer(i) if *i >= 1 => Some(TrackRef::Number(*i as usize)),
        Yaml::String(name) if name == "master" => Some(TrackRef::Master),
        Yaml::String(name) if !name.trim().is_empty() => Some(TrackRef::Name(name.clone())),
        _ => None,
    }
}

/// Значение, как его показать в сообщении об ошибке.
fn shown(value: &Yaml) -> String {
    match value {
        Yaml::String(text) => format!("«{text}»"),
        Yaml::Integer(i) => i.to_string(),
        Yaml::Real(text) => text.clone(),
        Yaml::Boolean(flag) => flag.to_string(),
        Yaml::Array(_) => "список".into(),
        Yaml::Hash(_) => "блок полей".into(),
        _ => "пусто".into(),
    }
}

struct Reader<'a> {
    dir: &'a Path,
    disk: &'a dyn Disk,
    /// Формат записи урока: читается с диска один раз, когда понадобится.
    format: Option<AudioFormat>,
}

/// Что из урока нужно знать, пока читаются его шаги.
struct Shared {
    material: Option<PathBuf>,
    theory_dir: PathBuf,
    has_render: bool,
    has_screencast: bool,
}

impl Reader<'_> {
    fn resolve(&self, relative: &str) -> PathBuf {
        normalized(&self.dir.join(relative))
    }

    fn material_format(&mut self, shared: &Shared, why: &str) -> Result<AudioFormat, LessonError> {
        let Some(material) = &shared.material else {
            return fail(format!("{why}: у урока нет записи (поле material)"));
        };
        if let Some(format) = self.format {
            return Ok(format);
        }
        match self.disk.audio_format(material) {
            Ok(format) => {
                self.format = Some(format);
                Ok(format)
            }
            Err(e) => fail(format!("{why}: запись урока не читается как WAV: {e}")),
        }
    }

    /// Подстановки, известные по самому уроку: `{material}` — полный путь к записи,
    /// `{material.name}` — имя файла, `{material.srate}`, `{material.channels}`,
    /// `{material.bits}` — её формат.
    fn fill(&mut self, shared: &Shared, text: String) -> Result<String, LessonError> {
        if !text.contains("{material") {
            return Ok(text);
        }
        let mut out = text;
        for (key, what) in [("srate", 0), ("channels", 1), ("bits", 2)] {
            let placeholder = format!("{{material.{key}}}");
            if out.contains(&placeholder) {
                let format = self.material_format(shared, &placeholder)?;
                let value = match what {
                    0 => format.sample_rate.to_string(),
                    1 => format.channels.to_string(),
                    _ => format.bits.to_string(),
                };
                out = out.replace(&placeholder, &value);
            }
        }
        for placeholder in ["{material.name}", "{material}"] {
            if out.contains(placeholder) {
                let Some(material) = &shared.material else {
                    return fail(format!("{placeholder}: у урока нет записи (поле material)"));
                };
                let value = if placeholder == "{material}" {
                    material.to_string_lossy().into_owned()
                } else {
                    material
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default()
                };
                out = out.replace(placeholder, &value);
            }
        }
        Ok(out)
    }

    fn theory(
        &self,
        shared: &Shared,
        place: &str,
        file: Option<String>,
    ) -> Result<Option<String>, LessonError> {
        if let Some(name) = &file {
            if !self.disk.exists(&shared.theory_dir.join(name)) {
                return fail(format!("{place}: нет файла теории theory/{name}"));
            }
        }
        Ok(file)
    }

    fn lesson(&mut self, doc: &Yaml) -> Result<Lesson, LessonError> {
        let mut f = Fields::new(doc, "урок")?;
        match f.need("version")? {
            Yaml::Integer(2) => {}
            other => {
                return fail(format!(
                    "урок: редактор читает формат урока 2, а в поле version стоит {}",
                    shown(other)
                ))
            }
        }
        match f.need("kind")? {
            Yaml::String(kind) if kind == "editor" => {}
            other => {
                return fail(format!(
                    "урок: это не урок курса «Звукоредактор»: в поле kind стоит {}, а нужно editor",
                    shown(other)
                ))
            }
        }
        let id = f.need_words("id")?;
        if !is_id(&id) {
            return fail(format!("урок: id «{id}» не годится: {ID_HINT}"));
        }
        let folder = self
            .dir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        if folder.as_deref() != Some(id.as_str()) {
            return fail(format!(
                "id урока «{id}» должен совпадать с именем папки «{}»",
                folder.unwrap_or_default()
            ));
        }
        let title = f.need_words("title")?;
        let description = f.text("description")?.unwrap_or_default();
        let module = f.text("module")?.unwrap_or_default();
        let order = f.number("order")?.unwrap_or(0.0);

        let material = f.words("material")?.map(|path| self.resolve(&path));
        if let Some(path) = &material {
            if !self.disk.exists(path) {
                return fail(format!(
                    "нет записи урока: {}. Положите файл на это место",
                    path.display()
                ));
            }
        }
        let template_field = f.words("template")?;
        let own_project = template_field.is_some();
        let template = template_field
            .map(|path| sibling(&self.resolve(&path), mixpilot_editor_core::file::EXTENSION))
            .filter(|path| self.disk.exists(path));
        if own_project && template.is_none() && material.is_none() {
            return fail(
                "урок: проекту ученика не из чего собраться: нет ни шаблона .mixproj, ни записи (поле material)",
            );
        }
        let reference_base = self.resolve(&f.words("reference")?.unwrap_or_else(|| "reference.rpp".into()));
        let screencast = f.words("screencast")?.map(|path| self.resolve(&path));
        if let Some(path) = &screencast {
            if !self.disk.exists(path) {
                return fail(format!("нет скринкаста: {}", path.display()));
            }
        }
        let solution_after = f.whole("solutionAfter", 0)?.unwrap_or(2) as u32;
        let ribbon = f.flag("ribbon")?.unwrap_or(true);
        let view = f
            .choice("view", View::parse, View::choices)?
            .unwrap_or(View::Pane);
        let render = match f.get("render")? {
            Some(block) => Some(self.render(block)?),
            None => None,
        };
        let shared = Shared {
            material,
            theory_dir: self.dir.join("theory"),
            has_render: render.is_some(),
            has_screencast: screencast.is_some(),
        };

        let Yaml::Array(step_list) = f.need("steps")? else {
            return fail("урок: в поле steps нужен список шагов");
        };
        if step_list.is_empty() {
            return fail("урок: в нём нет ни одного шага");
        }
        let mut steps: Vec<Step> = Vec::new();
        for (index, block) in step_list.iter().enumerate() {
            let step = self.step(&shared, block, index)?;
            if steps.iter().any(|other| other.id == step.id) {
                return fail(format!("шаг «{}» встречается дважды", step.id));
            }
            steps.push(step);
        }
        let quiz = match f.list("quiz")? {
            Some(list) => self.questions(&shared, list, "тест урока", 12)?,
            None => Vec::new(),
        };
        f.finish()?;

        Ok(Lesson {
            id,
            title,
            description,
            module,
            order,
            dir: self.dir.to_path_buf(),
            theory_dir: shared.theory_dir,
            rev: String::new(),
            material: shared.material,
            own_project,
            template,
            reference: ReferenceFiles {
                project: sibling(&reference_base, mixpilot_editor_core::file::EXTENSION),
                wav: sibling(&reference_base, "wav"),
            },
            screencast,
            render,
            solution_after,
            ribbon,
            view,
            steps,
            quiz,
        })
    }

    fn render(&mut self, block: &Yaml) -> Result<RenderSpec, LessonError> {
        let mut f = Fields::new(block, "готовый файл (render)")?;
        let format = f
            .choice("format", RenderFormat::parse, RenderFormat::choices)?
            .unwrap_or(RenderFormat::Wav);
        let srate = match f.whole("srate", 8000)? {
            Some(rate) if rate > 384_000 => {
                return fail("готовый файл (render): частота srate больше 384000")
            }
            other => other.map(|rate| rate as u32),
        };
        let channels = match f.whole("channels", 1)? {
            Some(count) if count > 2 => {
                return fail("готовый файл (render): каналов (channels) один или два")
            }
            other => other.map(|count| count as u16),
        };
        let bounds = f
            .choice("bounds", RenderBounds::parse, RenderBounds::choices)?
            .unwrap_or(RenderBounds::Project);
        let target = match f.get("target")? {
            Some(block) => {
                let mut t = Fields::new(block, "цель готового файла (render.target)")?;
                let target = Target {
                    lufs: t.number("lufs")?,
                    true_peak: t.number("truePeak")?,
                };
                t.finish()?;
                Some(target)
            }
            None => None,
        };
        f.finish()?;
        Ok(RenderSpec {
            format,
            srate,
            channels,
            bounds,
            target,
        })
    }

    fn questions(
        &mut self,
        shared: &Shared,
        list: &[Yaml],
        place: &str,
        most: usize,
    ) -> Result<Vec<Question>, LessonError> {
        if list.is_empty() || list.len() > most {
            return fail(format!(
                "{place}: вопросов от одного до {most}, а здесь {}",
                list.len()
            ));
        }
        let mut out = Vec::new();
        for (index, block) in list.iter().enumerate() {
            let place = format!("{place}, вопрос {}", index + 1);
            let mut f = Fields::new(block, place.clone())?;
            let q = self.fill(shared, f.need_words("q")?)?;
            let Some(option_list) = f.list("options")? else {
                return fail(format!("{place}: нет вариантов ответа (поле options)"));
            };
            if !(2..=6).contains(&option_list.len()) {
                return fail(format!(
                    "{place}: вариантов ответа от двух до шести, а здесь {}",
                    option_list.len()
                ));
            }
            let mut options = Vec::new();
            for option in option_list {
                match option {
                    Yaml::String(text) if !text.trim().is_empty() => {
                        options.push(self.fill(shared, text.clone())?)
                    }
                    other => {
                        return fail(format!(
                            "{place}: вариант ответа {} должен быть текстом; число возьмите в кавычки",
                            shown(other)
                        ))
                    }
                }
            }
            let Some(answer) = f.whole("answer", 0)? else {
                return fail(format!(
                    "{place}: не назван верный вариант (поле answer, счёт с нуля)"
                ));
            };
            if answer as usize >= options.len() {
                return fail(format!(
                    "{place}: верным назван вариант {answer}, а вариантов {} (счёт с нуля)",
                    options.len()
                ));
            }
            let why = match f.text("why")? {
                Some(text) => self.fill(shared, text)?,
                None => String::new(),
            };
            let theory = self.theory(shared, &place, f.words("theory")?)?;
            f.finish()?;
            out.push(Question {
                q,
                options,
                answer: answer as usize,
                why,
                theory,
            });
        }
        Ok(out)
    }

    fn step(&mut self, shared: &Shared, block: &Yaml, index: usize) -> Result<Step, LessonError> {
        let mut f = Fields::new(block, format!("шаг {}", index + 1))?;
        let id = f.need_words("id")?;
        if !is_id(&id) {
            return fail(format!("шаг {}: id «{id}» не годится: {ID_HINT}", index + 1));
        }
        let place = format!("шаг «{id}»");
        f.place = place.clone();
        let title = self.fill(shared, f.need_words("title")?)?;
        let text = match f.text("text")? {
            Some(text) => self.fill(shared, text)?,
            None => String::new(),
        };
        let theory = self.theory(shared, &place, f.words("theory")?)?;
        let screencast = match f.get("screencast")? {
            Some(block) => {
                let mut s = Fields::new(block, format!("{place}, скринкаст"))?;
                let (from, to) = (s.number("from")?, s.number("to")?);
                s.finish()?;
                let (Some(from), Some(to)) = (from, to) else {
                    return fail(format!("{place}: у фрагмента скринкаста нужны from и to"));
                };
                if !shared.has_screencast {
                    return fail(format!(
                        "{place}: фрагмент скринкаста задан, а у урока нет screencast"
                    ));
                }
                if from < 0.0 || to <= from {
                    return fail(format!("{place}: конец фрагмента скринкаста раньше начала"));
                }
                Some((from, to))
            }
            None => None,
        };
        let mut hints = Vec::new();
        for hint in f.list("hints")?.map(Vec::as_slice).unwrap_or_default() {
            match hint {
                Yaml::String(text) if !text.trim().is_empty() => hints.push(self.fill(shared, text.clone())?),
                other => return fail(format!("{place}: подсказка {} должна быть текстом", shown(other))),
            }
        }
        let mut slides = Vec::new();
        if let Some(list) = f.list("slides")? {
            if list.is_empty() || list.len() > 12 {
                return fail(format!("{place}: картинок с подписями от одной до двенадцати"));
            }
            for (k, block) in list.iter().enumerate() {
                let slide_place = format!("{place}, картинка {}", k + 1);
                let mut s = Fields::new(block, slide_place.clone())?;
                let image = s.words("image")?;
                if let Some(image) = &image {
                    if !self.disk.exists(&shared.theory_dir.join(image)) {
                        return fail(format!("{slide_place}: нет файла theory/{image}"));
                    }
                }
                let text = self.fill(shared, s.need_words("text")?)?;
                let anchor = s.choice("anchor", Anchor::parse, Anchor::choices)?;
                s.finish()?;
                slides.push(Slide { image, text, anchor });
            }
        }
        // картинки в тексте задания: ![подпись](img/x.png)
        for image in images_in(&text) {
            if !self.disk.exists(&shared.theory_dir.join(&image)) {
                return fail(format!(
                    "{place}: в тексте стоит картинка {image}, а файла theory/{image} нет"
                ));
            }
        }
        let mut checks: Vec<Check> = Vec::new();
        for (k, block) in f
            .list("checks")?
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .enumerate()
        {
            let check = self.check(shared, block, &id, k)?;
            if checks.iter().any(|other| other.id == check.id) {
                return fail(format!("{place}: проверка «{}» встречается дважды", check.id));
            }
            if let Some(first) = &check.after {
                // ждать можно только проверку, которая стоит выше: так очередь не замкнётся
                let Some(other) = checks.iter().find(|other| other.id == *first) else {
                    return fail(format!(
                        "{place}: проверка «{}» ждёт проверку «{first}» (поле after), а выше в этом шаге такой нет",
                        check.id
                    ));
                };
                if other.when != When::Live {
                    return fail(format!(
                        "{place}: проверка «{}» ждёт проверку «{first}» (поле after), а та считается только по \
                         кнопке «Проверить»",
                        check.id
                    ));
                }
            }
            checks.push(check);
        }
        let quiz = match f.list("quiz")? {
            Some(list) => self.questions(shared, list, &format!("{place}, мини-тест"), 5)?,
            None => Vec::new(),
        };
        let anchor = f.choice("anchor", Anchor::parse, Anchor::choices)?;
        f.finish()?;
        Ok(Step {
            id,
            title,
            text,
            theory,
            screencast,
            hints,
            checks,
            slides,
            quiz,
            anchor,
        })
    }

    fn check(
        &mut self,
        shared: &Shared,
        block: &Yaml,
        step: &str,
        index: usize,
    ) -> Result<Check, LessonError> {
        let mut f = Fields::new(block, format!("шаг «{step}», проверка {}", index + 1))?;
        let id = f.words("id")?.unwrap_or_else(|| format!("{step}-{}", index + 1));
        let place = format!("шаг «{step}», проверка «{id}»");
        f.place = place.clone();
        let kind_name = f.need_words("type")?;
        let severity = f.choice("severity", Severity::parse, Severity::choices)?;
        let message = self.fill(shared, f.need_words("message")?)?;
        let theory = self.theory(shared, &place, f.words("theory")?)?;
        let after = f.words("after")?;

        let mut when = When::Live;
        let mut cond = Cond::default();
        let kind = match kind_name.as_str() {
            "item" => {
                let track = f.need_track("track")?;
                let item = match f.get("item")? {
                    None => ItemSel::All,
                    Some(Yaml::Integer(n)) if *n >= 1 => ItemSel::Nth(*n as usize),
                    Some(Yaml::String(word)) if word == "all" => ItemSel::All,
                    Some(Yaml::String(word)) if word == "first" => ItemSel::First,
                    Some(Yaml::String(word)) if word == "last" => ItemSel::Last,
                    Some(_) => {
                        return fail(format!(
                            "{place}: в поле item нужен номер элемента с единицы или first, last, all"
                        ))
                    }
                };
                let Some(prop) = f.choice("prop", ItemProp::parse, ItemProp::choices)? else {
                    return fail(format!(
                        "{place}: не сказано, что проверять у элемента (поле prop)"
                    ));
                };
                cond = self.cond(&mut f, &place)?;
                if prop == ItemProp::ChanMode {
                    // режим каналов словом, как в уроках: mono-l — режим номер 3
                    if let Some(Equals::Text(word)) = &cond.equals {
                        let Some(mode) = mixpilot_editor_core::Channels::from_code(word) else {
                            return fail(format!(
                                "{place}: режима каналов «{word}» нет; есть stereo, reverse, mono, mono-l, mono-r"
                            ));
                        };
                        cond.equals = Some(Equals::Number(f64::from(mode.number())));
                    }
                }
                CheckKind::Item { track, item, prop }
            }
            "gap" | "overlap" => {
                let track = f.need_track("track")?;
                cond = self.cond(&mut f, &place)?;
                CheckKind::Gap {
                    track,
                    overlap: kind_name == "overlap",
                }
            }
            "fx" => {
                let track = f.need_track("track")?;
                let name = f.need_words("name")?;
                let prop = f
                    .choice("prop", FxProp::parse, FxProp::choices)?
                    .unwrap_or(FxProp::Exists);
                let param = match f.get("param")? {
                    None => None,
                    Some(Yaml::String(text)) if !text.trim().is_empty() => Some(ParamRef::Name(text.clone())),
                    Some(value) => match as_whole(value) {
                        Some(number) if number >= 0 => Some(ParamRef::Number(number)),
                        _ => {
                            return fail(format!(
                                "{place}: в поле param нужно название параметра или его номер"
                            ))
                        }
                    },
                };
                let band = match f.get("band")? {
                    None => None,
                    Some(value) => Some(band_sel(value, &place)?),
                };
                let field = f
                    .choice("field", BandField::parse, BandField::choices)?
                    .unwrap_or(BandField::Freq);
                let before = f.words("before")?;
                if prop == FxProp::Param && param.is_none() {
                    return fail(format!("{place}: fx prop: param без поля param"));
                }
                if prop == FxProp::Band && band.is_none() {
                    return fail(format!("{place}: fx prop: band без поля band"));
                }
                cond = self.cond(&mut f, &place)?;
                CheckKind::Fx {
                    track,
                    name,
                    prop,
                    param,
                    band,
                    field,
                    before,
                }
            }
            "envelope" => {
                let track = f.need_track("track")?;
                let name = f.words("name")?.unwrap_or_else(|| "Volume".into());
                // без prop считаются точки, как в приложении MixPilot
                let prop = f
                    .choice("prop", EnvelopeProp::parse, EnvelopeProp::choices)?
                    .unwrap_or(EnvelopeProp::Count);
                let (from, to) = (f.number("from")?, f.number("to")?);
                if let (Some(from), Some(to)) = (from, to) {
                    if to < from {
                        return fail(format!(
                            "{place}: окно огибающей кончается раньше, чем начинается"
                        ));
                    }
                }
                cond = self.cond(&mut f, &place)?;
                CheckKind::Envelope {
                    track,
                    name,
                    prop,
                    from,
                    to,
                }
            }
            "marker" | "region" => {
                let name = f.words("name")?;
                let prop = f
                    .choice("prop", MarkerProp::parse, MarkerProp::choices)?
                    .unwrap_or(if name.is_some() {
                        MarkerProp::Exists
                    } else {
                        MarkerProp::Count
                    });
                if prop != MarkerProp::Count && name.is_none() {
                    return fail(format!(
                        "{place}: {kind_name} prop: {} без имени (поле name)",
                        prop.name()
                    ));
                }
                cond = self.cond(&mut f, &place)?;
                CheckKind::Marker {
                    region: kind_name == "region",
                    name,
                    prop,
                }
            }
            "track" => {
                let track = f.track("track")?;
                let Some(prop) = f.choice("prop", TrackProp::parse, TrackProp::choices)? else {
                    return fail(format!(
                        "{place}: не сказано, что проверять у дорожки (поле prop)"
                    ));
                };
                let to = f.track("to")?;
                if prop != TrackProp::Count && track.is_none() {
                    return fail(format!(
                        "{place}: track prop: {} без дорожки (поле track)",
                        prop.name()
                    ));
                }
                if prop == TrackProp::SendTo && to.is_none() {
                    return fail(format!("{place}: sendTo без поля to"));
                }
                cond = self.cond(&mut f, &place)?;
                CheckKind::Track { track, prop, to }
            }
            "project" => {
                let Some(prop) = f.choice("prop", ProjectProp::parse, ProjectProp::choices)? else {
                    return fail(format!(
                        "{place}: не сказано, что проверять у проекта (поле prop)"
                    ));
                };
                cond = self.cond(&mut f, &place)?;
                if cond.equals == Some(Equals::Text("material".into())) {
                    if prop != ProjectProp::Srate {
                        return fail(format!(
                            "{place}: equals: material бывает только у project prop: srate (частота проекта как у записи)"
                        ));
                    }
                    let format = self.material_format(shared, &format!("{place}: equals: material"))?;
                    cond.equals = Some(Equals::Number(format.sample_rate as f64));
                }
                CheckKind::Project { prop }
            }
            "action" => {
                let names = match f.need("name")? {
                    Yaml::String(name) if !name.trim().is_empty() => vec![name.clone()],
                    Yaml::Array(list) if !list.is_empty() => {
                        let mut names = Vec::new();
                        for name in list {
                            match name {
                                Yaml::String(name) if !name.trim().is_empty() => names.push(name.clone()),
                                other => {
                                    return fail(format!(
                                        "{place}: название действия {} должно быть текстом",
                                        shown(other)
                                    ))
                                }
                            }
                        }
                        names
                    }
                    _ => {
                        return fail(format!(
                            "{place}: в поле name нужно название действия или их список"
                        ))
                    }
                };
                let used = f.flag("used")?.unwrap_or(true);
                CheckKind::Action { names, used }
            }
            "seen" => {
                let Some(what) = f.choice("what", SeenWhat::parse, SeenWhat::choices)? else {
                    return fail(format!(
                        "{place}: не сказано, что ученик должен был сделать (поле what)"
                    ));
                };
                let track = f.track("track")?;
                let per_track = matches!(
                    what,
                    SeenWhat::Mute | SeenWhat::Solo | SeenWhat::Pan | SeenWhat::Vol
                );
                if per_track && track.is_none() {
                    return fail(format!("{place}: seen {} без дорожки (поле track)", what.name()));
                }
                CheckKind::Seen { what, track }
            }
            "render" => {
                let Some(prop) = f.choice("prop", RenderProp::parse, RenderProp::choices)? else {
                    return fail(format!(
                        "{place}: не сказано, что проверять у готового файла (поле prop)"
                    ));
                };
                if prop == RenderProp::Exists {
                    if !shared.has_render {
                        return fail(format!(
                            "{place}: render prop: exists, а у урока нет блока render"
                        ));
                    }
                    when = When::Check;
                }
                cond = self.cond(&mut f, &place)?;
                CheckKind::Render { prop }
            }
            "result" => {
                let Some(prop) = f.choice("prop", ResultProp::parse, ResultProp::choices)? else {
                    return fail(format!(
                        "{place}: не сказано, что измерять в готовом файле (поле prop)"
                    ));
                };
                if !shared.has_render {
                    return fail(format!(
                        "{place}: проверкам по готовому файлу (type: result) нужен блок render у урока"
                    ));
                }
                cond = self.cond(&mut f, &place)?;
                cond.vs = match f.get("vs")? {
                    None => None,
                    Some(Yaml::String(word)) if word == "material" => Some(Versus::Material),
                    Some(Yaml::String(word)) if word == "ref" => Some(Versus::Reference),
                    Some(other) => {
                        return fail(format!(
                            "{place}: в поле vs стоит {}, а нужно material или ref",
                            shown(other)
                        ))
                    }
                };
                if cond.vs == Some(Versus::Material) && shared.material.is_none() {
                    return fail(format!(
                        "{place}: vs: material, а у урока нет записи (поле material)"
                    ));
                }
                when = When::Check;
                CheckKind::Result { prop }
            }
            "relative" => {
                let side =
                    |f: &mut Fields, key: &'static str| -> Result<(TrackRef, RelativeProp), LessonError> {
                        let block = f.need(key)?;
                        let mut s = Fields::new(block, format!("{place}, сторона {key}"))?;
                        let track = s.need_track("track")?;
                        let prop = s
                            .choice("prop", RelativeProp::parse, RelativeProp::choices)?
                            .unwrap_or(RelativeProp::Vol);
                        s.finish()?;
                        Ok((track, prop))
                    };
                let a = side(&mut f, "a")?;
                let b = side(&mut f, "b")?;
                cond = self.cond(&mut f, &place)?;
                CheckKind::Relative { a, b }
            }
            "source" => {
                let track = f.need_track("track")?;
                let prop = f
                    .choice("prop", SourceProp::parse, SourceProp::choices)?
                    .unwrap_or(SourceProp::Removed);
                let intervals = match f.list("intervals")? {
                    None => None,
                    Some(list) => {
                        let mut pairs = Vec::new();
                        for pair in list {
                            let ends = match pair {
                                Yaml::Array(ends) if ends.len() == 2 => {
                                    as_number(&ends[0]).zip(as_number(&ends[1]))
                                }
                                _ => None,
                            };
                            match ends {
                                Some((from, to)) if from >= 0.0 && to > from => pairs.push((from, to)),
                                _ => {
                                    return fail(format!(
                                        "{place}: intervals — пары [от, до] в секундах записи, до больше от"
                                    ))
                                }
                            }
                        }
                        if pairs.is_empty() {
                            return fail(format!("{place}: список intervals пуст"));
                        }
                        Some(pairs)
                    }
                };
                if prop == SourceProp::Order && intervals.is_some() {
                    return fail(format!("{place}: source prop: order не берёт intervals"));
                }
                let file = f.words("file")?;
                cond = self.cond(&mut f, &place)?;
                CheckKind::Source {
                    track,
                    prop,
                    intervals,
                    file,
                }
            }
            other => {
                return fail(format!(
                    "{place}: незнакомый вид проверки «{other}». Виды: item, gap, overlap, fx, envelope, \
                     marker, region, track, project, action, seen, render, result, relative, source"
                ))
            }
        };
        f.finish()?;
        // проверка по действиям всегда мягкая: способ не важен, важен результат
        let severity = match &kind {
            CheckKind::Action { .. } => Severity::Soft,
            _ => severity.unwrap_or(Severity::Hard),
        };
        Ok(Check {
            id,
            severity,
            message,
            theory,
            when,
            after,
            cond,
            kind,
        })
    }

    fn cond(&mut self, f: &mut Fields, place: &str) -> Result<Cond, LessonError> {
        let equals = match f.get("equals")? {
            None => None,
            Some(Yaml::Boolean(flag)) => Some(Equals::Flag(*flag)),
            Some(Yaml::String(text)) => Some(Equals::Text(text.clone())),
            Some(value) => match as_number(value) {
                Some(number) => Some(Equals::Number(number)),
                None => {
                    return fail(format!(
                        "{place}: в поле equals нужно число, слово или true/false"
                    ))
                }
            },
        };
        let matches = f.words("matches")?;
        if let Some(text) = &matches {
            if let Err(e) = pattern(text) {
                return fail(format!("{place}: образец matches «{text}» не читается: {e}"));
            }
        }
        let near = match f.get("near")? {
            None => None,
            Some(Yaml::String(word)) if word == "ref" => Some(Near::Reference),
            Some(value) => match as_number(value) {
                Some(number) => Some(Near::Value(number)),
                None => return fail(format!("{place}: в поле near нужно число или ref")),
            },
        };
        let tolerance = f.number("tolerance")?;
        if tolerance.is_some_and(|t| t <= 0.0) {
            return fail(format!("{place}: допуск tolerance должен быть больше нуля"));
        }
        if near.is_some() && tolerance.is_none() {
            return fail(format!("{place}: near без допуска (поле tolerance)"));
        }
        Ok(Cond {
            min: f.number("min")?,
            max: f.number("max")?,
            equals,
            matches,
            near,
            tolerance,
            vs: None,
        })
    }
}

/// Файлы картинок, названные в тексте: `![подпись](img/x.png)`.
pub fn images_in(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("![") {
        rest = &rest[start + 2..];
        let Some(close) = rest.find("](") else {
            break;
        };
        // подпись не переходит на другую строку
        if rest[..close].contains('\n') {
            continue;
        }
        let after = &rest[close + 2..];
        if let Some(end) = after.find(')') {
            found.push(after[..end].to_string());
            rest = &after[end + 1..];
        }
    }
    found
}
