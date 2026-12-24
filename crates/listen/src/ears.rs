//! Модели, которые слушают запись. Все работают на процессоре.

use crate::models::Models;
use crate::sound::RATE;
use mixpilot_assistant::hearing::{Sounds, Voice, Word};
use sherpa_onnx::{
    AudioTagging, AudioTaggingConfig, AudioTaggingModelConfig, OfflineRecognizer, OfflineRecognizerConfig,
    OfflineTransducerModelConfig, SpeakerEmbeddingExtractor, SpeakerEmbeddingExtractorConfig,
};
use std::path::Path;

/// Сколько самых вероятных звуков спрашивать у окна.
const TOP: i32 = 12;
/// Звуки, по которым слышно, что поют.
const SINGING: [&str; 13] = [
    "Singing",
    "Choir",
    "Gospel music",
    "Vocal music",
    "A capella",
    "Male singing",
    "Female singing",
    "Child singing",
    "Chant",
    "Christian music",
    "Yodeling",
    "Mantra",
    "Humming",
];

/// Чем слушают. Настоящие уши — [`Ears`], тесты ставят свои.
pub trait Listen: Sync {
    /// Слова куска: время — от начала куска.
    fn words(&self, sound: &[f32]) -> Vec<Word>;
    /// Что звучит в окне.
    fn sounds(&self, sound: &[f32]) -> Sounds;
    /// Чей голос в окне.
    fn voice(&self, sound: &[f32]) -> Option<Voice>;
}

/// Три модели: слова, вид звука, голос. Одни и те же на все потоки: каждый поток считает своё
/// окно сам, а веса в памяти лежат один раз.
pub struct Ears {
    words: OfflineRecognizer,
    sounds: AudioTagging,
    voices: SpeakerEmbeddingExtractor,
}

fn text(path: &Path) -> Option<String> {
    Some(path.to_string_lossy().into_owned())
}

impl Ears {
    pub fn open(models: &Models) -> Result<Ears, String> {
        let missing = models.missing();
        if let Some(first) = missing.first() {
            return Err(format!("нет файла модели {}", first.display()));
        }
        let mut config = OfflineRecognizerConfig::default();
        config.model_config.transducer = OfflineTransducerModelConfig {
            encoder: text(&models.encoder()),
            decoder: text(&models.decoder()),
            joiner: text(&models.joiner()),
        };
        config.model_config.tokens = text(&models.tokens());
        config.model_config.model_type = Some("nemo_transducer".into());
        config.model_config.num_threads = 1;
        let words = OfflineRecognizer::create(&config).ok_or("модель слов не открылась")?;
        let sounds = AudioTagging::create(&AudioTaggingConfig {
            model: AudioTaggingModelConfig {
                ced: text(&models.sounds()),
                num_threads: 1,
                ..AudioTaggingModelConfig::default()
            },
            labels: text(&models.sound_names()),
            top_k: TOP,
        })
        .ok_or("модель вида звука не открылась")?;
        let voices = SpeakerEmbeddingExtractor::create(&SpeakerEmbeddingExtractorConfig {
            model: text(&models.voices()),
            num_threads: 1,
            ..SpeakerEmbeddingExtractorConfig::default()
        })
        .ok_or("модель голосов не открылась")?;
        Ok(Ears {
            words,
            sounds,
            voices,
        })
    }
}

impl Listen for Ears {
    fn words(&self, sound: &[f32]) -> Vec<Word> {
        let stream = self.words.create_stream();
        stream.accept_waveform(RATE as i32, sound);
        self.words.decode(&stream);
        let Some(result) = stream.get_result() else {
            return Vec::new();
        };
        join_tokens(&result.tokens, &result.timestamps.unwrap_or_default())
    }

    fn sounds(&self, sound: &[f32]) -> Sounds {
        let stream = self.sounds.create_stream();
        stream.accept_waveform(RATE as i32, sound);
        let mut heard = Sounds::default();
        for event in self.sounds.compute(&stream, TOP) {
            let most = match event.name.as_str() {
                "Speech" => &mut heard.speech,
                "Music" => &mut heard.music,
                "Applause" | "Clapping" => &mut heard.clapping,
                name if SINGING.contains(&name) => &mut heard.singing,
                _ => continue,
            };
            *most = most.max(event.prob);
        }
        heard
    }

    fn voice(&self, sound: &[f32]) -> Option<Voice> {
        let stream = self.voices.create_stream()?;
        stream.accept_waveform(RATE as i32, sound);
        stream.input_finished();
        if !self.voices.is_ready(&stream) {
            return None;
        }
        let voice = self.voices.compute(&stream)?;
        let length = voice.iter().map(|x| x * x).sum::<f32>().sqrt();
        (length > 1e-6).then(|| voice.iter().map(|x| x / length).collect())
    }
}

/// Собрать слова из кусочков, которые выдаёт модель: новое слово начинается с пробела или его знака.
/// Слово кончается на своей последней букве: точку после него модель иногда ставит через секунду.
fn join_tokens(tokens: &[String], times: &[f32]) -> Vec<Word> {
    let mut words: Vec<Word> = Vec::new();
    for (token, time) in tokens.iter().zip(times) {
        let time = f64::from(*time);
        let part = token.trim_start_matches(['▁', ' ']);
        if part.len() < token.len() || words.is_empty() {
            words.push(Word {
                from: time,
                to: time,
                text: part.to_string(),
            });
        } else if let Some(word) = words.last_mut() {
            word.text.push_str(part);
            if part.chars().any(char::is_alphanumeric) {
                word.to = time;
            }
        }
    }
    words.retain(|word| !word.text.is_empty());
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_become_words() {
        let tokens: Vec<String> = ["▁До", "ро", "гие", "▁друзья", ".", "▁"]
            .map(String::from)
            .to_vec();
        let words = join_tokens(&tokens, &[0.5, 0.6, 0.7, 1.0, 1.4, 1.5]);
        let told: Vec<(f64, f64, &str)> = words
            .iter()
            .map(|w| ((w.from * 10.0).round(), (w.to * 10.0).round(), w.text.as_str()))
            .collect();
        assert_eq!(told, [(5.0, 7.0, "Дорогие"), (10.0, 10.0, "друзья.")]);
        assert!(join_tokens(&[], &[]).is_empty());
    }
}
