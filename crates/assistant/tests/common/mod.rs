//! Выдуманная запись служения для проверок: что в ней звучит, тест называет сам, а услышанное
//! складывается так же, как его складывает `mixpilot-listen`.

#![allow(dead_code)]

use mixpilot_assistant::hearing::{
    Hearing, Sounds, Voice, Word, LEVEL_STEP, SOUND_STEP, SOUND_WINDOW, VOICE_STEP, VOICE_WINDOW,
};
use mixpilot_assistant::map::{Map, Part};

/// Шум пустого зала, дБ.
pub const ROOM: f32 = -72.0;

#[derive(Clone, Copy, PartialEq)]
enum Heard {
    Quiet,
    Speech(usize),
    Singing,
    Music,
}

/// Запись, которую складывают по кускам: `Service::new().quiet(3.0).speech(…)`.
#[derive(Clone, Default)]
pub struct Service {
    parts: Vec<(f64, f64, Heard, f32)>,
    words: Vec<Word>,
}

impl Service {
    pub fn new() -> Service {
        Service::default()
    }

    /// Сколько уже сложено, с.
    pub fn end(&self) -> f64 {
        self.parts.last().map_or(0.0, |part| part.1)
    }

    fn add(mut self, seconds: f64, heard: Heard, level: f32, text: &str) -> Service {
        let from = self.end();
        // слова идут ровно: первое звучит сразу, последнее кончается вместе с куском
        let words: Vec<&str> = text.split_whitespace().collect();
        let step = seconds / words.len().max(1) as f64;
        for (n, word) in words.iter().enumerate() {
            let lasts = (0.08 * word.chars().count() as f64 + 0.2).min(step * 0.9);
            let at = if n + 1 == words.len() {
                seconds - lasts
            } else {
                n as f64 * step
            };
            self.words.push(Word {
                from: from + at,
                to: from + at + lasts,
                text: word.to_string(),
            });
        }
        self.parts.push((from, from + seconds, heard, level));
        self
    }

    pub fn quiet(self, seconds: f64) -> Service {
        self.add(seconds, Heard::Quiet, ROOM, "")
    }

    /// Все молчат, но зал шумит громче обычного.
    pub fn hum(self, seconds: f64) -> Service {
        self.add(seconds, Heard::Quiet, -42.0, "")
    }

    /// Чуть слышно убирают ноты: слух принимает это скорее за речь, но слов в ней нет.
    pub fn rustle(self, seconds: f64) -> Service {
        self.add(seconds, Heard::Speech(0), -42.0, "")
    }

    /// Говорит человек с голосом `voice`.
    pub fn speech(self, seconds: f64, voice: usize, text: &str) -> Service {
        self.add(seconds, Heard::Speech(voice), -28.0, text)
    }

    pub fn singing(self, seconds: f64, text: &str) -> Service {
        self.add(seconds, Heard::Singing, -22.0, text)
    }

    pub fn music(self, seconds: f64) -> Service {
        self.add(seconds, Heard::Music, -26.0, "")
    }

    /// Негромкий аккорд, по которому настраиваются певцы.
    pub fn chord(self, seconds: f64) -> Service {
        self.add(seconds, Heard::Music, -44.0, "")
    }

    fn at(&self, seconds: f64) -> (Heard, f32) {
        let part = self.parts.iter().find(|part| (part.0..part.1).contains(&seconds));
        part.map_or((Heard::Quiet, ROOM), |part| (part.2, part.3))
    }

    /// Доля окна, в которой звучит названное.
    fn share(&self, from: f64, window: f64, what: impl Fn(Heard) -> bool) -> f32 {
        let steps = (window / 0.1).round() as usize;
        let count = (0..steps).filter(|n| what(self.at(from + (*n as f64 + 0.5) * 0.1).0));
        count.count() as f32 / steps as f32
    }

    pub fn hearing(&self) -> Hearing {
        let seconds = self.end();
        let mut level = ROOM;
        let levels = (0..(seconds / LEVEL_STEP).round() as usize).map(|n| {
            // шум зала немного дышит, а звук после конца затихает за полсекунды
            let wave = [0.0, 1.0, -1.0, 0.5][n % 4];
            let now = self.at((n as f64 + 0.5) * LEVEL_STEP).1;
            level = now.max(level - 9.0);
            level + wave
        });
        let count = |step: f64| (seconds / step).ceil() as usize;
        Hearing {
            seconds,
            levels: levels.collect(),
            sounds: (0..count(SOUND_STEP))
                .map(|n| {
                    let share = |what: &dyn Fn(Heard) -> bool| {
                        self.share(n as f64 * SOUND_STEP, SOUND_WINDOW, what) * 0.9
                    };
                    Sounds {
                        speech: share(&|heard| matches!(heard, Heard::Speech(_))),
                        music: share(&|heard| matches!(heard, Heard::Singing | Heard::Music)),
                        singing: share(&|heard| heard == Heard::Singing),
                        clapping: 0.0,
                    }
                })
                .collect(),
            words: self.words.clone(),
            voices: (0..count(VOICE_STEP))
                .map(|n| {
                    let share = |voice| {
                        self.share(n as f64 * VOICE_STEP, VOICE_WINDOW, |heard| {
                            heard == Heard::Speech(voice)
                        })
                    };
                    let voice: Voice = (0..4).map(share).collect();
                    (voice.iter().sum::<f32>() > 0.5).then_some(voice)
                })
                .collect(),
        }
    }

    /// Карта записи, которая лежит на ленте с самого начала.
    pub fn map(&self) -> Map {
        map_of(&self.hearing())
    }
}

pub fn map_of(hearing: &Hearing) -> Map {
    Map::new(&[Part {
        hearing,
        at: 0.0,
        offset: 0.0,
        len: hearing.seconds,
    }])
}

/// Маленькое служение: ведущий, песня, молитва, хор со вступлением, проповедь, объявление.
///
/// Ведущий 5–25, песня 28–68, молитва 71–91, вступление хора 95–105, хор 105–145, проповедь
/// 150–210, объявление 212–222, конец записи 230.
pub fn service() -> Service {
    let long = |words: &str, times: usize| vec![words; times].join(" ");
    Service::new()
        .quiet(5.0)
        .speech(
            20.0,
            0,
            "Добрый день, дорогие друзья. Мы рады видеть вас сегодня на нашем собрании. Споём первую песню.",
        )
        .quiet(3.0)
        .singing(40.0, &long("Тихо падает на землю первый белый снег", 4))
        .quiet(3.0)
        .speech(
            20.0,
            1,
            "Давайте помолимся. Благодарим за этот день и за всё, что у нас есть. Аминь.",
        )
        .quiet(4.0)
        .music(10.0)
        .singing(40.0, &long("Утро наступает солнце над рекой встаёт", 4))
        .quiet(5.0)
        .speech(
            60.0,
            2,
            &format!(
                "Сегодня поговорим о доброте. {} Вот и всё, что я хотел сказать.",
                long("Доброе слово дорого стоит.", 14)
            ),
        )
        .quiet(2.0)
        .speech(
            10.0,
            0,
            "Объявление. Репетиция хора будет в четверг в семь часов.",
        )
        .quiet(8.0)
}

/// Номер строки карты, которая звучит в это время. Строки считаются с единицы, как у ИИ.
pub fn line_at(map: &Map, seconds: f64) -> usize {
    map.lines().partition_point(|line| line.from <= seconds)
}

/// Секунды с точностью до десятой: сравнивать время в проверках.
pub fn tenth(seconds: f64) -> f64 {
    (seconds * 10.0).round() / 10.0
}
