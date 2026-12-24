//! Решение преподавателя на ленте ученика.
//!
//! Когда ученик просит показать решение, редактор рисует поверх его ленты «призрак»: где у
//! преподавателя края элементов, какие у них фейды и где его маркеры. Элемент преподавателя
//! ставится через запись: туда, где этот же кусок записи звучит у ученика сейчас. Пока ученик
//! не резал, призрак показывает, где резать; когда резал, видно, насколько его разрез не совпал
//! с разрезом преподавателя. Маркеры стоят на своих местах на ленте: преподаватель ставит их до
//! обрезки, там же, где их ищет ученик, и проверки сравнивают их по месту на ленте.
//!
//! Огибающая громкости преподавателя рисуется на полосе огибающей той дорожки ученика, которая
//! досталась его дорожке, на своих местах на ленте: точки огибающей стоят во времени дорожки, а
//! не записи.
//!
//! Здесь только расчёт: окно рисует то, что отсюда вышло.

use crate::checks::{file_name, same_text};
use crate::fmt;
use mixpilot_editor_core::{Effect, EnvPoint, Fade, Item, Project, Time, Track};
use std::cmp::Reverse;
use std::collections::BTreeSet;

/// Элемент преподавателя на дорожке ученика.
#[derive(Debug, Clone, PartialEq)]
pub struct GhostItem {
    /// Дорожка ученика, на которой он нарисован, по порядку с нуля.
    pub track: usize,
    pub pos: Time,
    pub len: Time,
    pub fade_in: Fade,
    pub fade_out: Fade,
    /// Поставлен через запись. Иначе этого куска записи на дорожке ученика нет, и элемент
    /// стоит там же, где в проекте преподавателя.
    pub mapped: bool,
}

impl GhostItem {
    pub fn end(&self) -> Time {
        self.pos + self.len
    }
}

/// Маркер или регион преподавателя.
#[derive(Debug, Clone, PartialEq)]
pub struct GhostMarker {
    pub name: String,
    pub pos: Time,
    pub end: Option<Time>,
}

/// Огибающая громкости преподавателя на дорожке ученика.
#[derive(Debug, Clone, PartialEq)]
pub struct GhostEnvelope {
    /// Дорожка ученика по порядку с нуля.
    pub track: usize,
    pub points: Vec<EnvPoint>,
}

/// Всё, что рисуется на ленте ученика от решения преподавателя.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ghost {
    pub items: Vec<GhostItem>,
    pub markers: Vec<GhostMarker>,
    pub envelopes: Vec<GhostEnvelope>,
}

/// Имя файла записи, из которой взят элемент: по нему узнаётся та же запись у ученика и у
/// преподавателя, где бы она ни лежала.
fn file_of(project: &Project, item: &Item) -> Option<String> {
    project
        .source(item.source)
        .map(|source| file_name(&source.path).to_lowercase())
}

/// Дорожка преподавателя для каждой дорожки ученика: с тем же именем, а если такой нет — с
/// тем же номером. Одна дорожка преподавателя достаётся одной дорожке ученика: иначе его
/// элементы были бы нарисованы дважды.
fn pairs<'a>(student: &Project, reference: &'a Project) -> Vec<Option<&'a Track>> {
    let mut taken = vec![false; reference.tracks.len()];
    let mut found: Vec<Option<usize>> = student
        .tracks
        .iter()
        .map(|track| {
            let named = (0..reference.tracks.len()).find(|&other| {
                !taken[other]
                    && !track.name.trim().is_empty()
                    && same_text(&reference.tracks[other].name, &track.name)
            })?;
            taken[named] = true;
            Some(named)
        })
        .collect();
    for (index, pair) in found.iter_mut().enumerate() {
        if pair.is_none() && taken.get(index) == Some(&false) {
            taken[index] = true;
            *pair = Some(index);
        }
    }
    found
        .into_iter()
        .map(|pair| pair.map(|index| reference.tracks[index].as_ref()))
        .collect()
}

/// Сколько записи два элемента берут общего.
fn shared(a: &Item, b: &Item) -> Time {
    let (from, to) = (a.offset.max(b.offset), a.source_end().min(b.source_end()));
    if to > from {
        to - from
    } else {
        Time::ZERO
    }
}

/// Призрак решения `reference` на ленте проекта `student`.
pub fn ghost(student: &Project, reference: &Project) -> Ghost {
    let mut items = Vec::new();
    let mut envelopes = Vec::new();
    let pairs = pairs(student, reference);
    for (index, (track, theirs)) in student.tracks.iter().zip(pairs).enumerate() {
        let Some(theirs) = theirs else {
            continue;
        };
        if !theirs.volume_envelope.is_empty() {
            envelopes.push(GhostEnvelope {
                track: index,
                points: theirs.volume_envelope.clone(),
            });
        }
        for item in &theirs.items {
            let file = file_of(reference, item);
            // элемент ученика, в котором больше всего того куска записи, что взял преподаватель;
            // из равных берётся тот, что стоит на ленте раньше
            let host = track
                .items
                .iter()
                .filter(|own| file.is_some() && file_of(student, own) == file)
                .map(|own| (shared(own, item), own))
                .filter(|(common, _)| !common.is_zero())
                .max_by_key(|(common, own)| (*common, Reverse(own.pos)))
                .map(|(_, own)| own);
            let (pos, mapped) = match host {
                Some(own) => (own.pos + (item.offset - own.offset), true),
                None => (item.pos, false),
            };
            items.push(GhostItem {
                track: index,
                pos,
                len: item.len,
                fade_in: item.fade_in,
                fade_out: item.fade_out,
                mapped,
            });
        }
    }
    let markers = reference
        .markers
        .iter()
        .map(|marker| GhostMarker {
            name: marker.name.clone(),
            pos: marker.pos,
            end: marker.end,
        })
        .collect();
    Ghost {
        items,
        markers,
        envelopes,
    }
}

/// Точки огибающей словами: «0:10,0 0,0 дБ; 0:10,2 −6,0 дБ». Больше восьми не перечисляются.
fn envelope_words(points: &[EnvPoint]) -> String {
    const SHOWN: usize = 8;
    let mut words: Vec<String> = points
        .iter()
        .take(SHOWN)
        .map(|point| format!("{} {}", clock(point.pos), fmt::decibels(f64::from(point.gain_db))))
        .collect();
    if points.len() > SHOWN {
        words.push(format!("и ещё {}", points.len() - SHOWN));
    }
    words.join("; ")
}

fn clock(time: Time) -> String {
    fmt::position(time.as_secs_f64())
}

/// Длина фейда, а если его форма не прямая — и она, названная так же, как в меню фейда.
fn fade_words(fade: Fade) -> String {
    let len = fmt::seconds(fade.len.as_secs_f64());
    if fade.shape == Default::default() {
        len
    } else {
        format!("{len} (форма «{}»)", fade.shape.title())
    }
}

/// Эффект на месте `place` цепочки, с нуля: какой он и как настроен.
fn effect_words(place: usize, effect: &Effect) -> String {
    let bypass = if effect.enabled { "" } else { " (в обходе)" };
    format!(
        "Эффект {}, {}{bypass}: {}.",
        place + 1,
        effect.title(),
        effect.kind.describe()
    )
}

/// Решение словами, для панели урока: что преподаватель оставил от записи, какие у него фейды,
/// огибающие, эффекты и где его маркеры. Строка на элемент, на огибающую дорожки, на эффект и на
/// маркер.
pub fn describe(reference: &Project) -> Vec<String> {
    let mut lines = Vec::new();
    let all = || reference.tracks.iter().flat_map(|track| track.items.iter());
    let busy_tracks = reference
        .tracks
        .iter()
        .filter(|track| !track.items.is_empty() || !track.volume_envelope.is_empty() || !track.fx.is_empty())
        .count();
    // запись называется по имени, только когда их в решении несколько
    let files: BTreeSet<_> = all().map(|item| item.source).collect();
    for (index, track) in reference.tracks.iter().enumerate() {
        // по порядку на ленте, в каком бы порядке элементы ни лежали в файле решения
        let mut items: Vec<&Item> = track.items.iter().collect();
        items.sort_by_key(|item| (item.pos, item.id));
        for item in items {
            let mut line = String::new();
            if busy_tracks > 1 {
                line += &format!("Дорожка {}. ", index + 1);
            }
            line += "Из записи ";
            if let Some(source) = reference.source(item.source).filter(|_| files.len() > 1) {
                line += &format!("{} ", file_name(&source.path));
            }
            line += &format!(
                "взято с {} по {}. На ленте стоит с {}. ",
                clock(item.offset),
                clock(item.source_end()),
                clock(item.pos)
            );
            line += &match (item.fade_in.len.is_zero(), item.fade_out.len.is_zero()) {
                (true, true) => "Фейдов нет.".to_string(),
                (false, true) => format!("Фейд в начале {}.", fade_words(item.fade_in)),
                (true, false) => format!("Фейд в конце {}.", fade_words(item.fade_out)),
                (false, false) => format!(
                    "Фейд в начале {}, в конце {}.",
                    fade_words(item.fade_in),
                    fade_words(item.fade_out)
                ),
            };
            if item.gain_db != 0.0 {
                line += &format!(" Громкость {}.", fmt::decibels(f64::from(item.gain_db)));
            }
            if !item.channels.is_stereo() {
                line += &format!(" Каналы: {}.", item.channels.short());
            }
            if item.mute {
                line += " Заглушён.";
            }
            lines.push(line);
        }
        let points = &track.volume_envelope;
        if !points.is_empty() {
            let mut line = String::new();
            if busy_tracks > 1 {
                line += &format!("Дорожка {}. ", index + 1);
            }
            line += &format!(
                "Огибающая громкости, {}: {}.",
                fmt::count(points.len(), "точка", "точки", "точек"),
                envelope_words(points)
            );
            lines.push(line);
        }
        // эффекты по порядку цепочки: в нём звук их и проходит
        for (place, effect) in track.fx.iter().enumerate() {
            let mut line = String::new();
            if busy_tracks > 1 {
                line += &format!("Дорожка {}. ", index + 1);
            }
            line += &effect_words(place, effect);
            lines.push(line);
        }
    }
    let mut markers: Vec<_> = reference.markers.iter().collect();
    markers.sort_by_key(|marker| (marker.pos, marker.id));
    for marker in markers {
        let name = if marker.name.is_empty() {
            "без имени".to_string()
        } else {
            format!("«{}»", marker.name)
        };
        lines.push(match marker.end {
            None => format!("Маркер {name} на {}.", clock(marker.pos)),
            Some(end) => format!("Регион {name} с {} по {}.", clock(marker.pos), clock(end)),
        });
    }
    // мастер называется, только когда его трогали: сначала его эффекты, потом громкость — так
    // через него идёт звук
    let master = &reference.master;
    for (place, effect) in master.fx.iter().enumerate() {
        lines.push(format!("Мастер. {}", effect_words(place, effect)));
    }
    let gain = (master.gain_db != 0.0).then(|| fmt::decibels(f64::from(master.gain_db)));
    match (master.mute, gain) {
        (false, None) => {}
        (false, Some(gain)) => lines.push(format!("Мастер: громкость {gain}.")),
        (true, None) => lines.push("Мастер заглушён.".into()),
        (true, Some(gain)) => lines.push(format!("Мастер заглушён, громкость {gain}.")),
    }
    lines
}
