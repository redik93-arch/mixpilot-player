//! Входы для тестов: микрофон, звук которого подаёт сам тест.

use mixpilot_editor_audio::clock::frames_nanos;
use mixpilot_editor_audio::{Access, Input, InputCallback, InputDevice, InputError, Inputs};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Блок, которым вход присылает звук: 10 мс на 48 кГц.
const BLOCK: usize = 480;

struct State {
    devices: Vec<InputDevice>,
    /// На какой частоте и со сколькими каналами открываются входы.
    rate: u32,
    channels: u16,
    /// Чем вход отвечает вместо того, чтобы открыться.
    refusal: Option<InputError>,
    /// Вход открывается, но ответа пока нет.
    slow: bool,
    access: Access,
    /// Сколько раз программа просила систему спросить человека.
    asked: usize,
    /// Какие входы просили открыть, по порядку.
    opened: Vec<Option<String>>,
    /// Обработчик входа, открытого последним.
    callback: Option<InputCallback>,
    /// Закрытие входа видно по счётчику `open`, но конца записи с ним ждут дольше.
    counted: bool,
}

/// Входы системы, роль которой играет тест.
pub struct Mic {
    state: Mutex<State>,
    open: Arc<AtomicUsize>,
}

/// Устройство открытого входа: пока оно живо, вход открыт.
struct Plug(Arc<AtomicUsize>);

impl Drop for Plug {
    fn drop(&mut self) {
        self.0.fetch_sub(1, SeqCst);
    }
}

pub fn device(id: &str, name: &str, channels: u16, default: bool) -> InputDevice {
    InputDevice {
        id: id.into(),
        name: name.into(),
        channels,
        default,
    }
}

impl Mic {
    /// Два входа: микрофон ноутбука, который выбран в системе, и звуковая карта. Открываются они
    /// на частоте `rate` с `channels` каналами.
    pub fn new(rate: u32, channels: u16) -> Arc<Mic> {
        Arc::new(Mic {
            state: Mutex::new(State {
                devices: vec![
                    device("laptop", "Микрофон ноутбука", channels, true),
                    device("card", "Звуковая карта", channels, false),
                ],
                rate,
                channels,
                refusal: None,
                slow: false,
                access: Access::Granted,
                asked: 0,
                opened: Vec::new(),
                callback: None,
                counted: false,
            }),
            open: Arc::default(),
        })
    }

    pub fn plug_in(&self, devices: Vec<InputDevice>) {
        self.state.lock().unwrap().devices = devices;
    }

    /// Дальше вход открывается с другой частотой и другим числом каналов.
    pub fn switch(&self, rate: u32, channels: u16) {
        let mut state = self.state.lock().unwrap();
        (state.rate, state.channels) = (rate, channels);
    }

    /// Вход не открывается: `None` — снова открывается.
    pub fn refuse(&self, why: Option<InputError>) {
        self.state.lock().unwrap().refusal = why;
    }

    /// Драйвер думает: вход откроется, только когда это снимут.
    pub fn stall(&self, on: bool) {
        self.state.lock().unwrap().slow = on;
    }

    pub fn permit(&self, access: Access) {
        self.state.lock().unwrap().access = access;
    }

    /// Считать открытые входы.
    pub fn count(&self) {
        self.state.lock().unwrap().counted = true;
    }

    /// Сколько входов открыто сейчас.
    pub fn open_now(&self) -> usize {
        self.open.load(SeqCst)
    }

    pub fn asked(&self) -> usize {
        self.state.lock().unwrap().asked
    }

    pub fn opened(&self) -> Vec<Option<String>> {
        self.state.lock().unwrap().opened.clone()
    }

    /// Вход прислал звук (кадры подряд), первый кадр которого записан в момент `captured`.
    /// Возвращает, когда кончился последний.
    pub fn say(&self, samples: &[f32], captured: u64) -> u64 {
        let mut state = self.state.lock().unwrap();
        let (rate, channels) = (state.rate, usize::from(state.channels));
        let callback = state.callback.as_mut().expect("вход открыт");
        let mut frames = 0;
        for block in samples.chunks(BLOCK * channels) {
            callback.feed(block, captured + frames_nanos(frames, rate));
            frames += (block.len() / channels) as u64;
        }
        captured + frames_nanos(frames, rate)
    }

    /// Вход отключили.
    pub fn unplug(&self) {
        let state = self.state.lock().unwrap();
        let callback = state.callback.as_ref().expect("вход открыт");
        callback.troubles().fail(InputError::Gone);
    }
}

impl Inputs for Mic {
    fn devices(&self) -> Result<Vec<InputDevice>, InputError> {
        Ok(self.state.lock().unwrap().devices.clone())
    }

    fn open(&self, id: Option<&str>) -> Result<Input, InputError> {
        self.state.lock().unwrap().opened.push(id.map(str::to_string));
        while self.state.lock().unwrap().slow {
            std::thread::sleep(Duration::from_millis(1));
        }
        let mut state = self.state.lock().unwrap();
        if let Some(why) = &state.refusal {
            return Err(why.clone());
        }
        let chosen = |device: &&InputDevice| match id {
            Some(id) => device.id == id,
            None => device.default,
        };
        let missing = if id.is_some() {
            InputError::Gone
        } else {
            InputError::Missing
        };
        let name = match state.devices.iter().find(chosen) {
            Some(device) => device.name.clone(),
            None => return Err(missing),
        };
        let (mut input, callback) = Input::new(&name, state.rate, state.channels);
        if state.counted {
            self.open.fetch_add(1, SeqCst);
            input.attach(Box::new(Plug(self.open.clone())));
        }
        state.callback = Some(callback);
        Ok(input)
    }

    fn access(&self) -> Access {
        self.state.lock().unwrap().access
    }

    fn ask(&self) {
        self.state.lock().unwrap().asked += 1;
    }
}
