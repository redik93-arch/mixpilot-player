//! Чат с ИИ в настоящей Studio: сайт MChat от имени вошедшего человека, слух и папка данных.

use crate::chat::hearing::{Helper, Progress};
use crate::chat::World;
use mixpilot_mchat::cloud::Cloud;
use mixpilot_mchat::ears::Ears;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

pub(super) struct Site {
    cloud: Arc<Cloud>,
    helper: Helper,
    data: PathBuf,
}

impl Site {
    pub fn new(cloud: Arc<Cloud>, data: PathBuf) -> Site {
        Site {
            cloud,
            helper: Helper::here(&|name| std::env::var(name).ok()),
            data,
        }
    }
}

impl World for Site {
    fn step(&self, record: &Value, stop: &Arc<AtomicBool>, on: &mut dyn FnMut(Value)) -> Result<(), String> {
        self.cloud.agent()(record, stop, on)
    }

    fn ears(&self) -> Ears {
        self.cloud.ears()
    }

    fn download_ears(&self) {
        self.cloud.download_ears();
    }

    fn stop_ears(&self) {
        self.cloud.stop_ears();
    }

    fn listen(
        &self,
        wav: &Path,
        out: &Path,
        stop: &AtomicBool,
        on: &mut dyn FnMut(Progress),
    ) -> Result<(), String> {
        self.helper.listen(&self.cloud.ears_dir(), wav, out, stop, on)
    }

    fn home(&self) -> PathBuf {
        self.data.clone()
    }

    fn note(&self, code: &str, data: Value) {
        self.cloud.journal().event(code, data);
        // правку или просьбу человек сразу идёт смотреть в MChat
        self.cloud.journal_soon();
    }

    fn keeps_words(&self) -> bool {
        self.cloud.words_kept()
    }
}
