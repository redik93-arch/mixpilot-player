//! Проект: записи, дорожки, элементы, маркеры.
//!
//! Проект хранит только описание: какой кусок какого файла где звучит. Сами записи на диске
//! редактор не меняет никогда.

use crate::effect::{self, Effect};
use crate::time::Time;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

macro_rules! id_type {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub u64);
    };
}

id_type!(
    /// Номер записи (файла) в проекте.
    SourceId
);
id_type!(
    /// Номер дорожки.
    TrackId
);
id_type!(
    /// Номер элемента.
    ItemId
);
id_type!(
    /// Номер маркера или региона.
    MarkerId
);
id_type!(
    /// Номер эффекта.
    EffectId
);

/// Чья цепочка эффектов: мастера, то есть всего звука проекта сразу, или одной дорожки.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChainOf {
    Master,
    Track(TrackId),
}

impl From<TrackId> for ChainOf {
    fn from(track: TrackId) -> ChainOf {
        ChainOf::Track(track)
    }
}

impl ChainOf {
    /// Дорожка, если цепочка её, а не мастера.
    pub fn track(self) -> Option<TrackId> {
        match self {
            ChainOf::Master => None,
            ChainOf::Track(track) => Some(track),
        }
    }
}

/// Самый короткий элемент: короче подрезка и разрез не делают.
pub const MIN_ITEM_LEN: Time = Time(crate::time::TICKS_PER_SECOND / 1000);

/// Самая большая задержка дорожки: секунда, в обе стороны. Сдвиг больше секунды — это уже другое
/// место на ленте, и туда переносят сами элементы.
pub const TRACK_DELAY_MAX: Time = Time(crate::time::TICKS_PER_SECOND);

/// Запись на диске, на которую ссылаются элементы.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub id: SourceId,
    /// Путь к файлу. В памяти всегда полный; в файле проекта записи из папки проекта пишутся
    /// относительно неё (см. `file`).
    pub path: String,
    pub sample_rate: u32,
    pub channels: u16,
    /// Длина в кадрах.
    pub frames: u64,
}

impl Source {
    pub fn duration(&self) -> Time {
        Time::from_frames(self.frames as i64, self.sample_rate)
    }

    /// Имя файла без папки и расширения: так называется новый элемент.
    pub fn stem(&self) -> String {
        let name = self.path.rsplit(['/', '\\']).next().unwrap_or(&self.path);
        match name.rfind('.') {
            Some(dot) if dot > 0 => name[..dot].to_string(),
            _ => name.to_string(),
        }
    }
}

/// Форма фейда: как громкость идёт от нуля к полной.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FadeShape {
    /// Ровная прямая.
    #[default]
    Linear,
    /// Равная мощность: для стыков двух записей.
    EqualPower,
    /// Медленное начало.
    Slow,
    /// Быстрое начало.
    Fast,
    /// Плавно в начале и в конце.
    Smooth,
}

impl FadeShape {
    pub const ALL: [FadeShape; 5] = [
        FadeShape::Linear,
        FadeShape::EqualPower,
        FadeShape::Slow,
        FadeShape::Fast,
        FadeShape::Smooth,
    ];

    /// Имя формы, как оно стоит в меню фейда.
    pub fn title(self) -> &'static str {
        match self {
            FadeShape::Linear => "Прямая",
            FadeShape::EqualPower => "Равная мощность",
            FadeShape::Slow => "Медленная",
            FadeShape::Fast => "Быстрая",
            FadeShape::Smooth => "Плавная",
        }
    }

    /// Усиление в точке `x` нарастания, `x` от 0 до 1. Затухание берёт `gain(1 - x)`.
    pub fn gain(self, x: f64) -> f64 {
        let x = x.clamp(0.0, 1.0);
        match self {
            FadeShape::Linear => x,
            FadeShape::EqualPower => (x * std::f64::consts::FRAC_PI_2).sin(),
            FadeShape::Slow => x * x,
            FadeShape::Fast => 1.0 - (1.0 - x) * (1.0 - x),
            FadeShape::Smooth => x * x * (3.0 - 2.0 * x),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Fade {
    pub len: Time,
    #[serde(default)]
    pub shape: FadeShape,
}

/// Какие каналы записи звучат у элемента и в каком ухе. Слова режимов те же, что в уроках
/// MixPilot: `stereo`, `reverse`, `mono`, `mono-l`, `mono-r`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Channels {
    /// Как в записи: левый канал слева, правый справа.
    #[default]
    #[serde(rename = "stereo")]
    Stereo,
    /// Каналы местами: левый звучит справа, правый слева.
    #[serde(rename = "reverse")]
    Reverse,
    /// Оба канала вместе, поровну в оба уха. Каждый берётся вполовину, поэтому одинаковый звук
    /// в двух каналах громче не становится.
    #[serde(rename = "mono")]
    Mono,
    /// Левый канал в оба уха, правый не звучит.
    #[serde(rename = "mono-l")]
    MonoLeft,
    /// Правый канал в оба уха, левый не звучит.
    #[serde(rename = "mono-r")]
    MonoRight,
}

impl Channels {
    /// Все режимы по порядку их номеров в уроках: 0 — стерео, 3 — моно из левого канала.
    pub const ALL: [Channels; 5] = [
        Channels::Stereo,
        Channels::Reverse,
        Channels::Mono,
        Channels::MonoLeft,
        Channels::MonoRight,
    ];

    pub fn is_stereo(&self) -> bool {
        *self == Channels::Stereo
    }

    /// Номер режима, как в уроках.
    pub fn number(self) -> u8 {
        match self {
            Channels::Stereo => 0,
            Channels::Reverse => 1,
            Channels::Mono => 2,
            Channels::MonoLeft => 3,
            Channels::MonoRight => 4,
        }
    }

    /// Слово режима: так он записан в уроке и в файле проекта.
    pub fn code(self) -> &'static str {
        match self {
            Channels::Stereo => "stereo",
            Channels::Reverse => "reverse",
            Channels::Mono => "mono",
            Channels::MonoLeft => "mono-l",
            Channels::MonoRight => "mono-r",
        }
    }

    /// Режим по слову из урока; регистр не важен.
    pub fn from_code(word: &str) -> Option<Channels> {
        let word = word.trim();
        Channels::ALL
            .into_iter()
            .find(|mode| mode.code().eq_ignore_ascii_case(word))
    }

    /// Название в меню элемента.
    pub fn title(self) -> &'static str {
        match self {
            Channels::Stereo => "Стерео",
            Channels::Reverse => "Каналы местами",
            Channels::Mono => "Моно (сумма)",
            Channels::MonoLeft => "Моно (левый)",
            Channels::MonoRight => "Моно (правый)",
        }
    }

    /// Коротко: подпись на элементе и значение в проверке урока.
    pub fn short(self) -> &'static str {
        match self {
            Channels::Stereo => "стерео",
            Channels::Reverse => "каналы местами",
            Channels::Mono => "моно (сумма)",
            Channels::MonoLeft => "моно L",
            Channels::MonoRight => "моно R",
        }
    }

    /// Что звучит слева и справа, когда в записи слева `left`, а справа `right`. У
    /// одноканальной записи оба канала одинаковые, и режим ничего не меняет.
    pub fn route(self, left: f32, right: f32) -> (f32, f32) {
        match self {
            Channels::Stereo => (left, right),
            Channels::Reverse => (right, left),
            Channels::Mono => {
                let both = (left + right) * 0.5;
                (both, both)
            }
            Channels::MonoLeft => (left, left),
            Channels::MonoRight => (right, right),
        }
    }
}

/// Пределы огибающей громкости дорожки, дБ: на её полосе сверху +12 дБ, снизу −24 дБ.
pub const ENVELOPE_MAX_DB: f32 = 12.0;
pub const ENVELOPE_MIN_DB: f32 = -24.0;

/// Точка огибающей громкости дорожки: в момент `pos` громкость дорожки меняется на `gain_db`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvPoint {
    pub pos: Time,
    pub gain_db: f32,
}

/// Громкость огибающей с точками `points` (по порядку времени) в момент `at`, дБ. Без точек
/// огибающая ничего не меняет: 0 дБ. До первой точки и после последней держится их громкость,
/// между соседними точками громкость идёт по прямой в децибелах. Две точки в один момент дают
/// скачок: с этого момента звучит громкость второй.
pub fn envelope_db(points: &[EnvPoint], at: Time) -> f32 {
    let Some(first) = points.first() else {
        return 0.0;
    };
    let next = points.partition_point(|point| point.pos <= at);
    if next == 0 {
        return first.gain_db;
    }
    let before = points[next - 1];
    let Some(after) = points.get(next) else {
        return before.gain_db;
    };
    // before.pos <= at < after.pos: отрезок между точками не пустой
    let share = (at - before.pos).0 as f64 / (after.pos - before.pos).0 as f64;
    (f64::from(before.gain_db) + f64::from(after.gain_db - before.gain_db) * share) as f32
}

/// Элемент: кусок записи на дорожке.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: ItemId,
    pub source: SourceId,
    pub name: String,
    /// Где элемент начинается на ленте.
    pub pos: Time,
    pub len: Time,
    /// С какого места записи элемент начинает играть.
    pub offset: Time,
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default)]
    pub mute: bool,
    /// Какие каналы записи звучат. Стерео в файл не пишется: файл проекта, где режим не
    /// меняли, выглядит так же, как до режимов каналов.
    #[serde(default, skip_serializing_if = "Channels::is_stereo")]
    pub channels: Channels,
    #[serde(default)]
    pub fade_in: Fade,
    #[serde(default)]
    pub fade_out: Fade,
}

impl Item {
    pub fn end(&self) -> Time {
        self.pos + self.len
    }

    /// Где в записи элемент кончается.
    pub fn source_end(&self) -> Time {
        self.offset + self.len
    }

    pub fn contains(&self, time: Time) -> bool {
        time >= self.pos && time < self.end()
    }

    /// Фейды не длиннее самого элемента: при подрезке лишнее отрезается от затухания, потом
    /// от нарастания.
    pub(crate) fn clamp_fades(&mut self) {
        self.fade_in.len = self.fade_in.len.clamp(Time::ZERO, self.len);
        self.fade_out.len = self.fade_out.len.clamp(Time::ZERO, self.len - self.fade_in.len);
    }
}

fn no_delay(delay: &Time) -> bool {
    delay.is_zero()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub id: TrackId,
    pub name: String,
    #[serde(default)]
    pub gain_db: f32,
    /// Панорама: -1 слева, 0 по центру, 1 справа.
    #[serde(default)]
    pub pan: f32,
    #[serde(default)]
    pub mute: bool,
    #[serde(default)]
    pub solo: bool,
    /// Задержка дорожки: на сколько весь её звук звучит позже своего места на ленте, а со знаком
    /// минус — раньше. Элементы и точки огибающей остаются там, где стоят. Без задержки в файл
    /// ничего не пишется.
    #[serde(default, skip_serializing_if = "no_delay")]
    pub delay: Time,
    /// Огибающая громкости: точки по порядку времени. Без точек громкость дорожки задаёт
    /// только её ручка, и в файл огибающая не пишется.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub volume_envelope: Vec<EnvPoint>,
    /// Эффекты дорожки сверху вниз: звук проходит их по порядку до огибающей, громкости и
    /// панорамы. Без эффектов в файл ничего не пишется.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fx: Vec<Effect>,
    /// Элементы по порядку начала.
    #[serde(default)]
    pub items: Vec<Item>,
}

impl Track {
    pub(crate) fn sort_items(&mut self) {
        self.items.sort_by_key(|item| (item.pos, item.id));
    }

    /// Громкость огибающей дорожки в момент `at`, дБ.
    pub fn envelope_db(&self, at: Time) -> f32 {
        envelope_db(&self.volume_envelope, at)
    }

    /// Эффект дорожки по номеру.
    pub fn effect(&self, id: EffectId) -> Option<&Effect> {
        self.fx.iter().find(|e| e.id == id)
    }

    /// Место эффекта в цепочке, с нуля.
    pub fn effect_index(&self, id: EffectId) -> Option<usize> {
        self.fx.iter().position(|e| e.id == id)
    }

    /// Хоть один эффект включён: звук дорожки идёт через цепочку.
    pub fn has_active_effects(&self) -> bool {
        effect::any_enabled(&self.fx)
    }

    /// Конец последнего элемента.
    pub fn end(&self) -> Time {
        self.items.iter().map(Item::end).max().unwrap_or(Time::ZERO)
    }

    /// Хвост дорожки: сколько её включённые эффекты звучат после последнего элемента.
    pub fn tail(&self) -> Time {
        effect::tail(&self.fx)
    }

    /// Где дорожка замолкает: конец последнего элемента, хвост эффектов после него и задержка, если
    /// дорожка звучит позже. От задержки со знаком минус конец не сдвигается: место до него на ленте
    /// остаётся, только дорожка замолкает раньше. У пустой дорожки звука нет.
    pub fn sound_end(&self) -> Time {
        if self.items.is_empty() {
            Time::ZERO
        } else {
            self.end() + self.tail() + self.delay.max(Time::ZERO)
        }
    }

    /// Где на самом деле звучит то, что стоит на ленте в момент `at`: там же или на задержку дорожки
    /// позже (раньше, если она со знаком минус).
    pub fn sounds_at(&self, at: Time) -> Time {
        at + self.delay
    }
}

/// Мастер: общий звук проекта. Через него проходит всё, что слышно и что уходит в готовый файл.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Master {
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default)]
    pub mute: bool,
    /// Эффекты мастера сверху вниз: сумма дорожек проходит их по порядку до громкости мастера.
    /// Без эффектов в файл ничего не пишется.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fx: Vec<Effect>,
}

impl Master {
    /// Мастер не трогали: 0 дБ, не заглушён, эффектов нет.
    pub fn is_default(&self) -> bool {
        *self == Master::default()
    }

    /// Хоть один эффект включён: весь звук проекта идёт через цепочку мастера.
    pub fn has_active_effects(&self) -> bool {
        effect::any_enabled(&self.fx)
    }

    /// Хвост мастера: сколько его включённые эффекты звучат после того, как замолчала последняя
    /// дорожка.
    pub fn tail(&self) -> Time {
        effect::tail(&self.fx)
    }
}

/// Маркер (точка) или регион (отрезок, когда задан `end`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Marker {
    pub id: MarkerId,
    pub name: String,
    pub pos: Time,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<Time>,
}

impl Marker {
    pub fn is_region(&self) -> bool {
        self.end.is_some()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    /// Частота дискретизации проекта: с ней считается готовый файл.
    pub sample_rate: u32,
    #[serde(default)]
    pub sources: Vec<Source>,
    /// Дорожки сверху вниз. За `Arc` стоит дешёвая отмена: шаг истории делит с соседними все
    /// дорожки, которые в нём не менялись.
    #[serde(default)]
    pub tracks: Vec<Arc<Track>>,
    /// Маркеры и регионы по порядку на ленте.
    #[serde(default)]
    pub markers: Vec<Marker>,
    /// Общий звук: эффекты, громкость и заглушение всего проекта. Нетронутый мастер в файл не
    /// пишется, и файл проекта без него выглядит так же, как до мастера.
    #[serde(default, skip_serializing_if = "Master::is_default")]
    pub master: Master,
    /// Следующий свободный номер: один счётчик на записи, дорожки, элементы и маркеры.
    pub next_id: u64,
}

impl Default for Project {
    fn default() -> Self {
        Project::new(48_000)
    }
}

impl Project {
    pub fn new(sample_rate: u32) -> Project {
        Project {
            sample_rate,
            sources: Vec::new(),
            tracks: Vec::new(),
            markers: Vec::new(),
            master: Master::default(),
            next_id: 1,
        }
    }

    pub(crate) fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn source(&self, id: SourceId) -> Option<&Source> {
        self.sources.iter().find(|s| s.id == id)
    }

    pub fn track_index(&self, id: TrackId) -> Option<usize> {
        self.tracks.iter().position(|t| t.id == id)
    }

    pub fn track(&self, id: TrackId) -> Option<&Track> {
        self.tracks.iter().find(|t| t.id == id).map(Arc::as_ref)
    }

    /// Эффекты дорожки или мастера, сверху вниз. `None` — такой дорожки нет.
    pub fn chain(&self, of: ChainOf) -> Option<&[Effect]> {
        match of {
            ChainOf::Master => Some(&self.master.fx),
            ChainOf::Track(track) => self.track(track).map(|track| track.fx.as_slice()),
        }
    }

    /// Эффект цепочки `of` по номеру.
    pub fn effect(&self, of: ChainOf, id: EffectId) -> Option<&Effect> {
        self.chain(of)?.iter().find(|effect| effect.id == id)
    }

    /// Где лежит элемент: номер дорожки по порядку и номер элемента на ней.
    pub fn find_item(&self, id: ItemId) -> Option<(usize, usize)> {
        self.tracks
            .iter()
            .enumerate()
            .find_map(|(t, track)| track.items.iter().position(|item| item.id == id).map(|i| (t, i)))
    }

    pub fn item(&self, id: ItemId) -> Option<&Item> {
        self.find_item(id).map(|(t, i)| &self.tracks[t].items[i])
    }

    pub fn marker(&self, id: MarkerId) -> Option<&Marker> {
        self.markers.iter().find(|m| m.id == id)
    }

    /// Конец последнего элемента: длина проекта на ленте.
    pub fn end(&self) -> Time {
        self.tracks.iter().map(|t| t.end()).max().unwrap_or(Time::ZERO)
    }

    /// Где проект замолкает: конец последнего элемента и хвосты ревербераторов после него, на
    /// дорожках и на мастере. Это длина готового файла, и до этого места доигрывает
    /// воспроизведение. Без ревербераторов — то же, что `end`.
    pub fn sound_end(&self) -> Time {
        match self.tracks.iter().map(|t| t.sound_end()).max() {
            // хвост мастера начинается там, где замолчали дорожки; нет звука — нет и хвоста
            Some(end) if end > Time::ZERO => end + self.master.tail(),
            _ => Time::ZERO,
        }
    }

    pub fn item_count(&self) -> usize {
        self.tracks.iter().map(|t| t.items.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty() && self.sources.is_empty() && self.markers.is_empty()
    }

    pub(crate) fn sort_markers(&mut self) {
        self.markers.sort_by_key(|m| (m.pos, m.id));
    }

    /// Проверка проекта, прочитанного с диска: что на что ссылается и что в каких пределах.
    /// Возвращает первое найденное нарушение.
    pub fn validate(&self) -> Result<(), String> {
        if !(8_000..=384_000).contains(&self.sample_rate) {
            return Err(format!("частота проекта {} Гц не годится", self.sample_rate));
        }
        let mut seen = std::collections::HashSet::new();
        let mut max_id = 0;
        let mut claim = |id: u64, what: &str| -> Result<(), String> {
            max_id = max_id.max(id);
            if seen.insert(id) {
                Ok(())
            } else {
                Err(format!("номер {id} встречается дважды ({what})"))
            }
        };
        for source in &self.sources {
            claim(source.id.0, "запись")?;
            if source.sample_rate == 0 || source.channels == 0 {
                return Err(format!("у записи «{}» нет частоты или каналов", source.path));
            }
        }
        for track in &self.tracks {
            claim(track.id.0, "дорожка")?;
            if !(-TRACK_DELAY_MAX..=TRACK_DELAY_MAX).contains(&track.delay) {
                return Err(format!("у дорожки «{}» задержка больше секунды", track.name));
            }
            let points = &track.volume_envelope;
            let in_range = |point: &EnvPoint| {
                point.pos >= Time::ZERO && (ENVELOPE_MIN_DB..=ENVELOPE_MAX_DB).contains(&point.gain_db)
            };
            if !points.iter().all(in_range) || points.windows(2).any(|pair| pair[0].pos > pair[1].pos) {
                return Err(format!(
                    "огибающая дорожки «{}» стоит неверно: точки не по порядку или вне пределов",
                    track.name
                ));
            }
            for effect in &track.fx {
                claim(effect.id.0, "эффект")?;
                effect
                    .validate()
                    .map_err(|why| format!("дорожка «{}»: {why}", track.name))?;
            }
            for item in &track.items {
                claim(item.id.0, "элемент")?;
                let Some(source) = self.source(item.source) else {
                    return Err(format!(
                        "элемент «{}» ссылается на запись, которой нет",
                        item.name
                    ));
                };
                if item.len < Time(1) || item.pos < Time::ZERO || item.offset < Time::ZERO {
                    return Err(format!(
                        "у элемента «{}» отрицательное место или пустая длина",
                        item.name
                    ));
                }
                // запас в один кадр записи: длина записи в тиках для редких частот округляется
                let slack = Time::from_frames(1, source.sample_rate);
                if item.source_end() > source.duration() + slack {
                    return Err(format!("элемент «{}» выходит за конец записи", item.name));
                }
                if item.fade_in.len < Time::ZERO
                    || item.fade_out.len < Time::ZERO
                    || item.fade_in.len + item.fade_out.len > item.len
                {
                    return Err(format!("у элемента «{}» фейды длиннее его самого", item.name));
                }
            }
        }
        for effect in &self.master.fx {
            claim(effect.id.0, "эффект")?;
            effect.validate().map_err(|why| format!("мастер: {why}"))?;
        }
        for marker in &self.markers {
            claim(marker.id.0, "маркер")?;
            if marker.pos < Time::ZERO || marker.end.is_some_and(|end| end <= marker.pos) {
                return Err(format!("маркер «{}» стоит неверно", marker.name));
            }
        }
        if max_id >= self.next_id {
            return Err("счётчик номеров отстаёт от номеров в проекте".into());
        }
        Ok(())
    }
}
