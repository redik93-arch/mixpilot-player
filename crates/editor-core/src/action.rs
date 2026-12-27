//! Правки проекта.
//!
//! Каждая правка описана как действие ученика целиком: «разрезать», «удалить с подтягиванием»,
//! «подрезать начало». Экран не меняет проект сам, а только называет действие; ядро выполняет его
//! и отвечает, что получилось. Поэтому одно и то же действие одинаково работает с мыши, с клавиши
//! и из автотеста, попадает в журнал под своим именем и отменяется одним шагом.

use crate::effect::{Band, Compressor, DeEsser, Effect, EffectKind, Gate, Limiter, NoiseProfile, Reverb};
use crate::model::{
    ChainOf, Channels, EffectId, EnvPoint, Fade, FadeShape, Item, ItemId, Marker, MarkerId, Project, Source,
    SourceId, Track, TrackId, ENVELOPE_MAX_DB, ENVELOPE_MIN_DB, MIN_ITEM_LEN, TRACK_DELAY_MAX,
};
use crate::time::Time;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

/// Пределы громкости дорожки, элемента и мастера, дБ.
pub const GAIN_MIN_DB: f32 = -150.0;
pub const GAIN_MAX_DB: f32 = 24.0;

/// Громкость одного элемента в действии над несколькими элементами сразу.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemGain {
    pub item: ItemId,
    pub gain_db: f32,
}

/// Дорожка в действии «разложить дорожки».
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewTrack {
    /// Дорожка, которая остаётся: у неё меняются имя и элементы, а громкость, панорама, кнопки,
    /// задержка, огибающая и эффекты прежние. Без неё дорожка новая.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep: Option<TrackId>,
    /// Новая дорожка звучит как эта: те же громкость, панорама, задержка, огибающая и эффекты. Так
    /// запись после раскладки не меняет звук, даже если на её дорожке уже что-то настроено.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub like: Option<TrackId>,
    pub name: String,
    /// Новая дорожка встаёт заглушенной.
    #[serde(default)]
    pub mute: bool,
    /// Элементы дорожки. Без списка у оставшейся дорожки лежит то, что лежало.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<NewItem>>,
}

/// Элемент в действии «разложить дорожки»: кусок записи, которая в проекте уже есть.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewItem {
    pub source: SourceId,
    pub name: String,
    pub pos: Time,
    pub len: Time,
    pub offset: Time,
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default)]
    pub mute: bool,
    #[serde(default)]
    pub channels: Channels,
    #[serde(default)]
    pub fade_in: Fade,
    #[serde(default)]
    pub fade_out: Fade,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum Action {
    /// Положить запись на ленту целиком. Без дорожки создаётся новая.
    ImportFile {
        path: String,
        sample_rate: u32,
        channels: u16,
        frames: u64,
        track: Option<TrackId>,
        pos: Time,
    },
    /// Новая дорожка. Без места встаёт последней, без имени получает имя по номеру.
    AddTrack {
        name: String,
        index: Option<usize>,
    },
    RemoveTrack {
        track: TrackId,
    },
    RenameTrack {
        track: TrackId,
        name: String,
    },
    SetTrackGain {
        track: TrackId,
        gain_db: f32,
    },
    SetTrackPan {
        track: TrackId,
        pan: f32,
    },
    /// Задержка дорожки: на сколько весь её звук звучит позже своего места на ленте, со знаком
    /// минус — раньше. Элементы остаются там, где стоят.
    SetTrackDelay {
        track: TrackId,
        delay: Time,
    },
    SetTrackMute {
        track: TrackId,
        mute: bool,
    },
    SetTrackSolo {
        track: TrackId,
        solo: bool,
    },
    /// Громкость мастера: всего, что слышно и что уходит в готовый файл.
    SetMasterGain {
        gain_db: f32,
    },
    /// Заглушить мастер: не слышно ничего, и готовый файл выходит тихим.
    SetMasterMute {
        mute: bool,
    },
    /// Разрезать перечисленные элементы в момент `at`. Элементы, в которые момент не попадает,
    /// остаются как были.
    Split {
        items: Vec<ItemId>,
        at: Time,
    },
    /// Передвинуть левый край элемента в момент `to`: звук остаётся на месте, меняется начало.
    TrimStart {
        item: ItemId,
        to: Time,
    },
    /// Передвинуть правый край элемента в момент `to`.
    TrimEnd {
        item: ItemId,
        to: Time,
    },
    /// Передвинуть элементы по времени и по дорожкам, все вместе.
    Move {
        items: Vec<ItemId>,
        delta: Time,
        track_delta: i32,
    },
    /// Удалить элементы. С подтягиванием всё, что на дорожке правее, сдвигается влево на
    /// освободившееся место.
    Delete {
        items: Vec<ItemId>,
        ripple: bool,
    },
    /// Вырезать отрезок времени. Пустой список дорожек значит «на всех»; тогда при подтягивании
    /// сдвигаются и маркеры. С подтягиванием и `xfade` больше нуля (автокроссфейд) куски на
    /// новом стыке заходят друг на друга на `xfade` и сходятся кроссфейдом.
    DeleteRange {
        from: Time,
        to: Time,
        tracks: Vec<TrackId>,
        ripple: bool,
        #[serde(default)]
        xfade: Time,
    },
    SetItemGain {
        item: ItemId,
        gain_db: f32,
    },
    SetItemMute {
        item: ItemId,
        mute: bool,
    },
    /// Какие каналы записи звучат у элемента: стерео, каналы местами, моно из обоих каналов, из
    /// левого или из правого.
    SetItemChannels {
        item: ItemId,
        channels: Channels,
    },
    /// Нормализовать элементы: каждому своя громкость, при которой его пик встаёт на один и тот
    /// же уровень. Пики считает тот, кто читает записи (в ядре сэмплов нет), и называет готовые
    /// громкости; все они ставятся одним шагом.
    Normalize {
        gains: Vec<ItemGain>,
    },
    /// Громкость нескольких элементов одним шагом: так колесо с Alt поворачивает громкость всех
    /// выделенных элементов разом.
    SetItemGains {
        gains: Vec<ItemGain>,
    },
    RenameItem {
        item: ItemId,
        name: String,
    },
    /// Фейд в начале элемента.
    SetFadeIn {
        item: ItemId,
        len: Time,
        shape: FadeShape,
    },
    /// Фейд в конце элемента.
    SetFadeOut {
        item: ItemId,
        len: Time,
        shape: FadeShape,
    },
    AddMarker {
        pos: Time,
        name: String,
    },
    AddRegion {
        from: Time,
        to: Time,
        name: String,
    },
    RenameMarker {
        marker: MarkerId,
        name: String,
    },
    /// Передвинуть маркер. Регион едет целиком, длина сохраняется.
    MoveMarker {
        marker: MarkerId,
        pos: Time,
    },
    RemoveMarker {
        marker: MarkerId,
    },
    /// Поставить точку на огибающую громкости дорожки. Громкость берётся в пределах огибающей,
    /// точка встаёт по порядку времени, после точек в тот же момент.
    AddEnvelopePoint {
        track: TrackId,
        pos: Time,
        gain_db: f32,
    },
    /// Передвинуть точку огибающей с номером `index` (по порядку слева, с нуля): новое место и
    /// громкость. Соседние точки она не обгоняет: место ограничено ими.
    MoveEnvelopePoint {
        track: TrackId,
        index: usize,
        pos: Time,
        gain_db: f32,
    },
    RemoveEnvelopePoint {
        track: TrackId,
        index: usize,
    },
    /// Убрать все точки огибающей громкости дорожки.
    ClearEnvelope {
        track: TrackId,
    },
    SetSampleRate {
        rate: u32,
    },
    /// Записи собраны в папку проекта: проект берёт их копии. Каждой названной записи — новый
    /// путь к файлу с тем же звуком.
    CollectMedia {
        paths: Vec<(SourceId, String)>,
    },
    /// Добавить эффект в цепочку дорожки или мастера на место `index` (с нуля). Без места он
    /// встаёт последним.
    AddEffect {
        chain: ChainOf,
        effect: EffectKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        index: Option<usize>,
    },
    RemoveEffect {
        chain: ChainOf,
        effect: EffectId,
    },
    /// Переставить эффект на место `index` в цепочке (с нуля, считая уже без него).
    MoveEffect {
        chain: ChainOf,
        effect: EffectId,
        index: usize,
    },
    /// Включить эффект или поставить его в обход: в обходе он звук не трогает.
    SetEffectEnabled {
        chain: ChainOf,
        effect: EffectId,
        enabled: bool,
    },
    /// Полосы эквалайзера, все сразу.
    SetEqualizer {
        chain: ChainOf,
        effect: EffectId,
        bands: Vec<Band>,
    },
    /// Глубина и порог шумоподавления.
    SetDenoise {
        chain: ChainOf,
        effect: EffectId,
        reduction_db: f32,
        threshold_db: f32,
    },
    /// Отпечаток шума у шумоподавления: снятый в паузе, а `None` — сбросить.
    SetNoiseProfile {
        chain: ChainOf,
        effect: EffectId,
        profile: Option<NoiseProfile>,
    },
    SetGate {
        chain: ChainOf,
        effect: EffectId,
        gate: Gate,
    },
    SetCompressor {
        chain: ChainOf,
        effect: EffectId,
        compressor: Compressor,
    },
    SetDeEsser {
        chain: ChainOf,
        effect: EffectId,
        deesser: DeEsser,
    },
    SetLimiter {
        chain: ChainOf,
        effect: EffectId,
        limiter: Limiter,
    },
    SetReverb {
        chain: ChainOf,
        effect: EffectId,
        reverb: Reverb,
    },
    /// Положить на дорожку запись, сделанную со входа. Звук файла с места `offset` ложится в
    /// момент `pos` и тянется до конца файла: то, что раньше `offset`, записано до начала и
    /// остаётся в запасе за левым краем. Всё, что лежало на дорожке под записью, вырезается, а с
    /// кусками, к которым запись встала встык, она сходится кроссфейдом длиной `xfade`.
    Record {
        track: TrackId,
        path: String,
        sample_rate: u32,
        channels: u16,
        frames: u64,
        pos: Time,
        offset: Time,
        xfade: Time,
    },
    /// Разложить дорожки заново одним шагом: дорожки `remove` уходят, а перечисленные встают
    /// подряд, по порядку, на место самой верхней из задетых. Так длинная запись раскладывается
    /// на номера, каждый на своей дорожке.
    Arrange {
        remove: Vec<TrackId>,
        tracks: Vec<NewTrack>,
    },
}

impl Action {
    /// Короткое постоянное имя действия: по нему действие узнают журнал и проверки уроков.
    pub fn code(&self) -> &'static str {
        match self {
            Action::ImportFile { .. } => "import",
            Action::AddTrack { .. } => "add-track",
            Action::RemoveTrack { .. } => "remove-track",
            Action::RenameTrack { .. } => "rename-track",
            Action::SetTrackGain { .. } => "track-gain",
            Action::SetTrackPan { .. } => "track-pan",
            Action::SetTrackDelay { .. } => "track-delay",
            Action::SetTrackMute { .. } => "track-mute",
            Action::SetTrackSolo { .. } => "track-solo",
            Action::SetMasterGain { .. } => "master-gain",
            Action::SetMasterMute { .. } => "master-mute",
            Action::Split { .. } => "split",
            Action::TrimStart { .. } => "trim-start",
            Action::TrimEnd { .. } => "trim-end",
            Action::Move { .. } => "move",
            Action::Delete { ripple: false, .. } => "delete",
            Action::Delete { ripple: true, .. } => "delete-ripple",
            Action::DeleteRange { ripple: false, .. } => "delete-range",
            Action::DeleteRange { ripple: true, .. } => "delete-range-ripple",
            Action::SetItemGain { .. } => "item-gain",
            Action::SetItemMute { .. } => "item-mute",
            Action::SetItemChannels { .. } => "item-channels",
            Action::Normalize { .. } => "normalize",
            Action::SetItemGains { .. } => "item-gains",
            Action::RenameItem { .. } => "rename-item",
            Action::SetFadeIn { .. } => "fade-in",
            Action::SetFadeOut { .. } => "fade-out",
            Action::AddMarker { .. } => "add-marker",
            Action::AddRegion { .. } => "add-region",
            Action::RenameMarker { .. } => "rename-marker",
            Action::MoveMarker { .. } => "move-marker",
            Action::RemoveMarker { .. } => "remove-marker",
            Action::AddEnvelopePoint { .. } => "envelope-add",
            Action::MoveEnvelopePoint { .. } => "envelope-move",
            Action::RemoveEnvelopePoint { .. } => "envelope-remove",
            Action::ClearEnvelope { .. } => "envelope-clear",
            Action::SetSampleRate { .. } => "sample-rate",
            Action::CollectMedia { .. } => "collect-media",
            Action::AddEffect { .. } => "fx-add",
            Action::RemoveEffect { .. } => "fx-remove",
            Action::MoveEffect { .. } => "fx-move",
            Action::SetEffectEnabled { .. } => "fx-enabled",
            Action::SetEqualizer { .. } => "eq-bands",
            Action::SetDenoise { .. } => "denoise",
            Action::SetNoiseProfile { .. } => "noise-profile",
            Action::SetGate { .. } => "gate",
            Action::SetCompressor { .. } => "compressor",
            Action::SetDeEsser { .. } => "de-esser",
            Action::SetLimiter { .. } => "limiter",
            Action::SetReverb { .. } => "reverb",
            Action::Record { .. } => "record",
            Action::Arrange { .. } => "arrange",
        }
    }

    /// Название для меню «Отменить …» и для строки состояния.
    pub fn label(&self) -> &'static str {
        match self {
            Action::ImportFile { .. } => "Импорт записи",
            Action::AddTrack { .. } => "Новая дорожка",
            Action::RemoveTrack { .. } => "Удалить дорожку",
            Action::RenameTrack { .. } => "Переименовать дорожку",
            Action::SetTrackGain { .. } => "Громкость дорожки",
            Action::SetTrackPan { .. } => "Панорама дорожки",
            Action::SetTrackDelay { .. } => "Задержка дорожки",
            Action::SetTrackMute { mute: true, .. } => "Заглушить дорожку",
            Action::SetTrackMute { mute: false, .. } => "Включить дорожку",
            Action::SetTrackSolo { solo: true, .. } => "Соло дорожки",
            Action::SetTrackSolo { solo: false, .. } => "Снять соло",
            Action::SetMasterGain { .. } => "Громкость мастера",
            Action::SetMasterMute { mute: true } => "Заглушить мастер",
            Action::SetMasterMute { mute: false } => "Включить мастер",
            Action::Split { .. } => "Разрезать",
            Action::TrimStart { .. } => "Подрезать начало",
            Action::TrimEnd { .. } => "Подрезать конец",
            Action::Move { .. } => "Передвинуть",
            Action::Delete { ripple: false, .. } => "Удалить",
            Action::Delete { ripple: true, .. } => "Удалить с подтягиванием",
            Action::DeleteRange { ripple: false, .. } => "Очистить выделенную область",
            Action::DeleteRange { ripple: true, .. } => "Удалить выделенную область",
            Action::SetItemGain { .. } => "Громкость элемента",
            Action::SetItemMute { mute: true, .. } => "Заглушить элемент",
            Action::SetItemMute { mute: false, .. } => "Включить элемент",
            Action::SetItemChannels { .. } => "Режим каналов",
            Action::Normalize { .. } => "Нормализовать",
            Action::SetItemGains { .. } => "Громкость элементов",
            Action::RenameItem { .. } => "Переименовать элемент",
            Action::SetFadeIn { .. } => "Фейд в начале",
            Action::SetFadeOut { .. } => "Фейд в конце",
            Action::AddMarker { .. } => "Поставить маркер",
            Action::AddRegion { .. } => "Создать регион",
            Action::RenameMarker { .. } => "Переименовать маркер",
            Action::MoveMarker { .. } => "Передвинуть маркер",
            Action::RemoveMarker { .. } => "Удалить маркер",
            Action::AddEnvelopePoint { .. } => "Точка огибающей",
            Action::MoveEnvelopePoint { .. } => "Передвинуть точку огибающей",
            Action::RemoveEnvelopePoint { .. } => "Удалить точку огибающей",
            Action::ClearEnvelope { .. } => "Удалить огибающую",
            Action::SetSampleRate { .. } => "Частота проекта",
            Action::CollectMedia { .. } => "Собрать записи в папку проекта",
            Action::AddEffect { .. } => "Добавить эффект",
            Action::RemoveEffect { .. } => "Удалить эффект",
            Action::MoveEffect { .. } => "Переставить эффект",
            Action::SetEffectEnabled { enabled: true, .. } => "Включить эффект",
            Action::SetEffectEnabled { enabled: false, .. } => "Обойти эффект",
            Action::SetEqualizer { .. } => "Полосы эквалайзера",
            Action::SetDenoise { .. } => "Настройка шумоподавления",
            Action::SetNoiseProfile { profile: Some(_), .. } => "Снять отпечаток шума",
            Action::SetNoiseProfile { profile: None, .. } => "Сбросить отпечаток шума",
            Action::SetGate { .. } => "Настройка гейта",
            Action::SetCompressor { .. } => "Настройка компрессора",
            Action::SetDeEsser { .. } => "Настройка де-эссера",
            Action::SetLimiter { .. } => "Настройка лимитера",
            Action::SetReverb { .. } => "Настройка ревербератора",
            Action::Record { .. } => "Запись на дорожку",
            Action::Arrange { .. } => "Разложить по дорожкам",
        }
    }

    /// Название шага отмены в том проекте, к которому действие применяют: у региона в нём
    /// «регион», а не «маркер».
    pub fn label_in(&self, project: &Project) -> &'static str {
        let region = |marker: &MarkerId| project.marker(*marker).is_some_and(Marker::is_region);
        match self {
            Action::RenameMarker { marker, .. } if region(marker) => "Переименовать регион",
            Action::MoveMarker { marker, .. } if region(marker) => "Передвинуть регион",
            Action::RemoveMarker { marker } if region(marker) => "Удалить регион",
            other => other.label(),
        }
    }
}

/// Что появилось в проекте после действия: экран выделяет новое, уроки видят точный результат.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub source: Option<SourceId>,
    pub track: Option<TrackId>,
    /// Дорожки действия «разложить», по порядку: и новые, и оставшиеся.
    pub tracks: Vec<TrackId>,
    pub items: Vec<ItemId>,
    pub marker: Option<MarkerId>,
    pub effect: Option<EffectId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActionError {
    NoTrack(TrackId),
    NoItem(ItemId),
    NoSource(SourceId),
    NoMarker(MarkerId),
    /// Действие выполнимо, но ничего не меняет. Текст говорит почему.
    Nothing(&'static str),
    Invalid(String),
}

impl fmt::Display for ActionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ActionError::NoTrack(id) => write!(f, "дорожки с номером {} нет", id.0),
            ActionError::NoItem(id) => write!(f, "элемента с номером {} нет", id.0),
            ActionError::NoSource(id) => write!(f, "записи с номером {} нет", id.0),
            ActionError::NoMarker(id) => write!(f, "маркера с номером {} нет", id.0),
            ActionError::Nothing(why) => f.write_str(why),
            ActionError::Invalid(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for ActionError {}

fn invalid(text: impl Into<String>) -> ActionError {
    ActionError::Invalid(text.into())
}

/// Стык в момент `at` после вырезания с подтягиванием: один кусок дорожки кончается там, другой
/// там же начинается. Каждый из них продлевается за стык на половину `xfade` (тем звуком, что
/// был у края вырезанного), и они сходятся кроссфейдом равной мощности длиной `xfade`: так стык
/// не щёлкает и не проваливается по громкости. Длина проекта не меняется. Если у куска за краем
/// нет записи или кусок так короток, что кроссфейд не поместится в нём рядом с его другим фейдом,
/// стык остаётся встык, без кроссфейда.
fn crossfade(items: &mut [Item], at: Time, xfade: Time, sources: &[Source], rate: u32) {
    let half = Time(xfade.0 / 2).snap_to_frames(rate);
    let rest = xfade - half;
    let Some(left) = items.iter().position(|item| item.end() == at && item.pos < at) else {
        return;
    };
    let Some(right) = items.iter().position(|item| item.pos == at) else {
        return;
    };
    let duration = |item: &Item| {
        sources
            .iter()
            .find(|source| source.id == item.source)
            .map(Source::duration)
            .unwrap_or(Time::ZERO)
    };
    let after = duration(&items[left]) - items[left].source_end();
    let before = items[right].offset;
    // продлённый кусок вмещает весь кроссфейд и свой другой фейд
    let fits = |item: &Item, grown: Time, other: Time| item.len + grown >= xfade + other;
    let (l, r) = (&items[left], &items[right]);
    if after < half || before < rest || !fits(l, half, l.fade_in.len) || !fits(r, rest, r.fade_out.len) {
        return;
    }
    let fade = Fade {
        len: xfade,
        shape: FadeShape::EqualPower,
    };
    let l = &mut items[left];
    l.len += half;
    l.fade_out = fade;
    // левый кусок не короче `rest`, так что стык не ближе `rest` к началу проекта и правый кусок
    // левее нуля не уйдёт
    let r = &mut items[right];
    r.pos -= rest;
    r.offset -= rest;
    r.len += rest;
    r.fade_in = fade;
}

/// Место эффекта в цепочке `fx`.
fn effect_index(fx: &[Effect], effect: EffectId) -> Result<usize, ActionError> {
    fx.iter()
        .position(|e| e.id == effect)
        .ok_or_else(|| invalid("такого эффекта в цепочке нет"))
}

/// Громкость точки огибающей в её пределах.
fn clamp_envelope_gain(gain_db: f32) -> Result<f32, ActionError> {
    if gain_db.is_nan() {
        return Err(invalid("громкость точки огибающей должна быть числом"));
    }
    Ok(gain_db.clamp(ENVELOPE_MIN_DB, ENVELOPE_MAX_DB))
}

/// Огибающая после того, как время `holes` (по порядку, без наложений) вырезали и подтянули
/// то, что правее: точки внутри вырезанного уходят, точки правее едут влево вместе с элементами.
fn close_envelope(points: &mut Vec<EnvPoint>, holes: &[(Time, Time)]) {
    points.retain(|point| !holes.iter().any(|&(from, to)| point.pos > from && point.pos < to));
    for point in points.iter_mut() {
        point.pos -= closed_before(holes, point.pos);
    }
}

fn clamp_gain(gain_db: f32) -> Result<f32, ActionError> {
    if gain_db.is_nan() {
        return Err(invalid("громкость должна быть числом"));
    }
    Ok(gain_db.clamp(GAIN_MIN_DB, GAIN_MAX_DB))
}

impl Project {
    /// Выполнить действие. Проект не меняется: возвращается новый проект и то, что в нём появилось.
    /// Действие, которое ничего не изменило бы, даёт ошибку `Nothing` — так в истории отмены
    /// не появляются пустые шаги.
    pub fn applied(&self, action: &Action) -> Result<(Project, Outcome), ActionError> {
        let mut next = self.clone();
        let outcome = next.apply_in_place(action)?;
        if next == *self {
            return Err(ActionError::Nothing("ничего не изменилось"));
        }
        debug_assert_eq!(next.validate(), Ok(()), "после «{}»", action.code());
        Ok((next, outcome))
    }

    fn track_mut(&mut self, id: TrackId) -> Result<&mut Track, ActionError> {
        let index = self.track_index(id).ok_or(ActionError::NoTrack(id))?;
        Ok(Arc::make_mut(&mut self.tracks[index]))
    }

    /// Найти элемент и дать его дорожку на запись.
    fn item_mut(&mut self, id: ItemId) -> Result<(&mut Track, usize), ActionError> {
        let (t, i) = self.find_item(id).ok_or(ActionError::NoItem(id))?;
        Ok((Arc::make_mut(&mut self.tracks[t]), i))
    }

    fn marker_mut(&mut self, id: MarkerId) -> Result<&mut Marker, ActionError> {
        self.markers
            .iter_mut()
            .find(|m| m.id == id)
            .ok_or(ActionError::NoMarker(id))
    }

    fn apply_in_place(&mut self, action: &Action) -> Result<Outcome, ActionError> {
        let mut outcome = Outcome::default();
        match action {
            Action::ImportFile {
                path,
                sample_rate,
                channels,
                frames,
                track,
                pos,
            } => {
                if path.is_empty() {
                    return Err(invalid("у записи нет пути к файлу"));
                }
                if *sample_rate == 0 || *channels == 0 || *frames == 0 {
                    return Err(invalid("в записи нет звука: пустая длина, частота или каналы"));
                }
                if *pos < Time::ZERO {
                    return Err(invalid("запись нельзя поставить раньше начала проекта"));
                }
                if let Some(id) = track {
                    self.track_index(*id).ok_or(ActionError::NoTrack(*id))?;
                }
                let known = self.sources.iter().find(|s| {
                    s.path == *path
                        && s.sample_rate == *sample_rate
                        && s.channels == *channels
                        && s.frames == *frames
                });
                let source = match known {
                    Some(source) => source.clone(),
                    None => {
                        let source = Source {
                            id: SourceId(self.alloc_id()),
                            path: path.clone(),
                            sample_rate: *sample_rate,
                            channels: *channels,
                            frames: *frames,
                        };
                        self.sources.push(source.clone());
                        source
                    }
                };
                let track_id = match track {
                    Some(id) => *id,
                    None => {
                        let id = TrackId(self.alloc_id());
                        self.tracks.push(Arc::new(Track {
                            id,
                            name: source.stem(),
                            gain_db: 0.0,
                            pan: 0.0,
                            mute: false,
                            solo: false,
                            delay: Time::ZERO,
                            volume_envelope: Vec::new(),
                            fx: Vec::new(),
                            items: Vec::new(),
                        }));
                        id
                    }
                };
                let item_id = ItemId(self.alloc_id());
                let item = Item {
                    id: item_id,
                    source: source.id,
                    name: source.stem(),
                    pos: *pos,
                    len: source.duration(),
                    offset: Time::ZERO,
                    gain_db: 0.0,
                    mute: false,
                    channels: Channels::Stereo,
                    fade_in: Fade::default(),
                    fade_out: Fade::default(),
                };
                let target = self.track_mut(track_id)?;
                target.items.push(item);
                target.sort_items();
                outcome.source = Some(source.id);
                outcome.track = Some(track_id);
                outcome.items.push(item_id);
            }

            Action::AddTrack { name, index } => {
                let index = index.unwrap_or(self.tracks.len()).min(self.tracks.len());
                let id = TrackId(self.alloc_id());
                let name = if name.trim().is_empty() {
                    format!("Дорожка {}", self.tracks.len() + 1)
                } else {
                    name.trim().to_string()
                };
                self.tracks.insert(
                    index,
                    Arc::new(Track {
                        id,
                        name,
                        gain_db: 0.0,
                        pan: 0.0,
                        mute: false,
                        solo: false,
                        delay: Time::ZERO,
                        volume_envelope: Vec::new(),
                        fx: Vec::new(),
                        items: Vec::new(),
                    }),
                );
                outcome.track = Some(id);
            }

            Action::RemoveTrack { track } => {
                let index = self.track_index(*track).ok_or(ActionError::NoTrack(*track))?;
                self.tracks.remove(index);
            }

            Action::RenameTrack { track, name } => self.track_mut(*track)?.name = name.trim().to_string(),

            Action::SetTrackGain { track, gain_db } => {
                self.track_mut(*track)?.gain_db = clamp_gain(*gain_db)?
            }

            Action::SetTrackPan { track, pan } => {
                if pan.is_nan() {
                    return Err(invalid("панорама должна быть числом"));
                }
                self.track_mut(*track)?.pan = pan.clamp(-1.0, 1.0);
            }

            Action::SetTrackDelay { track, delay } => {
                self.track_mut(*track)?.delay = (*delay).clamp(-TRACK_DELAY_MAX, TRACK_DELAY_MAX);
            }

            Action::SetTrackMute { track, mute } => self.track_mut(*track)?.mute = *mute,

            Action::SetTrackSolo { track, solo } => self.track_mut(*track)?.solo = *solo,

            Action::SetMasterGain { gain_db } => self.master.gain_db = clamp_gain(*gain_db)?,

            Action::SetMasterMute { mute } => self.master.mute = *mute,

            Action::Split { items, at } => {
                let ids: BTreeSet<ItemId> = items.iter().copied().collect();
                for &id in &ids {
                    let (t, i) = self.find_item(id).ok_or(ActionError::NoItem(id))?;
                    let item = &self.tracks[t].items[i];
                    if *at < item.pos + MIN_ITEM_LEN || *at > item.end() - MIN_ITEM_LEN {
                        continue;
                    }
                    let new_id = ItemId(self.alloc_id());
                    let track = Arc::make_mut(&mut self.tracks[t]);
                    let left = &mut track.items[i];
                    let left_len = *at - left.pos;
                    let mut right = left.clone();
                    right.id = new_id;
                    right.pos = *at;
                    right.offset = left.offset + left_len;
                    right.len = left.len - left_len;
                    // на месте разреза фейдов нет: нарастание остаётся левой половине, затухание правой
                    right.fade_in.len = Time::ZERO;
                    left.len = left_len;
                    left.fade_out.len = Time::ZERO;
                    left.clamp_fades();
                    right.clamp_fades();
                    track.items.push(right);
                    track.sort_items();
                    outcome.items.push(new_id);
                }
                if outcome.items.is_empty() {
                    return Err(ActionError::Nothing(
                        "в этом месте нет элемента, который можно разрезать",
                    ));
                }
            }

            Action::TrimStart { item, to } => {
                let (track, i) = self.item_mut(*item)?;
                let it = &mut track.items[i];
                // левее начала записи и левее начала проекта край не уходит
                let earliest = (it.pos - it.offset).max(Time::ZERO);
                let latest = it.end() - MIN_ITEM_LEN;
                let new_pos = (*to).clamp(earliest, latest);
                let delta = new_pos - it.pos;
                it.pos = new_pos;
                it.offset += delta;
                it.len -= delta;
                it.clamp_fades();
                track.sort_items();
            }

            Action::TrimEnd { item, to } => {
                let (t, i) = self.find_item(*item).ok_or(ActionError::NoItem(*item))?;
                let it = &self.tracks[t].items[i];
                let source = self.source(it.source).ok_or(ActionError::NoSource(it.source))?;
                // правее конца записи край не уходит
                let latest = it.pos + (source.duration() - it.offset).max(MIN_ITEM_LEN);
                let new_end = (*to).clamp(it.pos + MIN_ITEM_LEN, latest);
                let it = &mut Arc::make_mut(&mut self.tracks[t]).items[i];
                it.len = new_end - it.pos;
                it.clamp_fades();
            }

            Action::Move {
                items,
                delta,
                track_delta,
            } => {
                let ids: BTreeSet<ItemId> = items.iter().copied().collect();
                if ids.is_empty() {
                    return Err(ActionError::Nothing("не выбран ни один элемент"));
                }
                let mut places = Vec::new();
                for &id in &ids {
                    places.push(self.find_item(id).ok_or(ActionError::NoItem(id))?);
                }
                // группа едет целиком: упёрся один элемент, остановились все
                let earliest = places
                    .iter()
                    .map(|&(t, i)| self.tracks[t].items[i].pos)
                    .min()
                    .unwrap_or(Time::ZERO);
                let delta = (*delta).max(-earliest);
                let (top, bottom) = places
                    .iter()
                    .fold((usize::MAX, 0), |(lo, hi), &(t, _)| (lo.min(t), hi.max(t)));
                let last = self.tracks.len() as i64 - 1;
                let track_delta = (*track_delta as i64).clamp(-(top as i64), last - bottom as i64);

                let mut moved: Vec<(usize, Item)> = Vec::new();
                for t in 0..self.tracks.len() {
                    if !self.tracks[t].items.iter().any(|it| ids.contains(&it.id)) {
                        continue;
                    }
                    let track = Arc::make_mut(&mut self.tracks[t]);
                    let (go, stay): (Vec<Item>, Vec<Item>) =
                        track.items.drain(..).partition(|it| ids.contains(&it.id));
                    track.items = stay;
                    moved.extend(go.into_iter().map(|it| (t, it)));
                }
                for (t, mut item) in moved {
                    item.pos += delta;
                    let target = (t as i64 + track_delta) as usize;
                    Arc::make_mut(&mut self.tracks[target]).items.push(item);
                }
                for track in &mut self.tracks {
                    if track
                        .items
                        .windows(2)
                        .any(|w| (w[0].pos, w[0].id) > (w[1].pos, w[1].id))
                    {
                        Arc::make_mut(track).sort_items();
                    }
                }
            }

            Action::Delete { items, ripple } => {
                let ids: BTreeSet<ItemId> = items.iter().copied().collect();
                if ids.is_empty() {
                    return Err(ActionError::Nothing("не выбран ни один элемент"));
                }
                for &id in &ids {
                    self.find_item(id).ok_or(ActionError::NoItem(id))?;
                }
                for track in &mut self.tracks {
                    if !track.items.iter().any(|it| ids.contains(&it.id)) {
                        continue;
                    }
                    let track = Arc::make_mut(track);
                    let mut holes: Vec<(Time, Time)> = track
                        .items
                        .iter()
                        .filter(|it| ids.contains(&it.id))
                        .map(|it| (it.pos, it.end()))
                        .collect();
                    track.items.retain(|it| !ids.contains(&it.id));
                    if *ripple {
                        merge_spans(&mut holes);
                        for it in &mut track.items {
                            it.pos -= closed_before(&holes, it.pos);
                        }
                        track.sort_items();
                        close_envelope(&mut track.volume_envelope, &holes);
                    }
                }
            }

            Action::DeleteRange {
                from,
                to,
                tracks,
                ripple,
                xfade,
            } => {
                let (from, to) = (*from, *to);
                if from < Time::ZERO || to <= from {
                    return Err(invalid("отрезок времени задан неверно"));
                }
                if *xfade < Time::ZERO {
                    return Err(invalid("кроссфейд не бывает короче нуля"));
                }
                for id in tracks {
                    self.track_index(*id).ok_or(ActionError::NoTrack(*id))?;
                }
                let everywhere = tracks.is_empty();
                let gap = to - from;
                for t in 0..self.tracks.len() {
                    if !everywhere && !tracks.contains(&self.tracks[t].id) {
                        continue;
                    }
                    // вырезанное время уходит и с огибающей, даже если элементов оно не задело
                    let moves_points = |point: &EnvPoint| point.pos > from;
                    if *ripple && self.tracks[t].volume_envelope.iter().any(moves_points) {
                        let track = Arc::make_mut(&mut self.tracks[t]);
                        close_envelope(&mut track.volume_envelope, &[(from, to)]);
                    }
                    let touched = self.tracks[t]
                        .items
                        .iter()
                        .any(|it| it.end() > from && (*ripple || it.pos < to));
                    if !touched {
                        continue;
                    }
                    let old = std::mem::take(&mut Arc::make_mut(&mut self.tracks[t]).items);
                    let mut new = Vec::with_capacity(old.len() + 1);
                    for item in old {
                        if item.end() <= from {
                            new.push(item);
                            continue;
                        }
                        if item.pos >= to {
                            let mut item = item;
                            if *ripple {
                                item.pos -= gap;
                            }
                            new.push(item);
                            continue;
                        }
                        // элемент задет отрезком: от него остаётся кусок слева, кусок справа, оба или ничего
                        let left_len = from - item.pos;
                        let right_len = item.end() - to;
                        let keep_left = left_len >= MIN_ITEM_LEN;
                        if keep_left {
                            let mut left = item.clone();
                            left.len = left_len;
                            left.fade_out.len = Time::ZERO;
                            left.clamp_fades();
                            new.push(left);
                        }
                        if right_len >= MIN_ITEM_LEN {
                            let mut right = item.clone();
                            if keep_left {
                                right.id = ItemId(self.alloc_id());
                                outcome.items.push(right.id);
                            }
                            right.offset = item.offset + (to - item.pos);
                            right.len = right_len;
                            right.pos = if *ripple { from } else { to };
                            right.fade_in.len = Time::ZERO;
                            right.clamp_fades();
                            new.push(right);
                        }
                    }
                    if *ripple && *xfade > Time::ZERO {
                        crossfade(&mut new, from, *xfade, &self.sources, self.sample_rate);
                    }
                    let track = Arc::make_mut(&mut self.tracks[t]);
                    track.items = new;
                    track.sort_items();
                }
                if *ripple && everywhere {
                    let shift = |time: Time| {
                        if time >= to {
                            time - gap
                        } else {
                            time.min(from)
                        }
                    };
                    for marker in &mut self.markers {
                        marker.pos = shift(marker.pos);
                        // регион, целиком попавший в вырезанное, остаётся маркером на его месте
                        marker.end = marker.end.map(shift).filter(|end| *end > marker.pos);
                    }
                    self.sort_markers();
                }
            }

            Action::SetItemGain { item, gain_db } => {
                let gain = clamp_gain(*gain_db)?;
                let (track, i) = self.item_mut(*item)?;
                track.items[i].gain_db = gain;
            }

            Action::SetItemMute { item, mute } => {
                let (track, i) = self.item_mut(*item)?;
                track.items[i].mute = *mute;
            }

            Action::SetItemChannels { item, channels } => {
                let (track, i) = self.item_mut(*item)?;
                track.items[i].channels = *channels;
            }

            Action::Normalize { gains } | Action::SetItemGains { gains } => {
                if gains.is_empty() {
                    return Err(ActionError::Nothing("не выбран ни один элемент"));
                }
                for ItemGain { item, gain_db } in gains {
                    let gain = clamp_gain(*gain_db)?;
                    let (track, i) = self.item_mut(*item)?;
                    track.items[i].gain_db = gain;
                }
            }

            Action::RenameItem { item, name } => {
                let (track, i) = self.item_mut(*item)?;
                track.items[i].name = name.trim().to_string();
            }

            Action::SetFadeIn { item, len, shape } => {
                let (track, i) = self.item_mut(*item)?;
                let it = &mut track.items[i];
                it.fade_in = Fade {
                    len: (*len).clamp(Time::ZERO, it.len - it.fade_out.len),
                    shape: *shape,
                };
            }

            Action::SetFadeOut { item, len, shape } => {
                let (track, i) = self.item_mut(*item)?;
                let it = &mut track.items[i];
                it.fade_out = Fade {
                    len: (*len).clamp(Time::ZERO, it.len - it.fade_in.len),
                    shape: *shape,
                };
            }

            Action::AddMarker { pos, name } => {
                let id = MarkerId(self.alloc_id());
                self.markers.push(Marker {
                    id,
                    name: name.trim().to_string(),
                    pos: (*pos).max(Time::ZERO),
                    end: None,
                });
                self.sort_markers();
                outcome.marker = Some(id);
            }

            Action::AddRegion { from, to, name } => {
                let (from, to) = ((*from).max(Time::ZERO), *to);
                if to <= from {
                    return Err(invalid("у региона конец должен быть правее начала"));
                }
                let id = MarkerId(self.alloc_id());
                self.markers.push(Marker {
                    id,
                    name: name.trim().to_string(),
                    pos: from,
                    end: Some(to),
                });
                self.sort_markers();
                outcome.marker = Some(id);
            }

            Action::RenameMarker { marker, name } => self.marker_mut(*marker)?.name = name.trim().to_string(),

            Action::MoveMarker { marker, pos } => {
                let m = self.marker_mut(*marker)?;
                let pos = (*pos).max(Time::ZERO);
                m.end = m.end.map(|end| pos + (end - m.pos));
                m.pos = pos;
                self.sort_markers();
            }

            Action::RemoveMarker { marker } => {
                let before = self.markers.len();
                self.markers.retain(|m| m.id != *marker);
                if self.markers.len() == before {
                    return Err(ActionError::NoMarker(*marker));
                }
            }

            Action::AddEnvelopePoint { track, pos, gain_db } => {
                let point = EnvPoint {
                    pos: (*pos).max(Time::ZERO),
                    gain_db: clamp_envelope_gain(*gain_db)?,
                };
                let points = &mut self.track_mut(*track)?.volume_envelope;
                let at = points.partition_point(|other| other.pos <= point.pos);
                points.insert(at, point);
            }

            Action::MoveEnvelopePoint {
                track,
                index,
                pos,
                gain_db,
            } => {
                let gain_db = clamp_envelope_gain(*gain_db)?;
                let points = &mut self.track_mut(*track)?.volume_envelope;
                if *index >= points.len() {
                    return Err(invalid("такой точки на огибающей нет"));
                }
                let earliest = index
                    .checked_sub(1)
                    .map_or(Time::ZERO, |before| points[before].pos);
                let latest = points.get(index + 1).map_or(Time::MAX, |after| after.pos);
                points[*index] = EnvPoint {
                    pos: (*pos).clamp(earliest, latest),
                    gain_db,
                };
            }

            Action::RemoveEnvelopePoint { track, index } => {
                let points = &mut self.track_mut(*track)?.volume_envelope;
                if *index >= points.len() {
                    return Err(invalid("такой точки на огибающей нет"));
                }
                points.remove(*index);
            }

            Action::ClearEnvelope { track } => {
                let points = &mut self.track_mut(*track)?.volume_envelope;
                if points.is_empty() {
                    return Err(ActionError::Nothing("на огибающей нет точек"));
                }
                points.clear();
            }

            Action::SetSampleRate { rate } => {
                if !(8_000..=384_000).contains(rate) {
                    return Err(invalid(format!("частота {rate} Гц не годится")));
                }
                self.sample_rate = *rate;
            }

            Action::CollectMedia { paths } => {
                for (id, path) in paths {
                    if path.trim().is_empty() {
                        return Err(invalid("у записи пустой путь"));
                    }
                    let source = self
                        .sources
                        .iter_mut()
                        .find(|source| source.id == *id)
                        .ok_or(ActionError::NoSource(*id))?;
                    source.path = path.clone();
                }
            }

            Action::AddEffect { chain, effect, index } => {
                let kind = effect.clone().clamped().map_err(invalid)?;
                let id = EffectId(self.alloc_id());
                let fx = self.chain_mut(*chain)?;
                let index = index.unwrap_or(fx.len()).min(fx.len());
                fx.insert(
                    index,
                    Effect {
                        id,
                        enabled: true,
                        kind,
                    },
                );
                outcome.track = chain.track();
                outcome.effect = Some(id);
            }

            Action::RemoveEffect { chain, effect } => {
                let fx = self.chain_mut(*chain)?;
                let index = effect_index(fx, *effect)?;
                fx.remove(index);
            }

            Action::MoveEffect { chain, effect, index } => {
                let fx = self.chain_mut(*chain)?;
                let from = effect_index(fx, *effect)?;
                let moved = fx.remove(from);
                fx.insert((*index).min(fx.len()), moved);
            }

            Action::SetEffectEnabled {
                chain,
                effect,
                enabled,
            } => self.effect_mut(*chain, *effect)?.enabled = *enabled,

            Action::SetEqualizer { chain, effect, bands } => {
                let settings = EffectKind::Equalizer(crate::effect::Equalizer { bands: bands.clone() })
                    .clamped()
                    .map_err(invalid)?;
                let target = self.effect_mut(*chain, *effect)?;
                if !matches!(target.kind, EffectKind::Equalizer(_)) {
                    return Err(invalid("полосы бывают только у эквалайзера"));
                }
                target.kind = settings;
            }

            Action::SetDenoise {
                chain,
                effect,
                reduction_db,
                threshold_db,
            } => {
                let target = self.effect_mut(*chain, *effect)?;
                let EffectKind::Denoise(denoise) = &target.kind else {
                    return Err(invalid(
                        "глубина и порог вычитания бывают только у шумоподавления",
                    ));
                };
                let mut next = denoise.clone();
                next.reduction_db = *reduction_db;
                next.threshold_db = *threshold_db;
                target.kind = EffectKind::Denoise(next).clamped().map_err(invalid)?;
            }

            Action::SetNoiseProfile {
                chain,
                effect,
                profile,
            } => {
                let target = self.effect_mut(*chain, *effect)?;
                let EffectKind::Denoise(denoise) = &target.kind else {
                    return Err(invalid("отпечаток шума бывает только у шумоподавления"));
                };
                let mut next = denoise.clone();
                next.profile = profile.clone();
                target.kind = EffectKind::Denoise(next).clamped().map_err(invalid)?;
            }

            Action::SetGate { chain, effect, gate } => {
                let gate = gate.clamped().map_err(invalid)?;
                let target = self.effect_mut(*chain, *effect)?;
                if !matches!(target.kind, EffectKind::Gate(_)) {
                    return Err(invalid("это не гейт"));
                }
                target.kind = EffectKind::Gate(gate);
            }

            Action::SetCompressor {
                chain,
                effect,
                compressor,
            } => {
                let compressor = compressor.clamped().map_err(invalid)?;
                let target = self.effect_mut(*chain, *effect)?;
                if !matches!(target.kind, EffectKind::Compressor(_)) {
                    return Err(invalid("это не компрессор"));
                }
                target.kind = EffectKind::Compressor(compressor);
            }

            Action::SetDeEsser {
                chain,
                effect,
                deesser,
            } => {
                let deesser = deesser.clamped().map_err(invalid)?;
                let target = self.effect_mut(*chain, *effect)?;
                if !matches!(target.kind, EffectKind::DeEsser(_)) {
                    return Err(invalid("это не де-эссер"));
                }
                target.kind = EffectKind::DeEsser(deesser);
            }

            Action::SetLimiter {
                chain,
                effect,
                limiter,
            } => {
                let limiter = limiter.clamped().map_err(invalid)?;
                let target = self.effect_mut(*chain, *effect)?;
                if !matches!(target.kind, EffectKind::Limiter(_)) {
                    return Err(invalid("это не лимитер"));
                }
                target.kind = EffectKind::Limiter(limiter);
            }

            Action::SetReverb {
                chain,
                effect,
                reverb,
            } => {
                let reverb = reverb.clamped().map_err(invalid)?;
                let target = self.effect_mut(*chain, *effect)?;
                if !matches!(target.kind, EffectKind::Reverb(_)) {
                    return Err(invalid("это не ревербератор"));
                }
                target.kind = EffectKind::Reverb(reverb);
            }

            Action::Record {
                track,
                path,
                sample_rate,
                channels,
                frames,
                pos,
                offset,
                xfade,
            } => {
                if path.is_empty() || *sample_rate == 0 || *channels == 0 {
                    return Err(invalid("у записи нет файла, частоты или каналов"));
                }
                if *pos < Time::ZERO || *offset < Time::ZERO || *xfade < Time::ZERO {
                    return Err(invalid("место записи задано неверно"));
                }
                self.track_index(*track).ok_or(ActionError::NoTrack(*track))?;
                let source = Source {
                    id: SourceId(self.alloc_id()),
                    path: path.clone(),
                    sample_rate: *sample_rate,
                    channels: *channels,
                    frames: *frames,
                };
                let len = source.duration() - *offset;
                if len < MIN_ITEM_LEN {
                    return Err(invalid("запись слишком короткая"));
                }
                // кусок, который продолжится после записи, сойдётся с ней кроссфейдом: для него
                // звук записи придерживается, потому что за концом файла его уже нет
                let mut end = *pos + len;
                let half = Time(xfade.0 / 2).snap_to_frames(self.sample_rate);
                let goes_on = |item: &Item| item.pos < end && item.end() > end;
                let kept = end - half;
                if kept - *pos >= MIN_ITEM_LEN
                    && self.track(*track).is_some_and(|t| t.items.iter().any(goes_on))
                {
                    end = kept;
                }
                let (source_id, name) = (source.id, source.stem());
                self.sources.push(source);
                let cut = self.apply_in_place(&Action::DeleteRange {
                    from: *pos,
                    to: end,
                    tracks: vec![*track],
                    ripple: false,
                    xfade: Time::ZERO,
                })?;
                let item_id = ItemId(self.alloc_id());
                let mut items = std::mem::take(&mut self.track_mut(*track)?.items);
                items.push(Item {
                    id: item_id,
                    source: source_id,
                    name,
                    pos: *pos,
                    len: end - *pos,
                    offset: *offset,
                    gain_db: 0.0,
                    mute: false,
                    channels: Channels::Stereo,
                    fade_in: Fade::default(),
                    fade_out: Fade::default(),
                });
                if *xfade > Time::ZERO {
                    for at in [*pos, end] {
                        crossfade(&mut items, at, *xfade, &self.sources, self.sample_rate);
                    }
                }
                let target = self.track_mut(*track)?;
                target.items = items;
                target.sort_items();
                outcome.source = Some(source_id);
                outcome.track = Some(*track);
                outcome.items.push(item_id);
                outcome.items.extend(cut.items);
            }

            Action::Arrange { remove, tracks } => {
                if tracks.is_empty() {
                    return Err(invalid("не названо ни одной дорожки"));
                }
                let kept: Vec<TrackId> = tracks.iter().filter_map(|track| track.keep).collect();
                let touched: Vec<TrackId> = remove.iter().chain(&kept).copied().collect();
                let mut place = self.tracks.len();
                for (n, id) in touched.iter().enumerate() {
                    if touched[..n].contains(id) {
                        return Err(invalid("дорожка названа дважды"));
                    }
                    place = place.min(self.track_index(*id).ok_or(ActionError::NoTrack(*id))?);
                }
                let mut laid = Vec::with_capacity(tracks.len());
                for wanted in tracks {
                    let known = |id: TrackId| self.track(id).ok_or(ActionError::NoTrack(id)).cloned();
                    let mut track = match (wanted.keep, wanted.like) {
                        (Some(id), _) => known(id)?,
                        (None, Some(id)) => {
                            let mut track = known(id)?;
                            track.id = TrackId(self.alloc_id());
                            for effect in &mut track.fx {
                                effect.id = EffectId(self.alloc_id());
                            }
                            (track.mute, track.solo) = (wanted.mute, false);
                            track.items.clear();
                            track
                        }
                        (None, None) => Track {
                            id: TrackId(self.alloc_id()),
                            name: String::new(),
                            gain_db: 0.0,
                            pan: 0.0,
                            mute: wanted.mute,
                            solo: false,
                            delay: Time::ZERO,
                            volume_envelope: Vec::new(),
                            fx: Vec::new(),
                            items: Vec::new(),
                        },
                    };
                    track.name = wanted.name.trim().to_string();
                    if let Some(items) = &wanted.items {
                        track.items = self.lay(items)?;
                        track.sort_items();
                        outcome.items.extend(track.items.iter().map(|item| item.id));
                    }
                    outcome.tracks.push(track.id);
                    laid.push(Arc::new(track));
                }
                self.tracks.retain(|track| !touched.contains(&track.id));
                let place = place.min(self.tracks.len());
                self.tracks.splice(place..place, laid);
            }
        }
        Ok(outcome)
    }

    /// Собрать элементы дорожки из кусков записей.
    fn lay(&mut self, items: &[NewItem]) -> Result<Vec<Item>, ActionError> {
        let mut laid = Vec::with_capacity(items.len());
        for item in items {
            let source = self
                .source(item.source)
                .ok_or(ActionError::NoSource(item.source))?;
            // длина записи в тиках для редких частот округляется: кадр запаса
            let slack = Time::from_frames(1, source.sample_rate);
            if item.pos < Time::ZERO
                || item.offset < Time::ZERO
                || item.len < MIN_ITEM_LEN
                || item.offset + item.len > source.duration() + slack
            {
                return Err(invalid(format!("кусок «{}» выходит за запись", item.name)));
            }
            let mut item = Item {
                id: ItemId(self.alloc_id()),
                source: item.source,
                name: item.name.clone(),
                pos: item.pos,
                len: item.len,
                offset: item.offset,
                gain_db: clamp_gain(item.gain_db)?,
                mute: item.mute,
                channels: item.channels,
                fade_in: item.fade_in,
                fade_out: item.fade_out,
            };
            item.clamp_fades();
            laid.push(item);
        }
        Ok(laid)
    }

    /// Цепочка эффектов дорожки или мастера на запись.
    fn chain_mut(&mut self, of: ChainOf) -> Result<&mut Vec<Effect>, ActionError> {
        match of {
            ChainOf::Master => Ok(&mut self.master.fx),
            ChainOf::Track(track) => Ok(&mut self.track_mut(track)?.fx),
        }
    }

    /// Эффект цепочки на запись.
    fn effect_mut(&mut self, chain: ChainOf, effect: EffectId) -> Result<&mut Effect, ActionError> {
        let fx = self.chain_mut(chain)?;
        let index = effect_index(fx, effect)?;
        Ok(&mut fx[index])
    }
}

/// Склеить отрезки, которые касаются или перекрываются. На выходе они идут по порядку.
fn merge_spans(spans: &mut Vec<(Time, Time)>) {
    spans.sort();
    let mut merged: Vec<(Time, Time)> = Vec::with_capacity(spans.len());
    for &(start, end) in spans.iter() {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    *spans = merged;
}

/// Сколько вырезанного времени лежит левее момента `time`.
fn closed_before(holes: &[(Time, Time)], time: Time) -> Time {
    holes
        .iter()
        .map(|&(start, end)| (end.min(time) - start).max(Time::ZERO))
        .fold(Time::ZERO, |sum, len| sum + len)
}
