//! Сведение проекта в звук.
//!
//! Один и тот же расчёт служит и воспроизведению, и готовому файлу: по снимку проекта и номеру
//! кадра он отдаёт стерео на нужной частоте. Расчёт ничего не помнит между вызовами, поэтому
//! любой кусок проекта можно посчитать отдельно и получить те же сэмплы.
//!
//! Когда запись и выход на одной частоте, а элемент стоит на границе кадра, сэмплы записи идут в
//! выход без пересчёта: при громкости 0 дБ это те же числа, что лежат в файле.

use crate::resample::Kernel;
use crate::wav::WavFile;
use mixpilot_editor_core::{Item, Project, SourceId, Track, TICKS_PER_SECOND};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

/// Громкость в децибелах как множитель. Ниже −150 дБ — тишина.
pub fn db_to_gain(db: f32) -> f32 {
    if db <= -150.0 {
        0.0
    } else {
        10f32.powf(db / 20.0)
    }
}

/// Открытые записи проекта.
#[derive(Default, Clone)]
pub struct SourceBank {
    files: HashMap<SourceId, Arc<WavFile>>,
}

impl SourceBank {
    pub fn insert(&mut self, id: SourceId, file: Arc<WavFile>) {
        self.files.insert(id, file);
    }

    pub fn get(&self, id: SourceId) -> Option<&Arc<WavFile>> {
        self.files.get(&id)
    }
}

/// Все записи, которые редактор открывал: файл открывается один раз, сколько бы проектов и
/// элементов на него ни ссылалось.
#[derive(Default)]
pub struct Library {
    files: HashMap<String, Result<Arc<WavFile>, String>>,
}

impl Library {
    /// Открыть запись или вернуть уже открытую. Ошибка запоминается: файл, которого нет, не
    /// ищется на диске при каждой перерисовке.
    pub fn open(&mut self, path: &str) -> Result<Arc<WavFile>, String> {
        self.files
            .entry(path.to_string())
            .or_insert_with(|| {
                WavFile::open(Path::new(path))
                    .map(Arc::new)
                    .map_err(|e| e.to_string())
            })
            .clone()
    }

    /// Забыть запись: следующий `open` прочитает файл заново.
    pub fn forget(&mut self, path: &str) {
        self.files.remove(path);
    }

    /// Записи проекта. Те, что не открылись, в набор не попадают и звучат тишиной; их список
    /// с причинами идёт вторым значением.
    pub fn bank(&mut self, project: &Project) -> (SourceBank, Vec<(SourceId, String)>) {
        let mut bank = SourceBank::default();
        let mut problems = Vec::new();
        for source in &project.sources {
            match self.open(&source.path) {
                Ok(file) => bank.insert(source.id, file),
                Err(why) => problems.push((source.id, why)),
            }
        }
        (bank, problems)
    }
}

pub struct Mixer {
    rate: u32,
    /// Кусок записи, из которого считается текущий блок.
    source_buf: Vec<f32>,
    bytes: Vec<u8>,
}

impl Mixer {
    /// Сведение на частоте `rate`.
    pub fn new(rate: u32) -> Mixer {
        Mixer {
            rate: rate.max(1),
            source_buf: Vec::new(),
            bytes: Vec::new(),
        }
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Посчитать стерео начиная с кадра `start` (кадр 0 — начало проекта). `out` — пары
    /// «левый, правый»; прежнее содержимое затирается. Всё сведённое проходит через мастер: его
    /// громкость входит в громкость каждой дорожки, а заглушённый мастер даёт тишину.
    pub fn render(&mut self, project: &Project, bank: &SourceBank, start: i64, out: &mut [f32]) {
        out.fill(0.0);
        let frames = (out.len() / 2) as i64;
        if frames == 0 || project.master.mute {
            return;
        }
        // мастер на 0 дБ — ровно единица: нетронутые куски записи по-прежнему идут бит в бит
        let master = db_to_gain(project.master.gain_db);
        let any_solo = project.tracks.iter().any(|t| t.solo);
        for track in &project.tracks {
            if track.mute || (any_solo && !track.solo) {
                continue;
            }
            let gain = db_to_gain(track.gain_db) * master;
            if gain == 0.0 {
                continue;
            }
            for item in &track.items {
                if item.mute {
                    continue;
                }
                let first = item.pos.to_frames_ceil(self.rate).max(start);
                let end = item.end().to_frames_ceil(self.rate).min(start + frames);
                if first >= end {
                    continue;
                }
                let Some(file) = bank.get(item.source) else {
                    continue;
                };
                let slice = &mut out[((first - start) * 2) as usize..((end - start) * 2) as usize];
                self.add_item(track, item, file, gain, first, slice);
            }
        }
    }

    /// Добавить в `out` звук элемента на кадрах выхода начиная с `first`.
    fn add_item(
        &mut self,
        track: &Track,
        item: &Item,
        file: &WavFile,
        track_gain: f32,
        first: i64,
        out: &mut [f32],
    ) {
        let info = file.info();
        let channels = info.channels as usize;
        let count = out.len() / 2;
        let rate = self.rate as i128;
        let source_rate = info.sample_rate as i128;
        let tps = TICKS_PER_SECOND as i128;

        // место в записи для кадра выхода k: p(k) = ((offset − pos)·Fs·R + k·T·Fs) / (T·R), в кадрах записи
        let den = tps * rate;
        let num = (item.offset.0 as i128 - item.pos.0 as i128) * source_rate * rate
            + first as i128 * tps * source_rate;
        let whole = num.div_euclid(den);
        let frac = num.rem_euclid(den);

        // панорама как баланс: по центру оба канала в полную силу
        let left_gain = track_gain * (1.0 - track.pan).clamp(0.0, 1.0);
        let right_gain = track_gain * (1.0 + track.pan).clamp(0.0, 1.0);
        let item_gain = db_to_gain(item.gain_db);

        // Громкость от фейдов. Кадры, на которые фейды не попадают, отсекаются по номеру; на
        // остальных время от начала элемента считается целыми тиками по номеру кадра, а не
        // накоплением шага: блок можно начать с любого кадра и получить те же значения.
        let fade_in_until = (item.pos + item.fade_in.len).to_frames_ceil(self.rate);
        let fade_out_from = if item.fade_out.len.is_zero() {
            i64::MAX
        } else {
            (item.end() - item.fade_out.len).to_frames_ceil(self.rate)
        };
        let pos_ticks = item.pos.0 as i128;
        let len = item.len.0 as f64;
        let (fade_in, fade_out) = (item.fade_in.len.0 as f64, item.fade_out.len.0 as f64);
        let envelope = |k: usize| -> f32 {
            let n = first + k as i64;
            if n >= fade_in_until && n < fade_out_from {
                return 1.0;
            }
            let rel = ((n as i128 * tps).div_euclid(rate) - pos_ticks) as f64;
            let mut g = 1.0f64;
            if n < fade_in_until {
                g *= item.fade_in.shape.gain(rel / fade_in);
            }
            if n >= fade_out_from {
                g *= item.fade_out.shape.gain((len - rel) / fade_out);
            }
            g as f32
        };

        let exact = source_rate == rate && frac == 0;
        if exact {
            // без пересчёта: кадры записи идут в выход как есть
            self.source_buf.resize(count * channels, 0.0);
            let from = whole.max(0);
            let skip = (from - whole).min(count as i128) as usize;
            self.source_buf[..skip * channels].fill(0.0);
            if skip < count
                && file
                    .read(
                        from as u64,
                        &mut self.source_buf[skip * channels..],
                        &mut self.bytes,
                    )
                    .is_err()
            {
                self.source_buf.fill(0.0);
            }
            let right = if channels > 1 { 1 } else { 0 };
            for (k, (frame, source)) in out
                .chunks_exact_mut(2)
                .zip(self.source_buf.chunks_exact(channels))
                .enumerate()
            {
                let g = item_gain * envelope(k);
                let (l, r) = item.channels.route(source[0], source[right]);
                frame[0] += l * g * left_gain;
                frame[1] += r * g * right_gain;
            }
            return;
        }

        // с пересчётом: читаем кусок записи с запасом на длину фильтра и считаем значения между
        // сэмплами. Место в записи идёт целыми числами (кадр и остаток от деления), поэтому оно
        // не зависит от того, с какого кадра начат блок.
        let kernel = Kernel::new(info.sample_rate, self.rate);
        let reach = kernel.reach() as i128;
        let step_num = tps * source_rate;
        let (step_whole, step_frac) = (step_num.div_euclid(den), step_num.rem_euclid(den));
        let last_whole = (num + (count as i128 - 1) * step_num).div_euclid(den);
        let read_from = (whole - reach).max(0);
        let read_to = (last_whole + reach + 2).min(info.frames as i128);
        if read_to <= read_from {
            return;
        }
        self.source_buf
            .resize((read_to - read_from) as usize * channels, 0.0);
        if file
            .read(read_from as u64, &mut self.source_buf, &mut self.bytes)
            .is_err()
        {
            return;
        }
        let (mut at, mut rest) = (whole, frac);
        for (k, frame) in out.chunks_exact_mut(2).enumerate() {
            let [l, r] = kernel.frame(
                &self.source_buf,
                channels,
                (at - read_from) as i64,
                rest as f64 / den as f64,
            );
            let (l, r) = item.channels.route(l, r);
            let g = item_gain * envelope(k);
            frame[0] += l * g * left_gain;
            frame[1] += r * g * right_gain;
            at += step_whole;
            rest += step_frac;
            if rest >= den {
                rest -= den;
                at += 1;
            }
        }
    }
}
