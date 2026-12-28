//! Общие заготовки тестов редактора: папка на диске, записи с известным звуком, редактор со
//! звуковой картой, роль которой играет сам тест.
#![allow(dead_code)]

pub mod field;
pub mod mic;
pub mod room;
pub mod site;
pub mod window;

use mixpilot_editor::editor::{Editor, Happened};
use mixpilot_editor::probe;
use mixpilot_editor_audio::playback::AudioCallback;
use mixpilot_editor_audio::{clock, Output, Player, SampleFormat, WavWriter};
use mixpilot_editor_core::{file, Action, FadeShape, Project, Session, Time};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Частота звуковой карты в тестах.
pub const RATE: u32 = 48_000;
/// Блок звуковой карты: 10 мс.
const CARD_BLOCK: usize = 480;

/// Пустая папка для одного теста. Путь к ней полный, с диском: редактор сам приводит пути к
/// такому виду, и тесты сравнивают их как есть. (Когда тесты для Windows идут под Wine, папка
/// сборки названа по-линуксовски, без диска.)
/// Тема, в которой тесты снимают окно: `MIXPILOT_THEME=light` или `dark`; без переменной —
/// тёмная, как раньше.
pub fn test_theme() -> mixpilot_editor::theme::Choice {
    std::env::var("MIXPILOT_THEME")
        .ok()
        .map(|word| mixpilot_editor::theme::Choice::from_word(word.trim()))
        .unwrap_or(mixpilot_editor::theme::Choice::Dark)
}

/// Та же тема для помощника тестов: окно создаётся раньше, чем он ставит свою.
pub fn harness_theme() -> egui::Theme {
    if test_theme() == mixpilot_editor::theme::Choice::Light {
        egui::Theme::Light
    } else {
        egui::Theme::Dark
    }
}

pub fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("editor").join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    std::path::absolute(&dir).unwrap()
}

/// Пробная запись в одном из форматов: одна и та же секунда звука, см. `crates/ffmpeg/tests/fixtures`.
pub fn fixture(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ffmpeg/tests/fixtures");
    std::path::absolute(folder.join(name)).unwrap()
}

pub fn secs(s: f64) -> Time {
    Time::from_secs_f64(s)
}

/// Записать файл WAV: тон длиной `seconds` секунд.
pub fn tone(path: &Path, rate: u32, channels: u16, seconds: f64) {
    let frames = (rate as f64 * seconds).round() as usize;
    let mut samples = Vec::with_capacity(frames * channels as usize);
    for n in 0..frames {
        let t = n as f64 / rate as f64;
        // громкость ходит, чтобы на снимках волна была видна как волна
        let sample =
            0.6 * (2.0 * std::f64::consts::PI * 220.0 * t).sin() * (0.3 + 0.7 * (t * 3.0).sin().abs());
        for channel in 0..channels {
            samples.push(if channel == 0 {
                sample as f32
            } else {
                (sample * 0.7) as f32
            });
        }
    }
    let mut writer = WavWriter::create(path, rate, channels, SampleFormat::Pcm16).unwrap();
    writer.write(&samples).unwrap();
    assert_eq!(writer.finish().unwrap(), frames as u64);
}

/// Записать стереофайл WAV с ровным тоном, пик `peak_db` дБFS. Сэмплы ложатся в файл как есть
/// (32 бита с плавающей точкой), поэтому громкость и пик такой записи известны заранее.
pub fn steady_tone(path: &Path, rate: u32, seconds: f64, freq: f64, peak_db: f64) {
    let amp = 10f64.powf(peak_db / 20.0);
    let frames = (rate as f64 * seconds).round() as usize;
    let mut samples = Vec::with_capacity(frames * 2);
    for n in 0..frames {
        let value = (amp * (2.0 * std::f64::consts::PI * freq * n as f64 / rate as f64).sin()) as f32;
        samples.extend_from_slice(&[value, value]);
    }
    let mut writer = WavWriter::create(path, rate, 2, SampleFormat::Float32).unwrap();
    writer.write(&samples).unwrap();
    assert_eq!(writer.finish().unwrap(), frames as u64);
}

/// Записать в папку пробного урока решение преподавателя, мимо окна: от записи оставлено с
/// `from` по `to` секунд, элемент подвинут к началу проекта, в начале фейд 0,2 с, в конце плавный
/// 0,5 с, на первой секунде маркер «начало». Возвращает проект решения.
pub fn write_solution(lesson_dir: &Path, from: f64, to: f64) -> Project {
    let mut session = Session::new(Project::new(probe::RATE));
    let mut apply = |action: Action| {
        let text = format!("{action:?}");
        session.apply(action).unwrap_or_else(|e| panic!("{text}: {e}"))
    };
    let material = lesson_dir.join("media").join("talk.wav");
    let item = apply(Action::ImportFile {
        path: material.to_string_lossy().into_owned(),
        sample_rate: probe::RATE,
        channels: 2,
        frames: u64::from(probe::RATE * probe::SECONDS),
        track: None,
        pos: Time::ZERO,
    })
    .items[0];
    apply(Action::TrimStart { item, to: secs(from) });
    apply(Action::TrimEnd { item, to: secs(to) });
    apply(Action::Move {
        items: vec![item],
        delta: secs(-from),
        track_delta: 0,
    });
    apply(Action::SetFadeIn {
        item,
        len: secs(0.2),
        shape: FadeShape::Linear,
    });
    apply(Action::SetFadeOut {
        item,
        len: secs(0.5),
        shape: FadeShape::Smooth,
    });
    apply(Action::AddMarker {
        pos: secs(1.0),
        name: "начало".into(),
    });
    let project = session.project().clone();
    file::save(&lesson_dir.join("reference.mixproj"), &project).unwrap();
    project
}

/// Звуковая карта теста: забирает звук у плеера тогда и столько, сколько скажет тест. Поэтому
/// место воспроизведения в тестах известно точно, до кадра.
pub struct Card {
    callback: AudioCallback,
    /// Самый громкий сэмпл из тех, что пришли за последний вызов `play`.
    pub peak: f32,
}

impl Card {
    /// Дождаться, пока последняя команда плееру (пуск, стоп, перескок) дойдёт до карты.
    pub fn settle(&mut self, player: &Player) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            self.callback.fill(&mut [], 2);
            if player.settled() {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "команда не дошла до карты за 10 секунд"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Дождаться первого звука после пуска. Эффекты дорожки (ревербератор, шумоподавление) в
    /// отладочной сборке разгоняются заметную долю секунды, дольше, чем `play` ждёт звука, пока не
    /// решит, что проект кончился.
    pub fn wait_for_sound(&mut self, player: &Player) {
        self.settle(player);
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.callback.queued() == 0 {
            assert!(Instant::now() < deadline, "звук не пришёл за 10 секунд");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// «Проиграть» `frames` кадров. Возвращает, сколько их пришло на самом деле: меньше, если
    /// проект кончился раньше.
    pub fn play(&mut self, player: &Player, frames: usize) -> usize {
        self.play_heard_at(player, frames, clock::now())
    }

    /// То же, а первый кадр слышен в момент `heard_at` по общим часам звука.
    pub fn play_heard_at(&mut self, player: &Player, frames: usize, heard_at: u64) -> usize {
        self.settle(player);
        self.peak = 0.0;
        let mut block = vec![0.0f32; CARD_BLOCK * 2];
        let mut got = 0;
        let mut last = Instant::now();
        while got < frames {
            let want = (frames - got).min(CARD_BLOCK);
            let ready = self.callback.queued().min(want);
            if ready < want && last.elapsed() < Duration::from_millis(400) {
                // поток сведения ещё готовит звук; настоящая карта получила бы здесь тишину
                std::thread::sleep(Duration::from_millis(1));
                continue;
            }
            if ready == 0 {
                // звука нет уже давно: проект кончился
                break;
            }
            let at = heard_at + clock::frames_nanos(got as u64, player.rate());
            got += self.callback.fill_heard_at(&mut block[..ready * 2], 2, at);
            self.peak = block[..ready * 2]
                .iter()
                .fold(self.peak, |peak, sample| peak.max(sample.abs()));
            last = Instant::now();
        }
        // пустой блок: карта сообщает, до какого кадра она дошла
        self.callback.fill(&mut [], 2);
        got
    }
}

impl Card {
    /// Забрать у карты звук, который программа только что пустила: `frames` кадров, первый слышен в
    /// момент `heard_at`. Возвращает его левый канал. Плеера, который его играет, тест не видит.
    pub fn listen(&mut self, frames: usize, heard_at: u64) -> Vec<f32> {
        let mut heard = Vec::with_capacity(frames);
        let mut block = vec![0.0f32; CARD_BLOCK * 2];
        let deadline = Instant::now() + Duration::from_secs(20);
        while heard.len() < frames {
            // пустой блок: карта забирает команды плеера
            self.callback.fill(&mut [], 2);
            let ready = self.callback.queued().min(frames - heard.len()).min(CARD_BLOCK);
            if ready == 0 {
                assert!(Instant::now() < deadline, "звук не пришёл за 20 секунд");
                std::thread::sleep(Duration::from_millis(1));
                continue;
            }
            let at = heard_at + clock::frames_nanos(heard.len() as u64, RATE);
            let got = self.callback.fill_heard_at(&mut block[..ready * 2], 2, at);
            heard.extend(block[..got * 2].iter().step_by(2));
        }
        heard
    }
}

/// Редактор с пустым проектом и карта, в которую он играет.
pub fn editor() -> (Editor, Card) {
    let (player, callback) = Player::new(RATE);
    (Editor::new(player), Card { callback, peak: 0.0 })
}

/// Рубильник карты из `plugged`: записанная в него причина — поломка карты.
pub type Fault = Arc<Mutex<Option<String>>>;

/// Выход на карту, которую тест может «выдернуть».
struct Plug {
    name: String,
    fault: Fault,
}

impl Output for Plug {
    fn name(&self) -> &str {
        &self.name
    }

    fn rate(&self) -> u32 {
        RATE
    }

    fn problem(&self) -> Option<String> {
        self.fault.lock().unwrap().clone()
    }
}

/// Плеер на звуковой карте с именем `name`. Звук у него забирает возвращённая карта теста, а
/// рубильник эту карту ломает.
pub fn plugged(name: &str) -> (Player, Card, Fault) {
    let fault = Fault::default();
    let mut taken = None;
    let player = Player::with_output(RATE, |callback| {
        taken = Some(callback);
        Ok(Box::new(Plug {
            name: name.to_string(),
            fault: fault.clone(),
        }))
    });
    let callback = taken.expect("карта теста открывается всегда");
    (player, Card { callback, peak: 0.0 }, fault)
}

/// Плеер, у которого настоящая карта не открылась по причине `why`: работает «карта без звука».
pub fn cardless(why: &str) -> Player {
    Player::with_output(RATE, |_| Err(why.to_string()))
}

/// Плеер для тестов окна, где звук никто не слушает: карта просто не приходит за звуком.
pub fn deaf_player() -> Player {
    Player::new(RATE).0
}

/// Что случилось в редакторе. Волны записей рисуются сами по себе, и готовы они могут быть когда угодно.
pub fn happened(editor: &mut Editor) -> Vec<Happened> {
    let mut happened = editor.take_happened();
    happened.retain(|what| !matches!(what, Happened::Drawn(_)));
    happened
}

/// Вызывать `tick`, как это делает экран, пока условие не выполнится.
pub fn wait(editor: &mut Editor, what: &str, mut done: impl FnMut(&Editor) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        editor.tick();
        if done(editor) {
            return;
        }
        assert!(Instant::now() < deadline, "не дождались: {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}
