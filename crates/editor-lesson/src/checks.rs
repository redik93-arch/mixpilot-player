//! Проверки урока: что сейчас в проекте ученика и что получилось в готовом файле.
//!
//! Каждая проверка даёт вердикт: выполнено, не выполнено или пока нельзя сказать (нет готового
//! файла, нет решения преподавателя), значение для экрана («фейд 12 мс») и что нужно («от 50 мс
//! до 1,00 с»). Способ не проверяется, только состояние проекта и результат; действия ученика —
//! отдельный мягкий вид проверки.
//!
//! Правила те же, что в приложении MixPilot: один урок обе программы проверяют одинаково.

use crate::fmt;
use crate::lesson::{
    effect_type_of, find_param, pattern, BandField, BandSel, Check, CheckKind, Cond, EnvelopeProp, Equals,
    FxProp, ItemProp, ItemSel, MarkerProp, Near, ProjectProp, RelativeProp, RenderProp, ResultProp, SeenWhat,
    SourceProp, TrackProp, TrackRef, Versus,
};
use mixpilot_editor_audio::Measure;
use mixpilot_editor_core::{
    Band, Channels, Effect, EffectKind, EnvPoint, Item, Marker, Project, Track, TrackId,
};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Что вышло у проверки.
#[derive(Debug, Clone, PartialEq)]
pub struct Verdict {
    /// `Some(true)` — выполнено, `Some(false)` — нет, `None` — пока нельзя сказать.
    pub ok: Option<bool>,
    /// Что сейчас, словами для ученика.
    pub value: String,
    /// Что нужно или почему нельзя сказать.
    pub detail: String,
}

impl Verdict {
    fn new(ok: impl Into<Option<bool>>, value: impl Into<String>, detail: impl Into<String>) -> Verdict {
        Verdict {
            ok: ok.into(),
            value: value.into(),
            detail: detail.into(),
        }
    }
}

/// Готовый файл ученика после «Проверить».
#[derive(Debug, Clone, PartialEq)]
pub struct RenderOutcome {
    pub path: PathBuf,
    pub exists: bool,
    /// Измерение файла, прочитанного с диска.
    pub measure: Option<Measure>,
    /// Разрядность файла.
    pub bits: Option<u16>,
    /// Почему файла нет или почему он не измерен.
    pub error: Option<String>,
}

/// Действие ученика за шаг: короткое имя из журнала и название, как в меню «Правка».
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ActionDone {
    pub code: String,
    pub label: String,
}

/// Что ученик делал за шаг, кроме правок.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Seen {
    /// Включал воспроизведение.
    Playing,
    /// Переставлял курсор.
    CursorMoved,
    /// Выделял время на линейке.
    TimeSel,
    /// Кнопка M на дорожке горела.
    Mute(TrackId),
    /// Кнопка S на дорожке горела.
    Solo(TrackId),
    /// Панорама дорожки была сдвинута.
    Pan(TrackId),
    /// Громкость дорожки была сдвинута.
    Vol(TrackId),
    /// Кнопка M мастера горела.
    MasterMute,
    /// Громкость мастера была сдвинута.
    MasterVol,
    /// Повтор был включён.
    Repeat,
}

/// Всё, на что смотрят проверки.
pub struct Context<'a> {
    /// Проект ученика.
    pub project: &'a Project,
    /// Файл проекта.
    pub file: Option<&'a Path>,
    /// В проекте есть несохранённые правки.
    pub dirty: bool,
    /// Курсор, секунды.
    pub cursor: f64,
    /// Выделение времени на линейке: начало и конец, секунды.
    pub time_sel: Option<(f64, f64)>,
    /// Решение преподавателя.
    pub reference: Option<&'a Project>,
    /// Измерение его готового файла.
    pub reference_measure: Option<&'a Measure>,
    /// Измерение записи урока.
    pub material_measure: Option<&'a Measure>,
    /// Последний готовый файл ученика.
    pub render: Option<&'a RenderOutcome>,
    pub actions: &'a BTreeSet<ActionDone>,
    pub seen: &'a BTreeSet<Seen>,
    /// Папка ученика для этого урока.
    pub work_dir: Option<&'a Path>,
}

const NO_REFERENCE: &str =
    "нет решения преподавателя для сравнения: преподаватель записывает его в меню «Урок»";

// ---------------------------------------------------------------- величины

/// В чём измеряется значение: от этого зависит, как оно пишется.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Unit {
    /// Место на ленте или в записи: «0:07,2».
    Position,
    /// Длительность: «120 мс», «2,35 с».
    Duration,
    /// Уровень на шкале: «−16,2 LUFS».
    Level(&'static str),
    /// Усиление или разница уровней со знаком: «+1,5 дБ».
    Gain,
    /// Разброс уровней без знака: «3,2 дБ».
    Spread,
    /// Разница громкостей со знаком: «−0,8 LU».
    SignedLu,
    /// Диапазон громкости: «7,3 LU».
    Lu,
    Whole,
    /// Разница счётчиков: «+2».
    SignedWhole,
    Number,
    /// Панорама: «−30%».
    Percent,
    Hertz,
    /// Доля полной шкалы: «0,12%».
    Share,
    /// Похожесть каналов: «0,98».
    Correlation,
    /// Режим каналов элемента по номеру: «моно L».
    Channels,
    /// Уровень звона: «−38,0 дБFS», а без звона «звона нет».
    Ring,
    /// Время параметра эффекта в миллисекундах: «1,0 мс», «200 мс».
    Millis,
    /// Доля параметра эффекта в процентах, без знака: «20 %».
    Part,
}

impl Unit {
    fn show(self, v: f64) -> String {
        match self {
            Unit::Position => fmt::position(v),
            Unit::Duration => fmt::seconds(v),
            Unit::Level(unit) => fmt::level(v, unit),
            Unit::Gain => fmt::decibels(v),
            Unit::Spread => format!("{} дБ", fmt::fixed(v, 1)),
            Unit::SignedLu => fmt::level(v, "LU"),
            Unit::Lu => format!("{} LU", fmt::fixed(v, 1)),
            Unit::Whole => fmt::whole(v),
            Unit::SignedWhole if v > 0.0 => format!("+{}", fmt::whole(v)),
            Unit::SignedWhole => fmt::whole(v),
            Unit::Number => fmt::number(v),
            Unit::Percent => fmt::percent(v),
            Unit::Hertz => fmt::hertz(v),
            Unit::Share => format!("{}%", fmt::fixed(v * 100.0, 2)),
            Unit::Correlation if v.is_finite() => fmt::fixed(v, 2),
            Unit::Correlation => "—".into(),
            Unit::Ring if v == f64::NEG_INFINITY => "звона нет".into(),
            Unit::Ring => fmt::level(v, "дБFS"),
            Unit::Millis if v.is_finite() => {
                format!("{} мс", fmt::fixed(v, if v.abs() < 10.0 { 1 } else { 0 }))
            }
            Unit::Millis => "—".into(),
            Unit::Part if v.is_finite() => format!("{} %", fmt::whole(v)),
            Unit::Part => "—".into(),
            Unit::Channels => Channels::ALL
                .into_iter()
                .find(|mode| f64::from(mode.number()) == v)
                .map_or_else(
                    || format!("режим {}", fmt::number(v)),
                    |mode| mode.short().to_string(),
                ),
        }
    }

    /// Допуск: расстояние без знака, в относительных единицах («±0,3 с», «±1,0 LU»).
    fn span(self, v: f64) -> String {
        match self {
            Unit::Position | Unit::Duration => fmt::seconds(v),
            Unit::Level("LUFS") | Unit::SignedLu | Unit::Lu => format!("{} LU", fmt::fixed(v, 1)),
            Unit::Level(_) | Unit::Gain | Unit::Spread | Unit::Ring => format!("{} дБ", fmt::fixed(v, 1)),
            Unit::Whole | Unit::SignedWhole | Unit::Channels => fmt::whole(v),
            Unit::Percent => format!("{}%", fmt::whole(v)),
            Unit::Number | Unit::Hertz | Unit::Share | Unit::Correlation | Unit::Millis | Unit::Part => {
                self.show(v)
            }
        }
    }

    /// В чём пишется разница двух таких значений.
    fn delta(self) -> Unit {
        match self {
            Unit::Level("LUFS") => Unit::SignedLu,
            Unit::Level(_) | Unit::Ring => Unit::Gain,
            Unit::Whole => Unit::SignedWhole,
            other => other,
        }
    }
}

// ---------------------------------------------------------------- условие

pub(crate) fn same_text(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// Образец в слова для ученика: `^проповедь.*\.mixproj$` → «проповедь….mixproj». Сложный
/// образец остаётся как есть.
fn human_regex(text: &str) -> String {
    let body = text.strip_prefix('^').unwrap_or(text);
    let simple = body
        .chars()
        .all(|c| c.is_alphanumeric() || " _.*\\$()|?+-[]".contains(c));
    if !simple {
        return text.to_string();
    }
    body.strip_suffix('$')
        .unwrap_or(body)
        .replace(".*", "…")
        .replace("\\.", ".")
}

/// Условие словами: «от 50 мс до 1,00 с», «±300 мс от решения преподавателя (0:07,2)», «= да».
fn describe_cond(cond: &Cond, unit: Unit, reference: Option<f64>) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(near) = cond.near {
        let tolerance = unit.span(cond.tolerance.unwrap_or(0.0));
        match near {
            Near::Reference => match reference.filter(|value| value.is_finite()) {
                Some(value) => parts.push(format!(
                    "±{tolerance} от решения преподавателя ({})",
                    unit.show(value)
                )),
                None => parts.push(format!("±{tolerance} от решения преподавателя")),
            },
            Near::Value(value) => parts.push(format!("±{tolerance} от {}", unit.show(value))),
        }
    }
    match &cond.equals {
        Some(Equals::Flag(flag)) => parts.push(format!("= {}", fmt::yes_no(*flag))),
        Some(Equals::Number(number)) => parts.push(format!("= {}", unit.show(*number))),
        Some(Equals::Text(text)) => parts.push(format!("= «{text}»")),
        None => {}
    }
    if let Some(sample) = &cond.matches {
        parts.push(format!("по образцу «{}»", human_regex(sample)));
    }
    match (cond.min, cond.max) {
        (Some(min), Some(max)) => parts.push(format!("от {} до {}", unit.show(min), unit.show(max))),
        (Some(min), None) => parts.push(format!("не меньше {}", unit.show(min))),
        (None, Some(max)) => parts.push(format!("не больше {}", unit.show(max))),
        (None, None) => {}
    }
    parts.join(", ")
}

/// Выполняется ли условие для числа. `None` — нужно решение преподавателя, а его нет.
pub fn holds_number(v: f64, cond: &Cond, reference: Option<f64>) -> Option<bool> {
    if let Some(near) = cond.near {
        let target = match near {
            Near::Reference => reference,
            Near::Value(value) => Some(value),
        };
        let target = target.filter(|value| value.is_finite())?;
        if !v.is_finite() || (v - target).abs() > cond.tolerance.unwrap_or(0.0) + 1e-9 {
            return Some(false);
        }
    }
    match &cond.equals {
        Some(Equals::Number(number)) if (v - number).abs() > 1e-6 => return Some(false),
        // число сравнили со словом: автор урока ошибся, молча пропускать нельзя
        Some(Equals::Text(text)) => match text.trim().replace(',', ".").parse::<f64>() {
            Ok(number) if (v - number).abs() <= 1e-6 => {}
            _ => return Some(false),
        },
        Some(Equals::Flag(flag)) if (v != 0.0) != *flag => return Some(false),
        _ => {}
    }
    if cond.min.is_some_and(|min| v < min - 1e-9) || cond.max.is_some_and(|max| v > max + 1e-9) {
        return Some(false);
    }
    Some(true)
}

fn holds_flag(v: bool, cond: &Cond) -> bool {
    match cond.equals {
        Some(Equals::Flag(flag)) => v == flag,
        _ => v,
    }
}

fn holds_text(v: &str, cond: &Cond) -> bool {
    match &cond.equals {
        Some(Equals::Text(text)) if !same_text(v, text) => return false,
        Some(Equals::Number(number)) if v.trim() != number.to_string() => return false,
        Some(Equals::Flag(_)) => return false,
        _ => {}
    }
    match &cond.matches {
        Some(sample) => pattern(sample).is_ok_and(|regex| regex.is_match(v)),
        None => true,
    }
}

fn wants_absent(cond: &Cond) -> bool {
    cond.equals == Some(Equals::Flag(false))
}

/// Число против условия.
fn judge(v: f64, cond: &Cond, unit: Unit, reference: Option<f64>) -> Verdict {
    let need = describe_cond(cond, unit, reference);
    if !v.is_finite() && v != f64::NEG_INFINITY {
        return Verdict::new(
            false,
            "—",
            if need.is_empty() {
                "нет значения".into()
            } else {
                need
            },
        );
    }
    let ok = if cond.is_empty() {
        Some(true)
    } else {
        holds_number(v, cond, reference)
    };
    match ok {
        Some(ok) => Verdict::new(ok, unit.show(v), need),
        None => Verdict::new(None, unit.show(v), NO_REFERENCE),
    }
}

struct Labeled {
    label: String,
    v: f64,
    reference: Option<f64>,
}

/// Несколько значений (все элементы, все стыки): показываются те, что не в норме.
fn judge_many(values: &[Labeled], cond: &Cond, unit: Unit, empty: &str) -> Verdict {
    if values.is_empty() {
        return Verdict::new(false, empty, describe_cond(cond, unit, None));
    }
    let results: Vec<Option<bool>> = values
        .iter()
        .map(|x| {
            if !x.v.is_finite() && x.v != f64::NEG_INFINITY {
                Some(false)
            } else if cond.is_empty() {
                Some(true)
            } else {
                holds_number(x.v, cond, x.reference)
            }
        })
        .collect();
    if results.contains(&None) {
        let shown: Vec<String> = values.iter().map(|x| unit.show(x.v)).collect();
        return Verdict::new(None, shown.join(" · "), NO_REFERENCE);
    }
    let bad: Vec<&Labeled> = values
        .iter()
        .zip(&results)
        .filter(|(_, ok)| **ok == Some(false))
        .map(|(x, _)| x)
        .collect();
    if let [only] = values {
        return Verdict::new(
            bad.is_empty(),
            unit.show(only.v),
            describe_cond(cond, unit, only.reference),
        );
    }
    let value = if bad.is_empty() {
        format!("все {} в норме", values.len())
    } else {
        let first: Vec<String> = bad
            .iter()
            .take(3)
            .map(|x| format!("{} {}", x.label, unit.show(x.v)))
            .collect();
        let more = if bad.len() > 3 {
            format!(" и ещё {}", bad.len() - 3)
        } else {
            String::new()
        };
        format!("не в норме: {}{more}", first.join(", "))
    };
    Verdict::new(bad.is_empty(), value, describe_cond(cond, unit, None))
}

// ---------------------------------------------------------------- доступ к проекту

fn track_label(track: &TrackRef) -> String {
    match track {
        TrackRef::Number(n) => format!("дорожка {n}"),
        TrackRef::Name(name) => format!("дорожка «{name}»"),
        TrackRef::Master => "мастер".into(),
    }
}

/// «Чего нет»: дорожки 1, дорожки «Речь».
fn of_track(track: &TrackRef) -> String {
    match track {
        TrackRef::Number(n) => format!("дорожки {n}"),
        TrackRef::Name(name) => format!("дорожки «{name}»"),
        TrackRef::Master => "мастера".into(),
    }
}

/// «Где»: на дорожке 1, на мастере.
fn on_track(track: &TrackRef) -> String {
    match track {
        TrackRef::Number(n) => format!("на дорожке {n}"),
        TrackRef::Name(name) => format!("на дорожке «{name}»"),
        TrackRef::Master => "на мастере".into(),
    }
}

/// Дорожка по номеру сверху вниз или по имени; вместе с ней её номер с единицы.
pub fn find_track<'a>(project: &'a Project, track: &TrackRef) -> Option<(usize, &'a Track)> {
    let index = match track {
        TrackRef::Number(n) => n.checked_sub(1)?,
        TrackRef::Name(name) => project.tracks.iter().position(|t| same_text(&t.name, name))?,
        TrackRef::Master => return None,
    };
    project.tracks.get(index).map(|t| (index + 1, t.as_ref()))
}

/// Цепочка эффектов дорожки или мастера. `None` — такой дорожки в проекте нет.
fn find_chain<'a>(project: &'a Project, track: &TrackRef) -> Option<&'a [Effect]> {
    match track {
        TrackRef::Master => Some(&project.master.fx),
        _ => find_track(project, track).map(|(_, track)| track.fx.as_slice()),
    }
}

fn no_track(track: &TrackRef) -> Verdict {
    Verdict::new(
        false,
        "нет дорожки",
        format!("{} не найдена в проекте", track_label(track)),
    )
}

fn sorted_items(track: &Track) -> Vec<&Item> {
    let mut items: Vec<&Item> = track.items.iter().collect();
    items.sort_by_key(|item| item.pos);
    items
}

/// Имя файла без папок: пути Windows и других систем читаются одинаково.
pub(crate) fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn folder_of(path: &str) -> &str {
    match path.rfind(['/', '\\']) {
        Some(slash) => &path[..slash],
        None => "",
    }
}

fn item_file<'a>(project: &'a Project, item: &Item) -> &'a str {
    project
        .source(item.source)
        .map_or("", |source| file_name(&source.path))
}

// ---------------------------------------------------------------- проверки по проекту

fn item_value(item: &Item, prop: ItemProp) -> f64 {
    match prop {
        ItemProp::Start => item.pos.as_secs_f64(),
        ItemProp::End => item.end().as_secs_f64(),
        ItemProp::Length => item.len.as_secs_f64(),
        ItemProp::SrcStart => item.offset.as_secs_f64(),
        ItemProp::SrcEnd => item.source_end().as_secs_f64(),
        ItemProp::FadeIn => item.fade_in.len.as_secs_f64(),
        ItemProp::FadeOut => item.fade_out.len.as_secs_f64(),
        ItemProp::Vol => f64::from(item.gain_db),
        ItemProp::ChanMode => f64::from(item.channels.number()),
        // у элемента редактора одна запись, и играет она как записана
        ItemProp::Takes | ItemProp::Rate => 1.0,
        _ => f64::NAN,
    }
}

fn item_unit(prop: ItemProp) -> Unit {
    match prop {
        ItemProp::Start | ItemProp::End | ItemProp::SrcStart | ItemProp::SrcEnd => Unit::Position,
        ItemProp::Length | ItemProp::FadeIn | ItemProp::FadeOut => Unit::Duration,
        ItemProp::Vol | ItemProp::TakeVol => Unit::Gain,
        ItemProp::Rate => Unit::Number,
        ItemProp::ChanMode => Unit::Channels,
        _ => Unit::Whole,
    }
}

fn eval_item(track_ref: &TrackRef, sel: ItemSel, prop: ItemProp, cond: &Cond, ctx: &Context) -> Verdict {
    let Some((_, track)) = find_track(ctx.project, track_ref) else {
        return no_track(track_ref);
    };
    let items = sorted_items(track);
    let reference_items = ctx
        .reference
        .and_then(|reference| find_track(reference, track_ref))
        .map(|(_, track)| sorted_items(track));
    if prop == ItemProp::Count {
        let reference = reference_items.as_ref().map(|list| list.len() as f64);
        return judge(items.len() as f64, cond, Unit::Whole, reference);
    }
    let chosen: Vec<usize> = match sel {
        ItemSel::All => (0..items.len()).collect(),
        ItemSel::First => (0..items.len()).take(1).collect(),
        ItemSel::Last => items.len().checked_sub(1).into_iter().collect(),
        ItemSel::Nth(n) => (n >= 1 && n <= items.len()).then(|| n - 1).into_iter().collect(),
    };
    if chosen.is_empty() {
        let value = if items.is_empty() {
            "на дорожке нет элементов"
        } else {
            "нет такого элемента"
        };
        return Verdict::new(false, value, describe_cond(cond, item_unit(prop), None));
    }
    match prop {
        ItemProp::Mute => {
            let all_hold = chosen.iter().all(|&k| holds_flag(items[k].mute, cond));
            let shown: Vec<&str> = chosen.iter().map(|&k| fmt::yes_no(items[k].mute)).collect();
            let need = describe_cond(cond, Unit::Number, None);
            Verdict::new(
                all_hold,
                shown.join(" · "),
                if need.is_empty() { "= да".into() } else { need },
            )
        }
        ItemProp::File | ItemProp::Name => {
            let names: Vec<&str> = chosen
                .iter()
                .map(|&k| {
                    if prop == ItemProp::File {
                        item_file(ctx.project, items[k])
                    } else {
                        items[k].name.as_str()
                    }
                })
                .collect();
            let all_hold = names.iter().all(|name| holds_text(name, cond));
            let shown: Vec<&str> = names
                .iter()
                .map(|name| {
                    if name.is_empty() {
                        "без имени"
                    } else {
                        name
                    }
                })
                .collect();
            Verdict::new(
                all_hold,
                shown.join(" · "),
                describe_cond(cond, Unit::Number, None),
            )
        }
        _ => {
            let values: Vec<Labeled> = chosen
                .iter()
                .map(|&k| Labeled {
                    label: if items.len() > 1 {
                        format!("элемент {}", k + 1)
                    } else {
                        "элемент".into()
                    },
                    v: item_value(items[k], prop),
                    reference: reference_items
                        .as_ref()
                        .and_then(|list| list.get(k))
                        .map(|item| item_value(item, prop)),
                })
                .collect();
            judge_many(&values, cond, item_unit(prop), "нет элементов")
        }
    }
}

fn eval_gap(track_ref: &TrackRef, overlap: bool, cond: &Cond, ctx: &Context) -> Verdict {
    let Some((_, track)) = find_track(ctx.project, track_ref) else {
        return no_track(track_ref);
    };
    let items = sorted_items(track);
    let values: Vec<Labeled> = items
        .windows(2)
        .enumerate()
        .map(|(k, pair)| {
            let gap = (pair[1].pos - pair[0].end()).as_secs_f64();
            Labeled {
                label: format!("стык {}", k + 1),
                v: if overlap { (-gap).max(0.0) } else { gap },
                reference: None,
            }
        })
        .collect();
    if values.is_empty() {
        let value = if items.is_empty() {
            "нет элементов"
        } else {
            "один элемент: стыков нет"
        };
        return Verdict::new(true, value, describe_cond(cond, Unit::Duration, None));
    }
    judge_many(&values, cond, Unit::Duration, "нет стыков")
}

/// Точки огибающей громкости дорожки в окне `from`–`to` (секунды; края входят).
fn envelope_points(track: &Track, from: Option<f64>, to: Option<f64>) -> Vec<&EnvPoint> {
    track
        .volume_envelope
        .iter()
        .filter(|point| {
            let at = point.pos.as_secs_f64();
            from.is_none_or(|from| at >= from - 1e-6) && to.is_none_or(|to| at <= to + 1e-6)
        })
        .collect()
}

fn eval_envelope(
    track_ref: &TrackRef,
    prop: EnvelopeProp,
    window: (Option<f64>, Option<f64>),
    cond: &Cond,
    ctx: &Context,
) -> Verdict {
    let Some((_, track)) = find_track(ctx.project, track_ref) else {
        return no_track(track_ref);
    };
    let (from, to) = window;
    let points = envelope_points(track, from, to);
    let place = match window {
        (None, None) => String::new(),
        _ => format!(
            " в окне {}–{}",
            fmt::position(from.unwrap_or(0.0)),
            to.map_or_else(|| "конец".to_string(), fmt::position)
        ),
    };
    if prop == EnvelopeProp::Count {
        let reference = ctx
            .reference
            .and_then(|reference| find_track(reference, track_ref))
            .map(|(_, theirs)| envelope_points(theirs, from, to).len() as f64);
        let verdict = judge(points.len() as f64, cond, Unit::Whole, reference);
        let value = format!("{}{place}", fmt::count(points.len(), "точка", "точки", "точек"));
        return Verdict { value, ..verdict };
    }
    if points.is_empty() {
        return Verdict::new(
            false,
            format!("нет точек{place}"),
            describe_cond(cond, Unit::Gain, None),
        );
    }
    let gains = points.iter().map(|point| f64::from(point.gain_db));
    if prop == EnvelopeProp::Range {
        let (low, high) = gains.fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), gain| {
            (low.min(gain), high.max(gain))
        });
        return judge(high - low, cond, Unit::Spread, None);
    }
    let values: Vec<Labeled> = points
        .iter()
        .enumerate()
        .map(|(k, point)| Labeled {
            label: format!("точка {} ({})", k + 1, fmt::position(point.pos.as_secs_f64())),
            v: f64::from(point.gain_db),
            reference: None,
        })
        .collect();
    judge_many(&values, cond, Unit::Gain, "нет точек")
}

fn markers<'a>(project: &'a Project, region: bool, name: Option<&str>) -> Vec<&'a Marker> {
    project
        .markers
        .iter()
        .filter(|marker| marker.is_region() == region)
        .filter(|marker| name.is_none_or(|name| same_text(&marker.name, name)))
        .collect()
}

fn eval_marker(region: bool, name: Option<&str>, prop: MarkerProp, cond: &Cond, ctx: &Context) -> Verdict {
    let list = markers(ctx.project, region, name);
    let reference_list = ctx.reference.map(|reference| markers(reference, region, name));
    if prop == MarkerProp::Count {
        let reference = reference_list.as_ref().map(|list| list.len() as f64);
        return judge(list.len() as f64, cond, Unit::Whole, reference);
    }
    let name = name.unwrap_or_default();
    let kind = if region { "регион" } else { "маркер" };
    let needed = format!("нужен {kind} «{name}»");
    let found = list.first();
    if prop == MarkerProp::Exists {
        let value = match found {
            Some(marker) => {
                let end = marker
                    .end
                    .map(|end| format!("–{}", fmt::position(end.as_secs_f64())))
                    .unwrap_or_default();
                format!(
                    "{kind} «{}» {}{end}",
                    marker.name,
                    fmt::position(marker.pos.as_secs_f64())
                )
            }
            None => "нет".into(),
        };
        let detail = if wants_absent(cond) {
            format!("{kind}а «{name}» быть не должно")
        } else {
            needed
        };
        return Verdict::new(holds_flag(found.is_some(), cond), value, detail);
    }
    let Some(marker) = found else {
        return Verdict::new(false, "нет", needed);
    };
    let value = |marker: &Marker| match prop {
        MarkerProp::Pos => marker.pos.as_secs_f64(),
        MarkerProp::End => marker.end.map_or(f64::NAN, |end| end.as_secs_f64()),
        _ => marker
            .end
            .map_or(f64::NAN, |end| (end - marker.pos).as_secs_f64()),
    };
    let unit = if prop == MarkerProp::Length {
        Unit::Duration
    } else {
        Unit::Position
    };
    let reference = reference_list.and_then(|list| list.first().map(|marker| value(marker)));
    judge(value(marker), cond, unit, reference)
}

fn eval_track(track_ref: Option<&TrackRef>, prop: TrackProp, cond: &Cond, ctx: &Context) -> Verdict {
    let reference_count = ctx.reference.map(|reference| reference.tracks.len() as f64);
    if prop == TrackProp::Count {
        return judge(
            ctx.project.tracks.len() as f64,
            cond,
            Unit::Whole,
            reference_count,
        );
    }
    let Some(track_ref) = track_ref else {
        return Verdict::new(false, "—", "в проверке не названа дорожка");
    };
    if *track_ref == TrackRef::Master {
        return eval_master(prop, cond, ctx);
    }
    let found = find_track(ctx.project, track_ref);
    if prop == TrackProp::Exists {
        let value = match found {
            Some((index, track)) if track.name.is_empty() => format!("есть: {index}. без имени"),
            Some((index, track)) => format!("есть: {index}. {}", track.name),
            None => "нет".into(),
        };
        let detail = if wants_absent(cond) {
            format!("{} быть не должно", of_track(track_ref))
        } else {
            format!("нужна {}", track_label(track_ref))
        };
        return Verdict::new(holds_flag(found.is_some(), cond), value, detail);
    }
    let Some((_, track)) = found else {
        return no_track(track_ref);
    };
    let reference = ctx
        .reference
        .and_then(|reference| find_track(reference, track_ref))
        .map(|(_, track)| track);
    let flag = |value: bool| {
        let need = describe_cond(cond, Unit::Number, None);
        Verdict::new(
            holds_flag(value, cond),
            fmt::yes_no(value),
            if need.is_empty() { "= да".into() } else { need },
        )
    };
    match prop {
        TrackProp::Name => Verdict::new(
            holds_text(&track.name, cond),
            if track.name.is_empty() {
                "без имени"
            } else {
                track.name.as_str()
            },
            describe_cond(cond, Unit::Number, None),
        ),
        TrackProp::Vol => judge(
            f64::from(track.gain_db),
            cond,
            Unit::Gain,
            reference.map(|track| f64::from(track.gain_db)),
        ),
        TrackProp::Pan => judge(
            f64::from(track.pan) * 100.0,
            cond,
            Unit::Percent,
            reference.map(|track| f64::from(track.pan) * 100.0),
        ),
        TrackProp::Mute => flag(track.mute),
        TrackProp::Solo => flag(track.solo),
        TrackProp::Items => judge(
            track.items.len() as f64,
            cond,
            Unit::Whole,
            reference.map(|track| track.items.len() as f64),
        ),
        // эффекты в обходе тоже стоят в цепочке
        TrackProp::FxCount => judge(
            track.fx.len() as f64,
            cond,
            Unit::Whole,
            reference.map(|track| track.fx.len() as f64),
        ),
        _ => Verdict::new(
            false,
            "—",
            format!("свойства {} у дорожки в Studio нет", prop.name()),
        ),
    }
}

/// Мастер: у него в редакторе эффекты, громкость и заглушение, и есть он в каждом проекте.
fn eval_master(prop: TrackProp, cond: &Cond, ctx: &Context) -> Verdict {
    let master = &ctx.project.master;
    match prop {
        TrackProp::Exists => Verdict::new(holds_flag(true, cond), "есть", "мастер есть в каждом проекте"),
        TrackProp::Vol => judge(
            f64::from(master.gain_db),
            cond,
            Unit::Gain,
            ctx.reference.map(|reference| f64::from(reference.master.gain_db)),
        ),
        TrackProp::Mute => {
            let need = describe_cond(cond, Unit::Number, None);
            Verdict::new(
                holds_flag(master.mute, cond),
                fmt::yes_no(master.mute),
                if need.is_empty() { "= да".into() } else { need },
            )
        }
        TrackProp::FxCount => judge(
            master.fx.len() as f64,
            cond,
            Unit::Whole,
            ctx.reference.map(|reference| reference.master.fx.len() as f64),
        ),
        _ => Verdict::new(
            false,
            "—",
            format!("свойства {} у мастера в Studio нет", prop.name()),
        ),
    }
}

// ---------------------------------------------------------------- эффекты

/// Эффект, который проверка ищет по имени: первый в цепочке `fx` эффект того же вида, и его место
/// с единицы.
fn find_effect<'a>(fx: &'a [Effect], name: &str) -> Option<(usize, &'a Effect)> {
    let kind = effect_type_of(name)?;
    fx.iter()
        .enumerate()
        .find(|(_, effect)| effect.kind.kind() == kind)
        .map(|(index, effect)| (index + 1, effect))
}

/// Как эффект называет экран: по-редакторски, а если такого в редакторе нет — как в уроке.
fn effect_title(name: &str) -> String {
    effect_type_of(name).map_or_else(|| name.to_string(), |kind| kind.title().to_string())
}

/// Слово параметра вида «вкл»: так плагины пишут включённый переключатель.
fn is_on_text(text: &str) -> bool {
    matches!(
        text.trim().to_lowercase().as_str(),
        "on" | "yes" | "true" | "1" | "вкл" | "да"
    )
}

/// В чём измеряется параметр эффекта: по тому, как он написан в окне. Число параметра — в тех
/// же единицах: время ревербератора в секундах, частоты в герцах, доля в процентах.
fn param_unit(text: &str) -> Unit {
    if text.ends_with(" дБ") {
        Unit::Gain
    } else if text.ends_with(" мс") {
        Unit::Millis
    } else if text.ends_with(" Гц") || text.ends_with(" кГц") {
        Unit::Hertz
    } else if text.ends_with(" с") {
        Unit::Duration
    } else if text.ends_with(" %") {
        Unit::Part
    } else {
        Unit::Number
    }
}

fn bands_of<'a>(effect: &'a Effect, sel: &BandSel) -> Vec<&'a Band> {
    match &effect.kind {
        EffectKind::Equalizer(eq) => eq
            .bands
            .iter()
            .filter(|band| sel.kinds.contains(&band.kind))
            .collect(),
        _ => Vec::new(),
    }
}

/// Поле полосы как число и как оно пишется. `None` — у полосы такого вида этого поля нет.
fn band_value(band: &Band, field: BandField) -> Option<(f64, Unit)> {
    match field {
        BandField::Freq => Some((f64::from(band.freq), Unit::Hertz)),
        BandField::Gain => band
            .kind
            .has_gain()
            .then(|| (f64::from(band.gain_db), Unit::Gain)),
        BandField::Q => band
            .kind
            .has_width()
            .then(|| (f64::from(band.width), Unit::Number)),
        BandField::Enabled => None,
    }
}

struct FxQuery<'a> {
    name: &'a str,
    prop: FxProp,
    param: Option<&'a str>,
    band: Option<&'a BandSel>,
    field: BandField,
    before: Option<&'a str>,
}

fn eval_fx(track_ref: &TrackRef, query: &FxQuery, cond: &Cond, ctx: &Context) -> Verdict {
    let Some(fx) = find_chain(ctx.project, track_ref) else {
        return no_track(track_ref);
    };
    let title = effect_title(query.name);
    let found = find_effect(fx, query.name);
    let reference = ctx
        .reference
        .and_then(|reference| find_chain(reference, track_ref))
        .and_then(|fx| find_effect(fx, query.name));
    let needed = match track_ref {
        TrackRef::Master => format!("на мастере нужен эффект «{title}»"),
        _ => format!("в цепочке дорожки нужен эффект «{title}»"),
    };
    if query.prop == FxProp::Exists {
        let value = match found {
            Some((_, effect)) if effect.enabled => effect.title().to_string(),
            Some((_, effect)) => format!("{} (в обходе)", effect.title()),
            None => "нет".into(),
        };
        let detail = if wants_absent(cond) {
            format!("эффекта «{title}» быть не должно")
        } else {
            needed
        };
        return Verdict::new(holds_flag(found.is_some(), cond), value, detail);
    }
    let Some((place, effect)) = found else {
        return Verdict::new(false, "нет", needed);
    };
    match query.prop {
        FxProp::Exists => unreachable!("разобрано выше"),
        FxProp::Enabled => Verdict::new(
            holds_flag(effect.enabled, cond),
            if effect.enabled {
                "включён"
            } else {
                "в обходе"
            },
            if wants_absent(cond) {
                "должен быть в обходе"
            } else {
                "должен быть включён"
            },
        ),
        FxProp::Position => match query.before {
            Some(before) => {
                let other_title = effect_title(before);
                let detail = format!("{title} раньше, чем {}", other_title.to_lowercase());
                match find_effect(fx, before) {
                    None => Verdict::new(false, format!("{title} — {place}-й, {other_title} нет"), detail),
                    Some((other, _)) => Verdict::new(
                        place < other,
                        format!("{title} {place}-й, {other_title} {other}-й"),
                        detail,
                    ),
                }
            }
            None => judge(
                place as f64,
                cond,
                Unit::Whole,
                reference.map(|(place, _)| place as f64),
            ),
        },
        FxProp::Param => {
            let Some(name) = query.param else {
                return Verdict::new(false, "—", "проверка не назвала параметр");
            };
            let params = effect.kind.params();
            let Some(param) = find_param(&params, name) else {
                return Verdict::new(
                    false,
                    "нет параметра",
                    format!("у эффекта «{title}» нет параметра «{name}»"),
                );
            };
            match &cond.equals {
                Some(Equals::Flag(flag)) => {
                    return Verdict::new(
                        is_on_text(&param.text) == *flag,
                        param.text.clone(),
                        format!(
                            "{} {}",
                            param.name,
                            if *flag {
                                "включён"
                            } else {
                                "выключен"
                            }
                        ),
                    )
                }
                Some(Equals::Text(_)) => {}
                _ if cond.matches.is_some() => {}
                _ => {
                    let reference = reference
                        .map(|(_, effect)| effect.kind.params())
                        .and_then(|params| find_param(&params, name).map(|param| param.value));
                    let verdict = judge(param.value, cond, param_unit(&param.text), reference);
                    return Verdict {
                        value: format!("{}: {}", param.name, param.text),
                        ..verdict
                    };
                }
            }
            // параметр словами: «Режим: вычитание шума по отпечатку»
            Verdict::new(
                holds_text(&param.text, cond),
                format!("{}: {}", param.name, param.text),
                describe_cond(cond, Unit::Number, None),
            )
        }
        FxProp::Band => {
            let Some(sel) = query.band else {
                return Verdict::new(false, "—", "не названа полоса");
            };
            let label = sel.title();
            let bands = bands_of(effect, sel);
            if bands.is_empty() {
                return Verdict::new(
                    query.field == BandField::Enabled && wants_absent(cond),
                    "полосы нет",
                    format!("в эквалайзере нужна полоса {label}"),
                );
            }
            if query.field == BandField::Enabled {
                let on = bands.iter().any(|band| band.enabled);
                let want = !wants_absent(cond);
                let words = |on: bool| {
                    format!(
                        "{label} {}",
                        if on {
                            "включена"
                        } else {
                            "выключена"
                        }
                    )
                };
                return Verdict::new(on == want, words(on), words(want));
            }
            let reference = reference
                .and_then(|(_, effect)| bands_of(effect, sel).first().copied())
                .and_then(|band| band_value(band, query.field))
                .map(|(value, _)| value);
            let target = match (cond.near, cond.min, cond.max) {
                (Some(Near::Reference), _, _) => reference,
                (Some(Near::Value(value)), _, _) => Some(value),
                (None, Some(min), Some(max)) => Some((min + max) / 2.0),
                (None, min, max) => min.or(max),
            };
            // полос одного вида бывает несколько (два выреза на два звона): берётся та, что
            // подходит, а если ни одна — ближайшая к нужному
            let mut best: Option<(Verdict, &Band, f64)> = None;
            for band in &bands {
                let Some((value, unit)) = band_value(band, query.field) else {
                    continue;
                };
                let verdict = judge(value, cond, unit, reference);
                let distance = if verdict.ok == Some(true) {
                    -1.0
                } else {
                    match target {
                        Some(target) if value.is_finite() => (value - target).abs(),
                        _ => f64::INFINITY,
                    }
                };
                if best.as_ref().is_none_or(|(_, _, best)| distance < *best) {
                    best = Some((verdict, band, distance));
                }
            }
            let Some((verdict, band, _)) = best else {
                return Verdict::new(
                    false,
                    "—",
                    format!("у полосы {label} нет поля {}", query.field.name()),
                );
            };
            let off = if band.enabled { "" } else { " (выкл)" };
            let many = if bands.len() > 1 {
                format!(" (полос {label}: {})", bands.len())
            } else {
                String::new()
            };
            Verdict {
                value: format!("{label}{off}: {}{many}", verdict.value),
                ..verdict
            }
        }
    }
}

/// Путь для сравнения: косая черта в одну сторону, без хвостовой, без различия букв.
fn comparable(path: &str) -> String {
    path.replace('\\', "/").trim_end_matches('/').to_lowercase()
}

/// Имена записей для ответа ученику: две первые и многоточие, если их больше.
fn some_names(paths: &[&str]) -> String {
    let names: Vec<&str> = paths.iter().take(2).map(|path| file_name(path)).collect();
    let more = if paths.len() > 2 { "…" } else { "" };
    format!("{}{more}", names.join(", "))
}

fn eval_project(prop: ProjectProp, cond: &Cond, ctx: &Context) -> Verdict {
    let project = ctx.project;
    let file = ctx.file.map(|path| path.to_string_lossy().into_owned());
    match prop {
        ProjectProp::Srate => judge(
            f64::from(project.sample_rate),
            cond,
            Unit::Hertz,
            ctx.reference.map(|reference| f64::from(reference.sample_rate)),
        ),
        ProjectProp::Saved => {
            let value = match (&file, ctx.dirty) {
                (None, _) => "проект не сохранён ни разу",
                (Some(_), true) => "есть несохранённые изменения",
                (Some(_), false) => "сохранён",
            };
            Verdict::new(
                holds_flag(file.is_some() && !ctx.dirty, cond),
                value,
                "проект сохранён (Ctrl+S)",
            )
        }
        ProjectProp::File => match &file {
            Some(path) => Verdict::new(
                holds_text(file_name(path), cond),
                file_name(path),
                describe_cond(cond, Unit::Number, None),
            ),
            None => Verdict::new(false, "без имени", describe_cond(cond, Unit::Number, None)),
        },
        ProjectProp::Folder => {
            let folder = file.as_deref().map(folder_of).unwrap_or_default();
            let student = cond.equals == Some(Equals::Text("student".into()));
            let work_dir = ctx.work_dir.map(|path| path.to_string_lossy().into_owned());
            let ok = if folder.is_empty() {
                false
            } else if student {
                // папка урока или её подпапка первого уровня: проект можно сохранить в свою подпапку
                work_dir.as_deref().is_some_and(|want| {
                    comparable(folder) == comparable(want)
                        || comparable(folder_of(folder)) == comparable(want)
                })
            } else if let Some(Equals::Text(want)) = &cond.equals {
                comparable(folder) == comparable(want)
                    && holds_text(
                        folder,
                        &Cond {
                            equals: None,
                            ..cond.clone()
                        },
                    )
            } else {
                holds_text(folder, cond)
            };
            let detail = if student {
                let place = work_dir.map(|dir| format!(": {dir}")).unwrap_or_default();
                let how = if !folder.is_empty() && !ok {
                    ". Файл → Сохранить проект как… и выбрать её"
                } else {
                    ""
                };
                format!("нужна папка урока{place}{how}")
            } else {
                describe_cond(cond, Unit::Number, None)
            };
            Verdict::new(
                ok,
                if folder.is_empty() {
                    "без имени"
                } else {
                    folder
                },
                detail,
            )
        }
        ProjectProp::MediaInside => {
            // записи всех элементов лежат в папке проекта: один проект — одна папка
            let folder = file
                .as_deref()
                .map(|path| format!("{}/", comparable(folder_of(path))));
            let mut paths: Vec<&str> = project
                .tracks
                .iter()
                .flat_map(|track| track.items.iter())
                .filter_map(|item| project.source(item.source))
                .map(|source| source.path.as_str())
                .collect();
            paths.sort_unstable();
            paths.dedup();
            let (inside, outside): (Vec<&str>, Vec<&str>) = paths.iter().partition(|path| {
                folder
                    .as_deref()
                    .is_some_and(|folder| comparable(path).starts_with(folder))
            });
            let ok = file.is_some() && !paths.is_empty() && outside.is_empty();
            let value = if file.is_none() {
                "проект не сохранён".to_string()
            } else if paths.is_empty() {
                "элементов нет".to_string()
            } else if ok {
                format!("в папке проекта: {}", some_names(&inside))
            } else {
                format!("вне папки проекта: {}", some_names(&outside))
            };
            Verdict::new(
                holds_flag(ok, cond),
                value,
                "записи элементов лежат в папке проекта: Файл → Собрать записи в папку проекта",
            )
        }
        ProjectProp::Length => judge(
            project.end().as_secs_f64(),
            cond,
            Unit::Duration,
            ctx.reference.map(|reference| reference.end().as_secs_f64()),
        ),
        ProjectProp::Tracks => judge(
            project.tracks.len() as f64,
            cond,
            Unit::Whole,
            ctx.reference.map(|reference| reference.tracks.len() as f64),
        ),
        ProjectProp::Cursor => judge(ctx.cursor, cond, Unit::Position, None),
        ProjectProp::TimeSel => {
            // проверяется длина выделения; когда его нет, длина нулевая
            let selected = ctx.time_sel.filter(|(from, to)| to > from);
            let (from, to) = selected.unwrap_or_default();
            Verdict {
                value: match selected {
                    Some(_) => format!(
                        "{}–{} ({})",
                        Unit::Position.show(from),
                        Unit::Position.show(to),
                        Unit::Duration.show(to - from)
                    ),
                    None => "нет выделения".into(),
                },
                ..judge(to - from, cond, Unit::Duration, None)
            }
        }
        _ => Verdict::new(
            false,
            "—",
            format!("свойства {} у проекта в Studio нет", prop.name()),
        ),
    }
}

fn eval_action(names: &[String], used: bool, ctx: &Context) -> Verdict {
    let wanted: Vec<String> = names.iter().map(|name| name.to_lowercase()).collect();
    let hit = ctx.actions.iter().find(|action| {
        let (code, label) = (action.code.to_lowercase(), action.label.to_lowercase());
        wanted
            .iter()
            .any(|name| code.contains(name) || label.contains(name))
    });
    let first = names.first().map(String::as_str).unwrap_or_default();
    Verdict::new(
        hit.is_some() == used,
        match hit {
            Some(action) => format!("было: «{}»", action.label),
            None => "не замечено".into(),
        },
        if used {
            format!("ожидается действие «{first}»")
        } else {
            format!("действие «{first}» не используем")
        },
    )
}

fn eval_seen(what: SeenWhat, track_ref: Option<&TrackRef>, ctx: &Context) -> Verdict {
    // у мастера в редакторе есть кнопка M и громкость, а кнопки S и панорамы нет
    let per_track = |make: fn(TrackId) -> Seen, master: Option<Seen>| -> Result<Seen, Verdict> {
        let Some(track_ref) = track_ref else {
            return Err(Verdict::new(false, "—", "в проверке не названа дорожка"));
        };
        if *track_ref == TrackRef::Master {
            return master.ok_or_else(|| Verdict::new(false, "—", "у мастера в Studio этого нет"));
        }
        match find_track(ctx.project, track_ref) {
            Some((_, track)) => Ok(make(track.id)),
            None => Err(no_track(track_ref)),
        }
    };
    let (key, text) = match what {
        SeenWhat::Playing => (Ok(Seen::Playing), "воспроизведение включали"),
        SeenWhat::CursorMoved => (Ok(Seen::CursorMoved), "курсор двигали"),
        SeenWhat::TimeSel => (Ok(Seen::TimeSel), "выделение времени было"),
        SeenWhat::Repeat => (Ok(Seen::Repeat), "повтор включали"),
        SeenWhat::Mute => (per_track(Seen::Mute, Some(Seen::MasterMute)), "кнопка M горела"),
        SeenWhat::Solo => (per_track(Seen::Solo, None), "кнопка S горела"),
        SeenWhat::Pan => (per_track(Seen::Pan, None), "панораму сдвигали"),
        SeenWhat::Vol => (per_track(Seen::Vol, Some(Seen::MasterVol)), "громкость меняли"),
        _ => return Verdict::new(false, "—", format!("Studio не следит за {}", what.name())),
    };
    let key = match key {
        Ok(key) => key,
        Err(verdict) => return verdict,
    };
    let ok = ctx.seen.contains(&key);
    let place = match (key, track_ref) {
        (Seen::Playing | Seen::CursorMoved | Seen::TimeSel | Seen::Repeat, _) | (_, None) => String::new(),
        (_, Some(track_ref)) => format!(" ({})", track_label(track_ref)),
    };
    Verdict::new(
        ok,
        if ok { "да" } else { "пока нет" },
        format!("{text}{place}: хотя бы раз за этот шаг"),
    )
}

// ---------------------------------------------------------------- готовый файл

const NO_RENDER: &str = "нажми «Проверить»: Studio соберёт готовый файл и измерит его";

fn eval_render(ctx: &Context) -> Verdict {
    let Some(render) = ctx.render else {
        return Verdict::new(None, "готового файла ещё нет", NO_RENDER);
    };
    if render.exists {
        let name = render
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        Verdict::new(true, name.unwrap_or_default(), "готовый файл лежит в папке урока")
    } else {
        let why = render
            .error
            .as_deref()
            .map(|e| format!(": {e}"))
            .unwrap_or_default();
        Verdict::new(
            false,
            "файл не появился",
            format!("готовый файл не получился{why} · ждали {}", render.path.display()),
        )
    }
}

fn result_unit(prop: ResultProp) -> Unit {
    match prop {
        ResultProp::Lufs | ResultProp::LufsShortTermMax | ResultProp::LufsMomentaryMax => Unit::Level("LUFS"),
        ResultProp::TruePeak => Unit::Level("dBTP"),
        ResultProp::Peak | ResultProp::NoiseFloor | ResultProp::ChannelMin | ResultProp::Hum => {
            Unit::Level("дБFS")
        }
        ResultProp::LeadingSilence | ResultProp::TrailingSilence | ResultProp::Duration => Unit::Duration,
        ResultProp::Lra => Unit::Lu,
        ResultProp::Srate => Unit::Hertz,
        ResultProp::RmsSpread | ResultProp::ChannelDiff => Unit::Spread,
        ResultProp::DcOffset => Unit::Share,
        ResultProp::Correlation => Unit::Correlation,
        ResultProp::SpeechBand => Unit::Gain,
        ResultProp::Ring => Unit::Ring,
        ResultProp::Clips
        | ResultProp::ClippedSamples
        | ResultProp::Channels
        | ResultProp::Bits
        | ResultProp::Clicks
        | ResultProp::Rings => Unit::Whole,
    }
}

/// Значение измерения по имени из урока. `NaN` — такого измерения нет.
pub fn result_value(prop: ResultProp, measure: &Measure, bits: Option<u16>) -> f64 {
    let lowest = |values: &[f64]| values.iter().copied().fold(f64::INFINITY, f64::min);
    let highest = |values: &[f64]| values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    match prop {
        ResultProp::Lufs => measure.lufs_integrated,
        ResultProp::TruePeak => measure.true_peak_db,
        ResultProp::Peak => measure.sample_peak_db,
        ResultProp::Clips => measure.clip_runs as f64,
        ResultProp::ClippedSamples => measure.clipped_samples as f64,
        ResultProp::LeadingSilence => measure.leading_silence,
        ResultProp::TrailingSilence => measure.trailing_silence,
        ResultProp::Duration => measure.duration(),
        ResultProp::NoiseFloor => measure.noise_floor_db,
        ResultProp::Lra => measure.loudness_range,
        ResultProp::LufsShortTermMax => measure.lufs_short_term_max,
        ResultProp::LufsMomentaryMax => measure.lufs_momentary_max,
        ResultProp::Srate => f64::from(measure.sample_rate),
        ResultProp::Channels => f64::from(measure.channels),
        ResultProp::Bits => bits.map_or(f64::NAN, f64::from),
        ResultProp::RmsSpread => measure.rms_spread(),
        ResultProp::DcOffset => measure.dc_offset.iter().map(|dc| dc.abs()).fold(0.0, f64::max),
        ResultProp::Clicks => measure.clicks as f64,
        ResultProp::ChannelDiff if measure.channel_rms_db.len() > 1 => {
            let (low, high) = (lowest(&measure.channel_rms_db), highest(&measure.channel_rms_db));
            // оба канала молчат: разницы нет
            if low == high {
                0.0
            } else {
                high - low
            }
        }
        ResultProp::ChannelDiff => 0.0,
        ResultProp::Correlation => measure.correlation,
        ResultProp::ChannelMin if measure.channel_rms_db.is_empty() => f64::NAN,
        ResultProp::ChannelMin => lowest(&measure.channel_rms_db),
        ResultProp::SpeechBand => measure.speech_band_db,
        ResultProp::Hum => measure.hum_db,
        ResultProp::Ring => measure.ring_db,
        ResultProp::Rings => measure.ring_count as f64,
    }
}

fn eval_result(prop: ResultProp, cond: &Cond, ctx: &Context) -> Verdict {
    let Some(render) = ctx.render else {
        return Verdict::new(None, "готового файла ещё нет", NO_RENDER);
    };
    if !render.exists {
        return Verdict::new(
            false,
            "файл не появился",
            "готовый файл не получился: подробности в строке про готовый файл",
        );
    }
    let Some(measure) = &render.measure else {
        let why = render
            .error
            .as_deref()
            .map(|e| format!(": {e}"))
            .unwrap_or_default();
        return Verdict::new(None, "—", format!("готовый файл не удалось измерить{why}"));
    };
    let unit = result_unit(prop);
    let v = result_value(prop, measure, render.bits);
    if !v.is_finite() && v != f64::NEG_INFINITY {
        return Verdict::new(None, "—", "это измерение недоступно");
    }
    let Some(versus) = cond.vs else {
        let reference = ctx
            .reference_measure
            .map(|measure| result_value(prop, measure, None));
        let mut verdict = judge(v, cond, unit, reference);
        // щелчки — ещё и где: «2 (на 0:12,3, 1:05,8)»
        if prop == ResultProp::Clicks && !measure.click_times.is_empty() {
            let times: Vec<String> = measure
                .click_times
                .iter()
                .take(4)
                .map(|t| fmt::position(*t))
                .collect();
            let more = match measure.click_times.len() {
                n if n > 4 => format!(" и ещё {}", n - 4),
                _ => String::new(),
            };
            verdict.value = format!("{} (на {}{more})", verdict.value, times.join(", "));
        }
        return verdict;
    };

    // разница с записью урока или с решением преподавателя: «−12,3 дБ к записи (−58,1 → −70,4)»
    let (other, with, to, of, inside) = match versus {
        Versus::Material => (ctx.material_measure, "записью", "записи", "записи", "записи"),
        Versus::Reference => (
            ctx.reference_measure,
            "решением преподавателя",
            "решению преподавателя",
            "решения преподавателя",
            "решении преподавателя",
        ),
    };
    let Some(other) = other else {
        let why = match versus {
            Versus::Material => "запись урока ещё не измерена: это делается в начале урока",
            Versus::Reference => NO_REFERENCE,
        };
        return Verdict::new(None, unit.show(v), why);
    };
    let other = result_value(prop, other, None);
    if !other.is_finite() && other != f64::NEG_INFINITY {
        return Verdict::new(None, unit.show(v), format!("у {of} этого измерения нет"));
    }
    // у записи этого не было (минус бесконечность): в готовом файле тоже нет — хорошо, появилось — плохо
    if other == f64::NEG_INFINITY {
        return if v == f64::NEG_INFINITY {
            Verdict::new(
                true,
                format!("{}, как и в {inside}", unit.show(v)),
                format!("в {inside} этого нет, в готовом файле тоже"),
            )
        } else {
            Verdict::new(
                false,
                format!("{}, а в {inside} не было", unit.show(v)),
                "появилось то, чего в исходнике не было",
            )
        };
    }
    let delta = v - other;
    let plain = cond.without_versus();
    let mut verdict = judge(delta, &plain, unit.delta(), None);
    verdict.detail = format!("разница с {with}: {}", describe_cond(&plain, unit.delta(), None));
    verdict.value = if v == f64::NEG_INFINITY {
        format!("{} (в {inside} было {})", unit.show(v), unit.show(other))
    } else {
        format!(
            "{} к {to} ({} → {})",
            unit.delta().show(delta),
            unit.show(other),
            unit.show(v)
        )
    };
    verdict
}

fn eval_relative(
    a: &(TrackRef, RelativeProp),
    b: &(TrackRef, RelativeProp),
    cond: &Cond,
    ctx: &Context,
) -> Verdict {
    let value = |track: &Track, prop: RelativeProp| match prop {
        RelativeProp::Vol => f64::from(track.gain_db),
        RelativeProp::Pan => f64::from(track.pan) * 100.0,
    };
    let difference = |project: &Project| -> Result<f64, &TrackRef> {
        let (_, first) = find_track(project, &a.0).ok_or(&a.0)?;
        let (_, second) = find_track(project, &b.0).ok_or(&b.0)?;
        Ok(value(first, a.1) - value(second, b.1))
    };
    let diff = match difference(ctx.project) {
        Ok(diff) => diff,
        Err(missing) => return no_track(missing),
    };
    let reference = ctx.reference.and_then(|reference| difference(reference).ok());
    let unit = if a.1 == RelativeProp::Vol {
        Unit::Gain
    } else {
        Unit::Percent
    };
    let mut verdict = judge(diff, cond, unit, reference);
    verdict.value = format!("разница {}", verdict.value);
    verdict
}

// ---------------------------------------------------------------- запись: что звучит, что вырезано

/// Кусок записи, который звучит на дорожке: от и до в секундах записи.
struct Piece {
    from: f64,
    to: f64,
    file: String,
    /// Длина всей записи.
    source_len: f64,
    /// Номер элемента на дорожке, с нуля.
    index: usize,
}

fn pieces(project: &Project, track: &Track, file: Option<&str>) -> Vec<Piece> {
    let wanted = file.map(|file| file_name(file).to_lowercase());
    sorted_items(track)
        .into_iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let source = project.source(item.source)?;
            let name = file_name(&source.path).to_lowercase();
            if wanted.as_ref().is_some_and(|wanted| *wanted != name) {
                return None;
            }
            Some(Piece {
                from: item.offset.as_secs_f64(),
                to: item.source_end().as_secs_f64(),
                file: name,
                source_len: source.duration().as_secs_f64(),
                index,
            })
        })
        .collect()
}

/// Объединить пересекающиеся отрезки.
fn merged(mut list: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    list.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut out: Vec<(f64, f64)> = Vec::new();
    for (from, to) in list {
        match out.last_mut() {
            Some(last) if from <= last.1 + 1e-6 => last.1 = last.1.max(to),
            _ => out.push((from, to)),
        }
    }
    out
}

/// Сколько секунд отрезка покрыто списком.
fn covered(cover: &[(f64, f64)], from: f64, to: f64) -> f64 {
    cover
        .iter()
        .map(|iv| (to.min(iv.1) - from.max(iv.0)).max(0.0))
        .sum()
}

fn interval_text(iv: &(f64, f64)) -> String {
    format!("{}–{}", fmt::position(iv.0), fmt::position(iv.1))
}

fn first_three(list: &[((f64, f64), f64)]) -> String {
    let shown: Vec<String> = list
        .iter()
        .take(3)
        .map(|(iv, amount)| format!("{} из {}", fmt::seconds(*amount), interval_text(iv)))
        .collect();
    let more = if list.len() > 3 {
        format!(" и ещё {}", list.len() - 3)
    } else {
        String::new()
    };
    format!("{}{more}", shown.join(", "))
}

fn eval_source(
    track_ref: &TrackRef,
    prop: SourceProp,
    intervals: Option<&[(f64, f64)]>,
    file: Option<&str>,
    cond: &Cond,
    ctx: &Context,
) -> Verdict {
    let Some((_, track)) = find_track(ctx.project, track_ref) else {
        return no_track(track_ref);
    };
    let pieces_here = pieces(ctx.project, track, file);
    if pieces_here.is_empty() {
        let detail = match file {
            Some(file) => format!("нужны элементы из файла {file}"),
            None => "нужны элементы с записью".into(),
        };
        return Verdict::new(false, "на дорожке нет элементов с записью", detail);
    }
    if prop == SourceProp::Order {
        // порядок записи: куски одного файла вдоль ленты идут с нарастающим началом в записи
        let need = "куски в том же порядке, что в записи";
        for pair in pieces_here.windows(2) {
            let (p, q) = (&pair[0], &pair[1]);
            if p.file == q.file && q.from < p.from - 1e-6 {
                let value = format!(
                    "элемент {} стоит после элемента {}, а в записи он раньше ({} против {})",
                    q.index + 1,
                    p.index + 1,
                    fmt::position(q.from),
                    fmt::position(p.from)
                );
                return Verdict::new(false, value, need);
            }
        }
        let value = match pieces_here.len() {
            1 => "один кусок".to_string(),
            n => format!("кусков в порядке записи: {n}"),
        };
        return Verdict::new(true, value, need);
    }
    let cover = merged(pieces_here.iter().map(|p| (p.from, p.to)).collect());
    let targets: Vec<(f64, f64)> = match intervals {
        Some(list) => merged(list.to_vec()),
        None => {
            let Some(reference) = ctx.reference else {
                return Verdict::new(None, "—", NO_REFERENCE);
            };
            let reference_pieces = find_track(reference, track_ref)
                .map(|(_, track)| pieces(reference, track, file))
                .unwrap_or_default();
            if reference_pieces.is_empty() {
                let detail = format!(
                    "в решении преподавателя {} нет элементов с записью",
                    on_track(track_ref)
                );
                return Verdict::new(None, "—", detail);
            }
            let reference_cover = merged(reference_pieces.iter().map(|p| (p.from, p.to)).collect());
            if prop == SourceProp::Kept {
                reference_cover
            } else {
                // вырезанное = запись минус то, что оставил преподаватель
                let source_len = pieces_here
                    .iter()
                    .chain(&reference_pieces)
                    .map(|p| p.source_len)
                    .fold(0.0, f64::max);
                let ends = cover.iter().chain(&reference_cover);
                let low = if source_len > 0.0 {
                    0.0
                } else {
                    ends.clone().map(|iv| iv.0).fold(f64::INFINITY, f64::min)
                };
                let high = if source_len > 0.0 {
                    source_len
                } else {
                    ends.map(|iv| iv.1).fold(0.0, f64::max)
                };
                let mut cut = Vec::new();
                let mut at = low;
                for iv in &reference_cover {
                    if iv.0 > at + 0.01 {
                        cut.push((at, iv.0));
                    }
                    at = at.max(iv.1);
                }
                if high > at + 0.01 {
                    cut.push((at, high));
                }
                cut
            }
        }
    };
    let listed: Vec<String> = targets.iter().map(interval_text).collect();
    if prop == SourceProp::Removed {
        let tolerance = cond.tolerance.unwrap_or(0.3);
        let need = format!(
            "вырезать (время в записи): {}; может остаться до {} каждого",
            if listed.is_empty() {
                "нечего".into()
            } else {
                listed.join(", ")
            },
            fmt::seconds(tolerance)
        );
        if targets.is_empty() {
            return Verdict::new(true, "в решении преподавателя ничего не вырезано", need);
        }
        let left: Vec<((f64, f64), f64)> = targets
            .iter()
            .map(|iv| (*iv, covered(&cover, iv.0, iv.1)))
            .filter(|(_, left)| *left > tolerance + 1e-6)
            .collect();
        let value = if left.is_empty() {
            format!("вырезано отрезков: {}", targets.len())
        } else {
            format!("осталось: {}", first_three(&left))
        };
        return Verdict::new(left.is_empty(), value, need);
    }
    // оставленное: внутри каждого куска решения преподавателя (без запаса по краям) всё должно звучать
    let tolerance = cond.tolerance.unwrap_or(0.5);
    let missing: Vec<((f64, f64), f64)> = targets
        .iter()
        .map(|iv| {
            let (from, to) = (iv.0 + tolerance, iv.1 - tolerance);
            let miss = if to > from {
                to - from - covered(&cover, from, to)
            } else {
                0.0
            };
            (*iv, miss)
        })
        .filter(|(_, miss)| *miss > 0.05)
        .collect();
    let need = format!(
        "оставить (время в записи): {}; запас по краям {}",
        listed.join(", "),
        fmt::seconds(tolerance)
    );
    let value = if missing.is_empty() {
        format!("всё на месте, кусков: {}", targets.len())
    } else {
        format!("не хватает: {}", first_three(&missing))
    };
    Verdict::new(missing.is_empty(), value, need)
}

// ---------------------------------------------------------------- вход

/// Вердикт одной проверки.
pub fn evaluate(check: &Check, ctx: &Context) -> Verdict {
    if let Some(why) = check.unsupported() {
        return Verdict::new(None, "—", format!("Studio пока не проверяет: {why}"));
    }
    let cond = &check.cond;
    match &check.kind {
        CheckKind::Item { track, item, prop } => eval_item(track, *item, *prop, cond, ctx),
        CheckKind::Gap { track, overlap } => eval_gap(track, *overlap, cond, ctx),
        CheckKind::Envelope {
            track,
            prop,
            from,
            to,
            ..
        } => eval_envelope(track, *prop, (*from, *to), cond, ctx),
        CheckKind::Marker { region, name, prop } => eval_marker(*region, name.as_deref(), *prop, cond, ctx),
        CheckKind::Track { track, prop, .. } => eval_track(track.as_ref(), *prop, cond, ctx),
        CheckKind::Project { prop } => eval_project(*prop, cond, ctx),
        CheckKind::Action { names, used } => eval_action(names, *used, ctx),
        CheckKind::Seen { what, track } => eval_seen(*what, track.as_ref(), ctx),
        CheckKind::Render {
            prop: RenderProp::Exists,
        } => eval_render(ctx),
        CheckKind::Result { prop } => eval_result(*prop, cond, ctx),
        CheckKind::Relative { a, b } => eval_relative(a, b, cond, ctx),
        CheckKind::Source {
            track,
            prop,
            intervals,
            file,
        } => eval_source(track, *prop, intervals.as_deref(), file.as_deref(), cond, ctx),
        CheckKind::Fx {
            track,
            name,
            prop,
            param,
            band,
            field,
            before,
        } => eval_fx(
            track,
            &FxQuery {
                name,
                prop: *prop,
                param: param.as_deref(),
                band: band.as_ref(),
                field: *field,
                before: before.as_deref(),
            },
            cond,
            ctx,
        ),
        // настройки готового файла названы непосчитанными выше
        CheckKind::Render { .. } => Verdict::new(None, "—", "Studio пока не проверяет это"),
    }
}

/// На что смотрит проверка, словами для экрана и отчёта: «дорожка 1, первый элемент», «проект».
pub fn describe_target(check: &Check) -> String {
    match &check.kind {
        CheckKind::Item { track, item, prop } => {
            let which = match (prop, item) {
                (ItemProp::Count, _) => String::new(),
                (_, ItemSel::All) => ", элементы".into(),
                (_, ItemSel::First) => ", первый элемент".into(),
                (_, ItemSel::Last) => ", последний элемент".into(),
                (_, ItemSel::Nth(n)) => format!(", элемент {n}"),
            };
            format!("{}{which}", track_label(track))
        }
        CheckKind::Gap {
            track,
            overlap: false,
        } => format!("{}, стыки", track_label(track)),
        CheckKind::Gap { track, overlap: true } => format!("{}, перекрытия", track_label(track)),
        CheckKind::Fx { track, name, .. } => format!("{} {}", effect_title(name), on_track(track)),
        CheckKind::Envelope { track, name, .. } => format!("огибающая {name}, {}", track_label(track)),
        CheckKind::Marker { region, name, .. } => match (region, name) {
            (false, Some(name)) => format!("маркер «{name}»"),
            (false, None) => "маркеры".into(),
            (true, Some(name)) => format!("регион «{name}»"),
            (true, None) => "регионы".into(),
        },
        CheckKind::Track { track, prop, .. } => match track {
            Some(track) if *prop != TrackProp::Count => track_label(track),
            _ => "дорожки проекта".into(),
        },
        CheckKind::Project { .. } => "проект".into(),
        CheckKind::Action { .. } => "действия за шаг".into(),
        CheckKind::Seen { track, .. } => match track {
            Some(track) => format!("{}, что делали", track_label(track)),
            None => "что делали".into(),
        },
        CheckKind::Render { prop } => match prop {
            RenderProp::Exists => "готовый файл".into(),
            _ => "настройки готового файла".into(),
        },
        CheckKind::Result { .. } => "готовый файл (измерение)".into(),
        CheckKind::Relative { a, b } => format!("{} − {}", track_label(&a.0), track_label(&b.0)),
        CheckKind::Source { track, prop, .. } => {
            let what = match prop {
                SourceProp::Order => "порядок кусков",
                SourceProp::Kept => "что оставлено",
                SourceProp::Removed => "что вырезано",
            };
            format!("запись {}, {what}", on_track(track))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_held_against_a_condition() {
        let cond = |text: &str| {
            let mut cond = Cond::default();
            for part in text.split_whitespace() {
                let (key, value) = part.split_once('=').unwrap();
                match key {
                    "min" => cond.min = value.parse().ok(),
                    "max" => cond.max = value.parse().ok(),
                    "equals" => cond.equals = Some(Equals::Number(value.parse().unwrap())),
                    "near" if value == "ref" => cond.near = Some(Near::Reference),
                    "near" => cond.near = Some(Near::Value(value.parse().unwrap())),
                    "tolerance" => cond.tolerance = value.parse().ok(),
                    other => panic!("{other}"),
                }
            }
            cond
        };
        assert_eq!(holds_number(0.5, &cond("min=0.05 max=1"), None), Some(true));
        assert_eq!(holds_number(0.049, &cond("min=0.05 max=1"), None), Some(false));
        assert_eq!(holds_number(1.001, &cond("min=0.05 max=1"), None), Some(false));
        // край входит, и ошибка округления его не выталкивает
        assert_eq!(holds_number(0.1 + 0.2, &cond("max=0.3"), None), Some(true));
        assert_eq!(holds_number(0.05, &cond("min=0.05"), None), Some(true));
        assert_eq!(holds_number(2.0, &cond("equals=2"), None), Some(true));
        assert_eq!(holds_number(2.00001, &cond("equals=2"), None), Some(false));
        assert_eq!(
            holds_number(7.4, &cond("near=7.2 tolerance=0.25"), None),
            Some(true)
        );
        assert_eq!(
            holds_number(7.46, &cond("near=7.2 tolerance=0.25"), None),
            Some(false)
        );
        assert_eq!(
            holds_number(7.45, &cond("near=7.2 tolerance=0.25"), None),
            Some(true)
        );
        // рядом с решением преподавателя: без решения сказать нельзя
        assert_eq!(
            holds_number(7.4, &cond("near=ref tolerance=0.25"), Some(7.2)),
            Some(true)
        );
        assert_eq!(
            holds_number(7.5, &cond("near=ref tolerance=0.25"), Some(7.2)),
            Some(false)
        );
        assert_eq!(holds_number(7.4, &cond("near=ref tolerance=0.25"), None), None);
        assert_eq!(
            holds_number(7.4, &cond("near=ref tolerance=0.25"), Some(f64::NAN)),
            None
        );
        // тишина: минус бесконечность меньше любого потолка
        assert_eq!(
            holds_number(f64::NEG_INFINITY, &cond("max=-60"), None),
            Some(true)
        );
        assert_eq!(
            holds_number(f64::NEG_INFINITY, &cond("min=-60"), None),
            Some(false)
        );
        assert_eq!(
            holds_number(f64::NEG_INFINITY, &cond("near=-16 tolerance=1"), None),
            Some(false)
        );

        // число сравнили со словом или с флажком
        let text = |text: &str| Cond {
            equals: Some(Equals::Text(text.into())),
            ..Cond::default()
        };
        assert_eq!(holds_number(1.5, &text("1,5"), None), Some(true));
        assert_eq!(holds_number(1.5, &text("полтора"), None), Some(false));
        let flag = |flag: bool| Cond {
            equals: Some(Equals::Flag(flag)),
            ..Cond::default()
        };
        assert_eq!(holds_number(0.0, &flag(false), None), Some(true));
        assert_eq!(holds_number(3.0, &flag(false), None), Some(false));
    }

    #[test]
    fn conditions_are_put_into_words() {
        let range = Cond {
            min: Some(0.05),
            max: Some(1.0),
            ..Cond::default()
        };
        assert_eq!(describe_cond(&range, Unit::Duration, None), "от 50 мс до 1,00 с");
        let near = Cond {
            near: Some(Near::Reference),
            tolerance: Some(0.3),
            ..Cond::default()
        };
        assert_eq!(
            describe_cond(&near, Unit::Position, Some(7.2)),
            "±300 мс от решения преподавателя (0:07,2)"
        );
        assert_eq!(
            describe_cond(&near, Unit::Position, None),
            "±300 мс от решения преподавателя"
        );
        let loud = Cond {
            near: Some(Near::Value(-16.0)),
            tolerance: Some(1.0),
            ..Cond::default()
        };
        assert_eq!(
            describe_cond(&loud, Unit::Level("LUFS"), None),
            "±1,0 LU от −16,0 LUFS"
        );
        let peak = Cond {
            max: Some(-1.0),
            ..Cond::default()
        };
        assert_eq!(
            describe_cond(&peak, Unit::Level("dBTP"), None),
            "не больше −1,0 dBTP"
        );
        let flag = Cond {
            equals: Some(Equals::Flag(false)),
            ..Cond::default()
        };
        assert_eq!(describe_cond(&flag, Unit::Number, None), "= нет");
        let name = Cond {
            equals: Some(Equals::Text("начало".into())),
            matches: Some(r"^проповедь.*\.mixproj$".into()),
            min: Some(2.0),
            ..Cond::default()
        };
        assert_eq!(
            describe_cond(&name, Unit::Whole, None),
            "= «начало», по образцу «проповедь….mixproj», не меньше 2"
        );
        assert_eq!(describe_cond(&Cond::default(), Unit::Whole, None), "");
        // сложный образец остаётся как есть
        assert_eq!(human_regex(r"^\d{2}-(a|b)$"), r"^\d{2}-(a|b)$");
        assert_eq!(human_regex(r"raw\.wav$"), "raw.wav");
    }

    #[test]
    fn values_are_written_in_their_units() {
        assert_eq!(Unit::Position.show(67.25), "1:07,3");
        assert_eq!(Unit::Duration.show(0.012), "12 мс");
        assert_eq!(Unit::Level("LUFS").show(-16.23), "−16,2 LUFS");
        assert_eq!(Unit::Level("дБFS").show(f64::NEG_INFINITY), "−∞");
        assert_eq!(Unit::Gain.show(1.5), "+1,5 дБ");
        assert_eq!(Unit::Spread.show(3.24), "3,2 дБ");
        assert_eq!(Unit::SignedLu.show(-0.8), "−0,8 LU");
        assert_eq!(Unit::Lu.show(7.31), "7,3 LU");
        assert_eq!(Unit::SignedWhole.show(2.0), "+2");
        assert_eq!(Unit::SignedWhole.show(-1.0), "−1");
        assert_eq!(Unit::SignedWhole.show(0.0), "0");
        assert_eq!(Unit::Percent.show(-30.0), "−30%");
        assert_eq!(Unit::Share.show(0.0012), "0,12%");
        assert_eq!(Unit::Correlation.show(0.984), "0,98");
        assert_eq!(Unit::Hertz.show(48_000.0), "48 кГц");
        assert_eq!(Unit::Level("dBTP").span(0.5), "0,5 дБ");
        assert_eq!(Unit::Percent.span(10.0), "10%");
        assert_eq!(Unit::Level("LUFS").delta(), Unit::SignedLu);
        assert_eq!(Unit::Level("дБFS").delta(), Unit::Gain);
        assert_eq!(Unit::Whole.delta(), Unit::SignedWhole);
        assert_eq!(Unit::Duration.delta(), Unit::Duration);
    }

    #[test]
    fn intervals_merge_and_cover() {
        let cover = merged(vec![(5.0, 8.0), (0.0, 2.0), (1.5, 3.0), (8.0, 9.0)]);
        assert_eq!(cover, [(0.0, 3.0), (5.0, 9.0)]);
        assert_eq!(covered(&cover, 2.0, 6.0), 2.0);
        assert_eq!(covered(&cover, 3.0, 5.0), 0.0);
        assert_eq!(covered(&cover, -1.0, 20.0), 7.0);
        assert_eq!(file_name(r"C:\Курс\Запись\talk.wav"), "talk.wav");
        assert_eq!(file_name("/home/course/talk.wav"), "talk.wav");
        assert_eq!(folder_of(r"C:\Курс\Запись\talk.wav"), r"C:\Курс\Запись");
        assert_eq!(folder_of("talk.wav"), "");
    }
}
