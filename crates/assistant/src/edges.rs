//! Точные края номера.
//!
//! ИИ говорит, где номер, примерно: называет строки расшифровки, а у речи первые и последние слова.
//! Где первый и последний звук номера, решает громкость; правила подобраны по монтажам настоящих
//! служений. Вокруг них остаётся тишина для фейдов: плавный вход кончается на первом звуке, плавный
//! уход начинается после последнего. Чужой звук в неё не попадает: если он ближе, фейд короче.

use crate::hearing::{Word, LEVEL_STEP};
use crate::map::{percentile, Map};
use std::ops::Range;

/// Плавный вход номера, с, и плавный уход: после речи и после музыки. Так решил хозяин записей.
pub const FADE_IN: f64 = 1.0;
pub const SPEECH_OUT: f64 = 2.0;
pub const MUSIC_OUT: f64 = 3.0;
/// Фейд не короче этого, даже когда чужой звук стоит вплотную, с: стык не щёлкает…
const LEAST_FADE: f64 = 0.05;
/// …а музыка, которая рядом с чужими словами уже играет или ещё звенит, не обрывается.
const PLAYING: f64 = 1.0;
/// До чужого слова остаётся столько, с.
const BEFORE_FOREIGN: f64 = 0.15;
/// Чужой звук без слов громче тишины рядом с номером на столько, дБ, и не короче, с. Ровный шум
/// зала чужим не считается…
const LOUDER_AGAIN: f32 = 10.0;
const NOT_A_KNOCK: f64 = 0.5;
/// …а после номера чужой и короткий стук, если до него была тишина не короче, с: микрофон поставили
/// на место, кто-то кашлянул.
const HUSH: f64 = 0.3;
/// «Аминь», которое сказали не позже этого после номера, с, — его часть.
const AMEN_WAITS: f64 = 4.0;
/// По стольким словам узнаётся место, где номер кончается без «аминь».
const LAST_WORDS: usize = 4;
/// Этими словами слух отвечает на звук без слов.
const MADE_UP: [&str; 3] = ["угу", "да", "okay"];

/// Обычная громкость номера — та, которую превышает 40 % его времени.
const BODY_PERCENT: f64 = 60.0;
/// Громкие места номера и насколько тише них он ещё звучит, дБ.
const LOUD_PERCENT: f64 = 95.0;
const BODY_RANGE: f32 = 35.0;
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
/// Конец номера — где он стал тише обычной громкости на столько, дБ.
const ENDS_BELOW: f32 = 24.0;
/// Звук громче порога конца не больше чем на столько, дБ, и короче, с, — отзвук музыки, а не она сама.
const FAINT: f32 = 8.0;
const ECHO: f64 = 0.6;
/// После музыки шуршат нотами, ходят, берут микрофон. Тихий звук — уже не она, когда слух в ней хотя
/// бы сомневается, а в громком он должен слышать речь увереннее музыки во столько раз.
const CERTAIN: f32 = 2.0;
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
    /// Человек попросил кончить номер до «аминь».
    pub no_amen: bool,
}

/// Края номера, с.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Edges {
    pub from: f64,
    pub to: f64,
    /// Фейды лежат внутри краёв: первый кончается на первом звуке, второй начинается после
    /// последнего.
    pub fade_in: f64,
    pub fade_out: f64,
    /// Когда договорили последние слова, если номер кончается речью.
    pub spoken_to: Option<f64>,
    /// Названные слова рядом нашлись: и первые, и последние.
    pub found: bool,
    /// Сразу после номера сказали «аминь», и оно вошло в него.
    pub amen: bool,
}

/// Найти края номера.
pub fn find(map: &Map, rough: &Rough) -> Edges {
    let sound = Sound {
        map,
        words: said_words(map.words()),
        levels: smooth(map.levels()),
    };
    if sound.levels.len() < 20 {
        return Edges {
            from: rough.from,
            to: rough.to,
            fade_in: LEAST_FADE,
            fade_out: LEAST_FADE,
            spoken_to: None,
            found: true,
            amen: false,
        };
    }
    let said = |words: &Option<String>| words.clone().filter(|words| !words.trim().is_empty());
    let body = sound.body(rough.from, rough.to);
    let mut found = true;
    let mut words = |words: Option<String>, near: f64| {
        let place = sound.place_of(&words?, near);
        found &= place.is_some();
        place
    };
    let start = match words(said(&rough.first), rough.from) {
        Some(said) => sound.speech_starts(body, said.start),
        None => sound.music_starts(body, rough),
    };
    let end = match words(said(&rough.last), rough.to) {
        Some(said) => sound.speech_ends(body, said.end - 1),
        None => sound.music_ends(body, rough),
    };
    let with_amen = (!rough.no_amen).then(|| sound.amen_after(body, &end)).flatten();
    let amen = with_amen.is_some();
    let end = with_amen.unwrap_or(end);
    let (from, to) = (sound.quiet_before(body, &start), sound.quiet_after(body, &end));
    let least = |playing| if playing { PLAYING } else { LEAST_FADE };
    Edges {
        from,
        to,
        fade_in: (start.at - from).max(least(start.playing)),
        fade_out: (to - end.at).max(least(end.playing)),
        spoken_to: end.spoken,
        found,
        amen,
    }
}

/// Чем кончается номер, если убрать «аминь» с его конца: когда договорили и последние слова.
/// `None` — он кончается не на «аминь».
pub fn before_amen(map: &Map, from: f64, to: f64) -> Option<(f64, String)> {
    let inside = |word: &&Word| (from..to).contains(&word.from) && !plain(&word.text).is_empty();
    let words: Vec<&Word> = map.words().iter().filter(inside).collect();
    let last = words.iter().rposition(|word| !is_amen(word))?;
    if last + 1 == words.len() {
        return None;
    }
    let said = &words[last.saturating_sub(LAST_WORDS - 1)..=last];
    let text: Vec<&str> = said.iter().map(|word| word.text.as_str()).collect();
    Some((spoken_by(words[last]), text.join(" ")))
}

/// Первый звук номера.
struct Start {
    at: f64,
    /// Раньше он не слышен отдельно: музыка уже играла под чужие слова.
    playing: bool,
    /// До этого места звучит чужое.
    foreign: f64,
}

/// Последний звук номера.
struct End {
    at: f64,
    /// Когда договорили последнее слово, если это речь.
    spoken: Option<f64>,
    /// Какой плавный уход ему нужен.
    fade: f64,
    /// Он ещё не затих, а рядом уже чужие слова.
    playing: bool,
    /// Первое слово расшифровки, которое уже не из номера.
    next: usize,
}

struct Sound<'a> {
    map: &'a Map,
    /// Слова, которые правда сказали: [`said_words`].
    words: Vec<&'a Word>,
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
        let words = &self.words;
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

    fn music_starts(&self, body: f32, rough: &Rough) -> Start {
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
        let sounds = louder(levels, sure, steps(KNOCK));
        let Some(longest) = (0..sounds.len()).max_by_key(|&n| (sounds[n].len(), usize::MAX - n)) else {
            return Start {
                at: near,
                playing: false,
                foreign: from.min(near),
            };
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
        let foreign = first
            .checked_sub(1)
            .map_or(from, |before| Self::seconds(start + sounds[before].end + 1));
        let first = sounds[first].start;
        // ещё раньше — пока звук слышен над шумом
        let noise = self
            .noise(start + first.saturating_sub(40)..start + first, 30.0)
            .unwrap_or(-100.0);
        let before = &levels[first.saturating_sub(15)..first];
        let quietest = before.iter().copied().fold(f32::MAX, f32::min);
        let above_noise = (noise + ABOVE_NOISE).min(quietest + LOUDER_AGAIN);
        let heard = (body - MUSIC_BELOW_BODY).max(above_noise.min(body - SURE_BELOW_BODY));
        let quiet = before.iter().rev().take_while(|level| **level > heard);
        let first = first - quiet.count();
        Start {
            at: Self::seconds(start + first),
            playing: first == 0,
            foreign,
        }
    }

    fn music_ends(&self, body: f32, rough: &Rough) -> End {
        let near = rough.to;
        let (sung, spoken) = self.pause(near, 12.0, 10.0, 4.0);
        let from = (near - 12.0).max(sung - 0.3);
        let to = (near + 5.0).min(spoken - BEFORE_FOREIGN);
        let next = self.words.partition_point(|word| word.from < spoken);
        self.fades(body, from, to, next)
    }

    /// Где в отрезке кончилась музыка.
    fn fades(&self, body: f32, from: f64, to: f64, next: usize) -> End {
        let start = self.at(from);
        let end = self.at(to).max(start + 3).min(self.levels.len());
        // до этого места её слышно, дальше нет: тихий последний аккорд — ещё она
        let heard = body - MUSIC_BELOW_BODY;
        let (mut sum, mut most, mut place) = (0.0f32, 0.0f32, start);
        for n in start..end {
            sum += (self.levels[n] - heard).clamp(-12.0, 12.0);
            if sum > most {
                (most, place) = (sum, n + 1);
            }
        }
        let mut playing = place == end && end < self.levels.len();
        // отзвук последней ноты — уже плавный уход, а то, что зашумело после неё, — чужое
        let ended = body - ENDS_BELOW;
        let faint = |sound: &Range<usize>| {
            self.levels[sound.clone()]
                .iter()
                .all(|level| *level <= ended + FAINT)
        };
        let sounds: Vec<Range<usize>> = louder(&self.levels[start..place], ended, 1)
            .into_iter()
            .map(|sound| start + sound.start..start + sound.end)
            .filter(|sound| sound.len() >= steps(ECHO) || !faint(sound))
            .collect();
        let is_music = |sound: &Range<usize>| {
            let (speech, music) = self.speech_and_music(sound.clone());
            music * if faint(sound) { 1.0 } else { CERTAIN } > speech
        };
        let last = sounds.iter().rposition(is_music);
        if let Some(last) = last.or(sounds.len().checked_sub(1)) {
            playing &= last + 1 == sounds.len();
            place = sounds[last].end;
        }
        End {
            at: Self::seconds(place),
            spoken: None,
            fade: MUSIC_OUT,
            playing,
            next,
        }
    }

    /// Насколько слух уверен, что в этом отрезке речь и что музыка, в сумме по отрезку.
    fn speech_and_music(&self, part: Range<usize>) -> (f32, f32) {
        let heard = part.map(|n| self.map.speech_and_music(Self::seconds(n)));
        heard.fold((0.0, 0.0), |sum, now| (sum.0 + now.0, sum.1 + now.1))
    }

    /// Громкость, тише которой речи рядом с этим местом уже не слышно.
    fn hushed(&self, body: f32, around: Range<usize>) -> f32 {
        let noise = self.noise(around, 50.0).unwrap_or(-100.0);
        (body - ENDS_BELOW).max((noise + ABOVE_NOISE).min(body - 12.0))
    }

    /// Где зазвучало слово `n`: сразу после последнего тихого места перед ним.
    fn speech_starts(&self, body: f32, n: usize) -> Start {
        let spoken = self.words[n].from;
        let word = self.at(spoken).min(self.levels.len() - 1);
        let from = word.saturating_sub(steps(BEFORE_WORD));
        let hushed = self.hushed(body, from..word);
        let quiet = (from..=word).rev().find(|n| self.levels[*n] <= hushed);
        let quietest = || (from..=word).min_by(|a, b| self.levels[*a].total_cmp(&self.levels[*b]));
        let at = Self::seconds(quiet.or_else(quietest).unwrap_or(word) + 1).min(spoken);
        let before = n
            .checked_sub(1)
            .map(|n| spoken_by(self.words[n]) + BEFORE_FOREIGN);
        Start {
            at,
            playing: false,
            foreign: before.unwrap_or(0.0),
        }
    }

    /// Где отзвучало слово `n`.
    fn speech_ends(&self, body: f32, n: usize) -> End {
        let word = spoken_by(self.words[n]);
        let next = self.words.get(n + 1).map_or(f64::MAX, |next| next.from);
        let (speech, music) = self.map.speech_and_music(word + 0.5);
        if music > 0.5 && music > speech {
            // под словами играет музыка: номер кончается вместе с ней
            let to = (word + 8.0).min(next - BEFORE_FOREIGN);
            return End {
                spoken: Some(word),
                ..self.fades(body, word, to, n + 1)
            };
        }
        let from = self.at(word + AFTER_WORD).min(self.levels.len() - 1);
        let last = self.at(word + AFTER_WORD + WORD_FADES).min(self.levels.len() - 1);
        let hushed = self.hushed(body, from..last);
        let quiet = (from..last).find(|n| self.levels[*n] <= hushed);
        End {
            at: Self::seconds(quiet.unwrap_or(last))
                .min(next - LEAST_FADE)
                .max(word),
            spoken: Some(word),
            fade: SPEECH_OUT,
            playing: false,
            next: n + 1,
        }
    }

    /// «Аминь», сказанное сразу после номера, кто бы его ни сказал: конец последнего из них.
    fn amen_after(&self, body: f32, end: &End) -> Option<End> {
        let mut heard = end.at;
        let mut last = None;
        for (n, word) in self.words.iter().enumerate().skip(end.next) {
            if word.from > heard + AMEN_WAITS || !is_amen(word) {
                break;
            }
            heard = spoken_by(word);
            last = Some(n);
        }
        Some(self.speech_ends(body, last?))
    }

    /// Начало номера вместе с тишиной под плавный вход.
    fn quiet_before(&self, body: f32, start: &Start) -> f64 {
        let part = self.between(start.at - FADE_IN - NOT_A_KNOCK, start.at);
        let near = self.levels[part.clone()].iter().rev().copied();
        let foreign = louder_again(near, body, false).map_or(0.0, |quiet| Self::seconds(part.end - quiet));
        let from = (start.at - FADE_IN).max(start.foreign).max(foreign);
        from.min(start.at).max(0.0)
    }

    /// Конец номера вместе с тишиной под плавный уход.
    fn quiet_after(&self, body: f32, end: &End) -> f64 {
        let to = end.at + end.fade;
        let part = self.between(end.at, to);
        let near = self.levels[part.clone()].iter().copied();
        let foreign = louder_again(near, body, true).map_or(to, |quiet| Self::seconds(part.start + quiet));
        let word = self.words.get(end.next);
        let word = word.map_or(to, |word| word.from - BEFORE_FOREIGN);
        to.min(foreign).min(word).min(self.map.seconds()).max(end.at)
    }

    /// Какие слова расшифровки рядом с этим местом похожи на названные.
    fn place_of(&self, wanted: &str, near: f64) -> Option<Range<usize>> {
        let words = &self.words;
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
        (alike > ALIKE).then(|| n..(n + wanted.len()).clamp(n + 1, words.len()))
    }
}

/// Слова расшифровки, которые правда сказали. Тире в ней стоит отдельно, но словом не считается, а
/// на стук, музыку и хлопки слух отвечает словом из [`MADE_UP`]: одним, без длины и среди тишины.
fn said_words(words: &[Word]) -> Vec<&Word> {
    let words: Vec<&Word> = words
        .iter()
        .filter(|word| !plain(&word.text).is_empty())
        .collect();
    let made_up = |n: usize| {
        let word = words[n];
        let after_rest = n == 0 || word.from - words[n - 1].to >= REST;
        let before_rest = words.get(n + 1).is_none_or(|next| next.from - word.to >= REST);
        MADE_UP.contains(&plain(&word.text).as_str()) && word.to <= word.from && after_rest && before_rest
    };
    (0..words.len())
        .filter(|n| !made_up(*n))
        .map(|n| words[n])
        .collect()
}

/// Последние из этих звуков — аккорд, по которому певцы настраиваются: короткий и тише самой песни.
fn is_chord(levels: &[f32], sounds: &[Range<usize>], body: f32) -> bool {
    let rest = steps(REST);
    let apart = |pair: &[Range<usize>]| pair[1].start - pair[0].end >= rest;
    let from = sounds.windows(2).rposition(apart).map_or(0, |n| n + 1);
    let Some((first, last)) = sounds.get(from).zip(sounds.last()) else {
        return false;
    };
    let chord = &levels[first.start..last.end];
    let loudest = chord.iter().copied().fold(f32::MIN, f32::max);
    chord.len() as f64 * LEVEL_STEP < CHORD && loudest < body - CHORD_BELOW
}

/// Сколько значений громкости в стольких секундах.
fn steps(seconds: f64) -> usize {
    (seconds / LEVEL_STEP).round() as usize
}

/// Через сколько значений громкости от края номера зазвучало что-то другое: долгий звук, а если
/// `knocks`, то после тишины и любой короткий. `body` — обычная громкость номера.
fn louder_again(levels: impl Iterator<Item = f32>, body: f32, knocks: bool) -> Option<usize> {
    let mut quietest = f32::MAX;
    let (mut hush, mut sounds) = (0, 0);
    for (n, level) in levels.enumerate() {
        quietest = quietest.min(level);
        if level > (quietest + LOUDER_AGAIN).max(body - ENDS_BELOW) {
            sounds += 1;
        } else {
            hush = if sounds > 0 { 1 } else { hush + 1 };
            sounds = 0;
        }
        if sounds >= steps(NOT_A_KNOCK) || (knocks && sounds > 0 && hush >= steps(HUSH)) {
            return Some(n + 1 - sounds);
        }
    }
    None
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

fn is_amen(word: &Word) -> bool {
    plain(&word.text) == "аминь"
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
