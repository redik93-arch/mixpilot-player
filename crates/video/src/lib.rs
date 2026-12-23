//! Видео урока для окон MixPilot. Видео в уроке ничего не решает само: оно идёт за часами плеера,
//! как `<video>` на странице ученика, — показывает кадр, который должен быть на экране сейчас.
//!
//! Кадры даёт [`Source`]: в Windows это Media Foundation, на Mac — AVFoundation ([`open`]), в тестах —
//! сам тест.
//! [`Player`] держит источник в своём потоке, расшифровывает кадры чуть впереди часов и
//! перематывает источник, когда часы прыгнули.

pub mod mp4;
mod player;
pub mod yuv;

#[cfg(target_os = "macos")]
mod av;
#[cfg(windows)]
mod mf;

pub use player::{Player, State};

/// Кадр видео, готовый к показу.
#[derive(Clone, PartialEq)]
pub struct Frame {
    /// Время кадра в видео, с.
    pub time: f64,
    pub width: u32,
    pub height: u32,
    /// Точки RGBA построчно сверху вниз, без промежутков между строками.
    pub rgba: Vec<u8>,
}

impl std::fmt::Debug for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Frame({:.3} с, {}×{})", self.time, self.width, self.height)
    }
}

/// Откуда кадры. Источник живёт в потоке [`Player`] и создаётся там же.
pub trait Source {
    /// Размер кадра, точки.
    fn size(&self) -> (u32, u32);
    /// Длина видео, с, если известна.
    fn duration(&self) -> Option<f64>;
    /// Перейти к `time`. Следующий кадр может быть раньше `time`: с ближайшего ключевого кадра.
    fn seek(&mut self, time: f64) -> Result<(), String>;
    /// Следующий кадр по порядку показа; `None` — видео кончилось.
    fn next(&mut self) -> Result<Option<Frame>, String>;
}

/// Самый большой кадр, который нужен окну: крупнее кадр уменьшает декодер, а не окно.
pub const LARGEST: (u32, u32) = (1280, 720);

/// Системный декодер читает видео только из файла на этом компьютере, а не по адресу `http://`.
pub const FILES_ONLY: bool = cfg!(target_os = "macos");

/// Открыть видео системным декодером: файл или, где можно ([`FILES_ONLY`]), адрес `http://`.
/// `timeline` — время кадров по заголовку MP4 ([`mp4::timeline`]): по нему время кадров
/// выравнивается с браузером.
#[cfg(any(windows, target_os = "macos"))]
pub fn open(url: &str, timeline: Option<mp4::Timeline>) -> Result<Box<dyn Source>, String> {
    #[cfg(windows)]
    let source = mf::MfSource::open(url, LARGEST)?;
    #[cfg(target_os = "macos")]
    let source = av::AvSource::open(url, LARGEST)?;
    Ok(Box::new(Aligned::new(Box::new(source), timeline)?))
}

/// Открыть видео: на остальных системах своего декодера нет.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn open(_url: &str, _timeline: Option<mp4::Timeline>) -> Result<Box<dyn Source>, String> {
    Err("видео в окне показывают только Windows и macOS".into())
}

/// Строка точек, как её отдаёт системный декодер (BGRA), — в RGBA. Прозрачности у видео нет.
#[cfg(any(windows, target_os = "macos"))]
fn rgba_from_bgra(rgba: &mut [u8], bgra: &[u8]) {
    for (to, from) in rgba.chunks_exact_mut(4).zip(bgra.chunks_exact(4)) {
        to.copy_from_slice(&[from[2], from[1], from[0], 255]);
    }
}

/// Источник, у которого время кадров — как у браузера: если декодер не сдвинул кадры по списку
/// правок MP4, сдвигает их сам. Сделал ли декодер сдвиг, видно по первому кадру.
pub struct Aligned {
    inner: Box<dyn Source>,
    /// Сколько прибавить ко времени кадров декодера, с.
    correction: f64,
    /// Первый кадр, прочитанный, чтобы узнать поправку.
    first: Option<Frame>,
}

impl Aligned {
    pub fn new(mut inner: Box<dyn Source>, timeline: Option<mp4::Timeline>) -> Result<Aligned, String> {
        let first = inner.next()?;
        let correction = match (&first, timeline) {
            (Some(frame), Some(timeline)) => timeline.correction(frame.time),
            _ => 0.0,
        };
        let first = first.map(|mut frame| {
            frame.time += correction;
            frame
        });
        Ok(Aligned {
            inner,
            correction,
            first,
        })
    }

    /// Сколько прибавляется ко времени кадров декодера, с.
    pub fn correction(&self) -> f64 {
        self.correction
    }
}

impl Source for Aligned {
    fn size(&self) -> (u32, u32) {
        self.first
            .as_ref()
            .map(|frame| (frame.width, frame.height))
            .unwrap_or_else(|| self.inner.size())
    }

    fn duration(&self) -> Option<f64> {
        self.inner.duration()
    }

    fn seek(&mut self, time: f64) -> Result<(), String> {
        self.first = None;
        self.inner.seek(time - self.correction)
    }

    fn next(&mut self) -> Result<Option<Frame>, String> {
        if let Some(frame) = self.first.take() {
            return Ok(Some(frame));
        }
        Ok(self.inner.next()?.map(|mut frame| {
            frame.time += self.correction;
            frame
        }))
    }
}

/// Размер кадра, уменьшенного до `largest` с теми же пропорциями; стороны чётные.
pub fn fit(size: (u32, u32), largest: (u32, u32)) -> (u32, u32) {
    let (w, h) = (f64::from(size.0), f64::from(size.1));
    let scale = (f64::from(largest.0) / w).min(f64::from(largest.1) / h);
    if scale >= 1.0 || w == 0.0 || h == 0.0 {
        return size;
    }
    let even = |v: f64| ((v / 2.0).round() as u32 * 2).max(2);
    (even(w * scale), even(h * scale))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_picture_shrinks_keeping_its_shape() {
        assert_eq!(fit((1920, 1080), LARGEST), (1280, 720));
        assert_eq!(fit((3840, 2160), LARGEST), (1280, 720));
        assert_eq!(fit((1440, 1080), LARGEST), (960, 720));
        assert_eq!(fit((640, 360), LARGEST), (640, 360), "мелкий кадр не растёт");
        assert_eq!(fit((1920, 800), LARGEST), (1280, 534));
    }
}
