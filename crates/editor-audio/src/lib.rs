//! Звук редактора MixPilot.
//!
//! - `wav` — записи на диске: чтение с любого места без загрузки в память, запись готового файла;
//! - `peaks` — волна записи для ленты;
//! - `spectrogram` — спектрограмма записи для ленты: какие частоты где звучат;
//! - `resample` — пересчёт частоты дискретизации;
//! - `mix` — сведение проекта в стерео: одно и то же для воспроизведения и для файла;
//! - `render` — готовый файл;
//! - `measure` — измерение записи или готового файла: пики, громкость, тишина по краям, щелчки,
//!   гул, звон, полоса речи;
//! - `fft` — быстрое преобразование Фурье;
//! - `fx` — эффекты дорожек и мастера в звуке: эквалайзер, шумоподавление по отпечатку, гейт и
//!   цепочка, которая связывает все эффекты;
//! - `dynamics` — компрессор, де-эссер и лимитер;
//! - `reverb` — ревербератор: комната, зал и пластина;
//! - `playback` — воспроизведение: звук считается заранее в своём потоке, звуковая карта только
//!   забирает готовое;
//! - `output` — выход на звуковую карту;
//! - `input` — вход звуковой карты: микрофон, инструмент, пульт;
//! - `record` — запись со входа в файлы;
//! - `clock` — общие часы входа и выхода: по ним запись ложится под музыку;
//! - `delay` — задержка записи, о которой система не говорит: сигнал для её измерения и его поиск.
//!
//! Всё, кроме самих входа и выхода звуковой карты, работает и проверяется на любой системе.

pub mod clock;
pub mod delay;
pub mod dynamics;
pub mod fft;
pub mod fx;
pub mod input;
pub mod measure;
pub mod mix;
pub mod output;
pub mod peaks;
pub mod playback;
pub mod record;
pub mod render;
pub mod resample;
pub mod reverb;
pub mod spectrogram;
pub mod wav;

pub use dynamics::{
    deesser_listen_hz, deesser_reduction_db, deesser_response_db, limiter_ahead, FxMeter, LIMITER_AHEAD_MS,
    METER_SILENT_DB,
};
pub use fx::{
    equalizer_response, learn_noise, noise_profile, noise_window, Chain, Coefficients, NoiseLearner,
};
pub use input::{Access, Input, InputCallback, InputDevice, InputError, InputTroubles, Inputs, SystemInputs};
pub use measure::{measure_file, Measure, MeasureOptions, Meter, Ring};
pub use mix::{
    db_to_gain, item_peak, Levels, Library, Mixer, SourceBank, Unopened, METER_EFFECTS, METER_MASTER_EFFECTS,
    METER_TRACKS,
};
pub use peaks::{MinMax, Peaks};
pub use playback::{Cue, Output, Player, PlayerState};
pub use record::{Recorded, RecordedFile, Recording, Take, TakeError};
pub use render::{render_to_file, RenderError, RenderReport, RenderSpec};
pub use reverb::reverb_top_decay;
pub use spectrogram::Spectrogram;
pub use wav::{SampleFormat, WavError, WavFile, WavInfo, WavWriter};
