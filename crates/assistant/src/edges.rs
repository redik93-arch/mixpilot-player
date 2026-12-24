//! Точные края номера.
//!
//! ИИ говорит, где номер, примерно: называет строки расшифровки, а у речи первые и последние слова.
//! Где именно резать, решает звук. Правила подобраны по монтажам настоящих служений: номер
//! начинается чуть раньше первого звука и кончается там, где последний звук почти затих.

use crate::hearing::{Word, LEVEL_STEP};
use crate::map::{percentile, Map};
use std::ops::Range;

/// Обычная громкость номера — та, которую превышает 40 % его времени.
const BODY_PERCENT: f64 = 60.0;
/// Громкие места номера и насколько тише них он ещё звучит, дБ.
const LOUD_PERCENT: f64 = 95.0;
const BODY_RANGE: f32 = 35.0;
/// Музыка начинается раньше первого звука на столько, с: это место для плавного входа.
const BEFORE_MUSIC: f64 = 0.45;
/// Звук тише обычной громкости не больше чем на столько — точно музыка, дБ…
const SURE_BELOW_BODY: f32 = 16.0;
/// …и громче шума зала хотя бы на столько тоже, дБ.
const SURE_ABOVE_NOISE: f32 = 15.0;
/// Настолько тише обычной громкости музыка ещё слышна, дБ.
const MUSIC_BELOW_BODY: f32 = 28.0;
/// Настолько громче шума зала звук уже слышен, дБ.
const ABOVE_NOISE: f32 = 6.0;
/// Через столько секунд после названного места песня уже точно идёт.
const SONG_BY: f64 = 7.0;
/// Дольше музыка внутри номера не молчит, с: раньше такой паузы было что-то другое.
const PAUSE: f64 = 3.0;
/// Аккорд, по которому певцы настраиваются, короче этого, с, тише песни хотя бы на столько, дБ, и
/// после него молчат не меньше, с.
const CHORD: f64 = 2.0;
const CHORD_BELOW: f32 = 6.0;
const REST: f64 = 0.5;
/// Звук короче этого — стук или шорох, с.
const KNOCK: f64 = 0.4;
/// Конец музыки — где она стала тише обычной громкости на столько, дБ.
const MUSIC_ENDS_BELOW: f32 = 27.0;
/// Последний отзвук длится ещё столько, с.
const AFTER_MUSIC: f64 = 0.3;
/// То же у речи, дБ.
const SPEECH_ENDS_BELOW: f32 = 24.0;
/// Самое тихое место перед первым словом ищется не дальше, с.
const BEFORE_WORD: f64 = 0.6;
/// Дольше одна буква слова не звучит, с.
const LETTER: f64 = 0.1;
/// Последний звук слова кончается позже, чем его последняя буква расшифровки, с.
const AFTER_WORD: f64 = 0.12;
/// Дольше последнее слово не затихает, с.
const WORD_FADES: f64 = 1.5;
/// Слова ИИ ищутся не дальше стольких секунд от строки, которую он назвал.
const WORDS_AROUND: f64 = 60.0;
/// Слова ИИ и расшифровки похожи не меньше чем настолько: он переписывает их с небольшими
/// ошибками, а у случайных слов совпадает около половины букв.
const ALIKE: f64 = 0.7;
/// Цифровая тишина: микрофоны выключили, по ней шум зала не меряют, дБ.
const SWITCHED_OFF: f32 = -95.0;

/// Номер, каким его назвал ИИ.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rough {
    pub from: f64,
    pub to: f64,
    /// Первые слова, если номер начинается с речи.
    pub first: Option<String>,
    /// Последние слова, если номер кончается речью.
    pub last: Option<String>,
}

/// Края номера, с.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Edges {
    pub from: f64,
    pub to: f64,
    /// Названные слова рядом нашлись: и первые, и последние.
    pub found: bool,
}

/// Найти края номера.
pub fn find(map: &Map, rough: &Rough) -> Edges {
    let sound = Sound {
        map,
        levels: smooth(map.levels()),
    };
    if sound.levels.len() < 20 {
        return Edges {
            from: rough.from,
            to: rough.to,
            found: true,
        };
    }
    let said = |words: &Option<String>| words.clone().filter(|words| !words.trim().is_empty());
    let body = sound.body(rough.from, rough.to);
    let mut found = true;
    let mut word = |words: Option<String>, near: f64| {
        let place = sound.place_of(&words?, near);
        found &= place.is_some();
        place
    };
    let from = match word(said(&rough.first), rough.from) {
        Some((from, _)) => sound.speech_starts(from),
        None => sound.music_starts(body, rough),
    };
    let to = match word(said(&rough.last), rough.to) {
        Some((_, to)) => sound.speech_ends(body, to),
        None => sound.music_ends(body, rough),
    };
    Edges { from, to, found }
}

struct Sound<'a> {
    map: &'a Map,
    levels: Vec<f32>,
}

impl Sound<'_> {
    /// Место в громкости. Время за краями записи — её край.
    fn at(&self, seconds: f64) -> usize {
        ((seconds / LEVEL_STEP).max(0.0) as usize).min(self.levels.len())
    }

    fn seconds(place: usize) -> f64 {
        place as f64 * LEVEL_STEP
    }

    fn between(&self, from: f64, to: f64) -> Range<usize> {
        let from = self.at(from);
        from..self.at(to).max(from)
    }

    /// Обычная громкость номера. Тишина, которая попала в названный отрезок, не в счёт.
    fn body(&self, from: f64, to: f64) -> f32 {
        let levels = &self.levels[self.between(from, to)];
        let loud = percentile(levels, LOUD_PERCENT).unwrap_or(-60.0);
        let sounds: Vec<f32> = levels
            .iter()
            .copied()
            .filter(|level| *level > loud - BODY_RANGE)
            .collect();
        percentile(&sounds, BODY_PERCENT).unwrap_or(loud)
    }

    /// Шум зала: негромкие места отрезка, без выключенных микрофонов.
    fn noise(&self, part: Range<usize>, percent: f64) -> Option<f32> {
        let heard: Vec<f32> = self.levels[part]
            .iter()
            .copied()
            .filter(|level| *level > SWITCHED_OFF)
            .collect();
        percentile(&heard, percent).filter(|_| heard.len() > 4)
    }

    /// Самая длинная пауза между словами рядом с этим местом: на стыке номеров по одну её сторону
    /// договорили или допели, по другую начали новое.
    fn pause(&self, near: f64, before: f64, after: f64, reach: f64) -> (f64, f64) {
        let words = self.map.words();
        let from = words.partition_point(|word| word.from < near - before);
        let to = words.partition_point(|word| word.from <= near + after);
        let mut edge = near - before;
        let mut pauses = Vec::new();
        for word in &words[from..to] {
            pauses.push((edge, word.from));
            edge = word.to;
        }
        pauses.push((edge, near + after));
        let close = pauses
            .iter()
            .filter(|(from, to)| *to > near - reach && *from < near + reach);
        let longest = close.max_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0)));
        longest.copied().unwrap_or((near - before, near + after))
    }

    fn music_starts(&self, body: f32, rough: &Rough) -> f64 {
        let near = rough.from;
        let (from, to) = self.pause(near, 10.0, 14.0, 3.0);
        let from = (from + 0.1).max(near - 6.0).max(0.0);
        let to = to.max(near + SONG_BY).min(near + 12.0).min(rough.to - 1.0);
        let window = self.between(from, to);
        let start = window.start;
        let levels = &self.levels[window];
        let before = self.at(from - 2.0)..self.at(near.max(from + 1.0));
        let noise = self.noise(before, 25.0).unwrap_or(-100.0);
        let sure = (body - SURE_BELOW_BODY).min((noise + SURE_ABOVE_NOISE).max(body - MUSIC_BELOW_BODY));
        let sounds = louder(levels, sure, (KNOCK / LEVEL_STEP).round() as usize);
        let Some(longest) = (0..sounds.len()).max_by_key(|&n| (sounds[n].len(), usize::MAX - n)) else {
            return near;
        };
        // от уверенной музыки назад, пока паузы короткие
        let mut first = longest;
        while first > 0 {
            let pause = Self::seconds(sounds[first].start - sounds[first - 1].end);
            if pause > PAUSE || (pause >= REST && is_chord(levels, &sounds[..first], body)) {
                break;
            }
            first -= 1;
        }
        let first = sounds[first].start;
        // ещё раньше — пока звук слышен над шумом
        let noise = self
            .noise(start + first.saturating_sub(40)..start + first, 30.0)
            .unwrap_or(-100.0);
        let heard = (body - MUSIC_BELOW_BODY).max((noise + ABOVE_NOISE).min(body - SURE_BELOW_BODY));
        let quiet = levels[first.saturating_sub(15)..first]
            .iter()
            .rev()
            .take_while(|level| **level > heard);
        let first = first - quiet.count();
        (Self::seconds(start + first) - BEFORE_MUSIC).max(from)
    }

    fn music_ends(&self, body: f32, rough: &Rough) -> f64 {
        let near = rough.to;
        let (sung, spoken) = self.pause(near, 12.0, 10.0, 4.0);
        let from = (near - 12.0).max(sung - 0.3);
        let to = (near + 5.0).min(spoken - 0.15);
        let end = self.fades(from, to, body - MUSIC_ENDS_BELOW);
        (end + AFTER_MUSIC).min(to.max(end))
    }

    /// Где в отрезке звук кончился: до этого места он громче порога, после — тише.
    fn fades(&self, from: f64, to: f64, threshold: f32) -> f64 {
        let start = self.at(from);
        let end = self.at(to).max(start + 3).min(self.levels.len());
        let (mut sum, mut most, mut place) = (0.0f32, 0.0f32, start);
        for n in start..end {
            sum += (self.levels[n] - threshold).clamp(-12.0, 12.0);
            if sum > most {
                (most, place) = (sum, n + 1);
            }
        }
        Self::seconds(place)
    }

    fn speech_starts(&self, word: f64) -> f64 {
        let word = self.at(word).min(self.levels.len() - 1);
        let from = word.saturating_sub((BEFORE_WORD / LEVEL_STEP).round() as usize);
        let quietest = (from..=word).min_by(|a, b| self.levels[*a].total_cmp(&self.levels[*b]));
        Self::seconds(quietest.unwrap_or(word))
    }

    fn speech_ends(&self, body: f32, word: f64) -> f64 {
        let (speech, music) = self.map.speech_and_music(word + 0.5);
        if music > 0.5 && music > speech {
            // под словами играет музыка: номер кончается вместе с ней
            let words = self.map.words();
            let next = words.partition_point(|next| next.from <= word + 0.3);
            let next = words.get(next).map_or(word + 10.0, |next| next.from);
            return self.fades(word, (word + 8.0).min(next - 0.15), body - MUSIC_ENDS_BELOW);
        }
        let from = self.at(word + AFTER_WORD).min(self.levels.len() - 1);
        let last = self.at(word + AFTER_WORD + WORD_FADES).min(self.levels.len() - 1);
        let noise = self.noise(from..last, 50.0).unwrap_or(-100.0);
        let threshold = (body - SPEECH_ENDS_BELOW).max((noise + ABOVE_NOISE).min(body - 12.0));
        let quiet = (from..last).find(|n| self.levels[*n] <= threshold);
        Self::seconds(quiet.unwrap_or(last))
    }

    /// Где рядом с этим местом сказаны слова: начало первого и конец последнего.
    fn place_of(&self, wanted: &str, near: f64) -> Option<(f64, f64)> {
        let words = self.map.words();
        let wanted: Vec<String> = wanted
            .split_whitespace()
            .map(plain)
            .filter(|w| !w.is_empty())
            .collect();
        let from = words.partition_point(|word| word.from < near - WORDS_AROUND);
        let to = words.partition_point(|word| word.from <= near + WORDS_AROUND);
        let text = wanted.join(" ");
        let mut best: Option<(f64, usize)> = None;
        for n in from..to {
            let last = (n + wanted.len()).min(words.len());
            let heard: Vec<String> = words[n..last].iter().map(|word| plain(&word.text)).collect();
            let far = (words[n].from - near).abs();
            let alike = likeness(&text, &heard.join(" ")) - far * 0.0005;
            if best.is_none_or(|(most, _)| alike > most) {
                best = Some((alike, n));
            }
        }
        let (alike, n) = best?;
        let last = (n + wanted.len()).clamp(n + 1, words.len()) - 1;
        (alike > ALIKE).then(|| (words[n].from, spoken_by(&words[last])))
    }
}

/// Последние из этих звуков — аккорд, по которому певцы настраиваются: короткий и тише самой песни.
fn is_chord(levels: &[f32], sounds: &[Range<usize>], body: f32) -> bool {
    let rest = (REST / LEVEL_STEP).round() as usize;
    let apart = |pair: &[Range<usize>]| pair[1].start - pair[0].end >= rest;
    let from = sounds.windows(2).rposition(apart).map_or(0, |n| n + 1);
    let Some((first, last)) = sounds.get(from).zip(sounds.last()) else {
        return false;
    };
    let chord = &levels[first.start..last.end];
    let loudest = chord.iter().copied().fold(f32::MIN, f32::max);
    chord.len() as f64 * LEVEL_STEP < CHORD && loudest < body - CHORD_BELOW
}

/// Отрезки громче порога, не короче `least` значений.
fn louder(levels: &[f32], threshold: f32, least: usize) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut from = None;
    for n in 0..=levels.len() {
        let loud = levels.get(n).is_some_and(|level| *level > threshold);
        match (loud, from) {
            (true, None) => from = Some(n),
            (false, Some(start)) => {
                if n - start >= least {
                    found.push(start..n);
                }
                from = None;
            }
            _ => {}
        }
    }
    found
}

/// Когда слово договорили. Последнюю букву перед паузой слух иногда слышит позже, чем её сказали,
/// поэтому длиннее обычного слово не считается: дальше его конец ищется по громкости.
fn spoken_by(word: &Word) -> f64 {
    let letters = word.text.chars().filter(|c| c.is_alphanumeric()).count();
    word.to.min(word.from + LETTER * letters as f64)
}

/// Слово без знаков и регистра.
fn plain(word: &str) -> String {
    let letters = word.chars().filter(|c| c.is_alphanumeric());
    letters
        .flat_map(char::to_lowercase)
        .map(|c| if c == 'ё' { 'е' } else { c })
        .collect()
}

/// Насколько похожи строки: от 0 до 1. Доля букв, которые стоят в обеих в одном порядке.
fn likeness(a: &str, b: &str) -> f64 {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let mut row = vec![0usize; b.len() + 1];
    for x in &a {
        let mut before = 0;
        for (n, y) in b.iter().enumerate() {
            let old = row[n + 1];
            row[n + 1] = if x == y { before + 1 } else { old.max(row[n]) };
            before = old;
        }
    }
    2.0 * row[b.len()] as f64 / (a.len() + b.len()) as f64
}

/// Среднее по трём соседним значениям.
fn smooth(levels: &[f32]) -> Vec<f32> {
    (0..levels.len())
        .map(|n| {
            let part = &levels[n.saturating_sub(1)..(n + 2).min(levels.len())];
            part.iter().sum::<f32>() / part.len() as f32
        })
        .collect()
}
