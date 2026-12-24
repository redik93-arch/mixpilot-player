//! Файлы моделей.
//!
//! Модели готовые, свободные, обучены не нами. Studio скачивает их один раз в папку данных и
//! называет эту папку ключом `--models`.

use std::path::{Path, PathBuf};

/// Папка с файлами моделей.
#[derive(Debug, Clone)]
pub struct Models {
    dir: PathBuf,
}

impl Models {
    pub fn new(dir: &Path) -> Models {
        Models {
            dir: dir.to_path_buf(),
        }
    }

    /// Слова: GigaAM v4 с пунктуацией (Сбер, MIT).
    pub fn encoder(&self) -> PathBuf {
        self.dir.join("words-encoder.onnx")
    }

    pub fn decoder(&self) -> PathBuf {
        self.dir.join("words-decoder.onnx")
    }

    pub fn joiner(&self) -> PathBuf {
        self.dir.join("words-joiner.onnx")
    }

    pub fn tokens(&self) -> PathBuf {
        self.dir.join("words-tokens.txt")
    }

    /// Вид звука: CED-mini (Xiaomi, Apache-2.0).
    pub fn sounds(&self) -> PathBuf {
        self.dir.join("sounds.onnx")
    }

    pub fn sound_names(&self) -> PathBuf {
        self.dir.join("sounds-names.csv")
    }

    /// Голос: CAM++ из 3D-Speaker (Alibaba).
    pub fn voices(&self) -> PathBuf {
        self.dir.join("voices.onnx")
    }

    /// Все файлы.
    pub fn files(&self) -> Vec<PathBuf> {
        vec![
            self.encoder(),
            self.decoder(),
            self.joiner(),
            self.tokens(),
            self.sounds(),
            self.sound_names(),
            self.voices(),
        ]
    }

    /// Каких файлов нет.
    pub fn missing(&self) -> Vec<PathBuf> {
        self.files().into_iter().filter(|file| !file.is_file()).collect()
    }
}
