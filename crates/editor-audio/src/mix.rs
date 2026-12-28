//! Сведение проекта в звук.
//!
//! Один и тот же расчёт служит и воспроизведению, и готовому файлу: по снимку проекта и номеру
//! кадра он отдаёт стерео на нужной частоте. Дорожки без эффектов сводятся без памяти между
//! вызовами: любой кусок можно посчитать отдельно и получить те же сэмплы. Эффекты дорожек и
//! мастера помнят звук между блоками (`fx`): их цепочки живут в сведении, и звук, посчитанный
//! блоками любой длины подряд, выходит тем же до бита.
//!
//! Когда запись и выход на одной частоте, а элемент стоит на границе кадра, сэмплы записи идут в
//! выход без пересчёта: при громкости 0 дБ это те же числа, что лежат в файле.

use crate::dynamics::FxMeter;
use crate::fx::Chain;
use crate::resample::Kernel;
use crate::wav::{WavError, WavFile};
use mixpilot_editor_core::{
    ChainOf, Effect, EffectId, Item, Project, SourceId, Time, Track, TrackId, TICKS_PER_SECOND,
};
use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::Arc;

/// Пик элемента: наибольший по модулю сэмпл того, что из него звучит, до его громкости, фейдов и
/// огибающей. Каналы берутся так же, как их берёт сведение, с режимом каналов элемента. Кусок
/// записи под элементом читается целиком, по 65 536 кадров за раз.
pub fn item_peak(file: &WavFile, item: &Item) -> io::Result<f32> {
    const CHUNK: usize = 1 << 16;
    let info = file.info();
    let channels = usize::from(info.channels.max(1));
    let right = if channels > 1 { 1 } else { 0 };
    let from = item.offset.to_frames(info.sample_rate).max(0) as u64;
    let to = (item.offset + item.len).to_frames_ceil(info.sample_rate).max(0) as u64;
    let to = to.min(info.frames);
    let mut buf = vec![0.0f32; CHUNK * channels];
    let mut bytes = Vec::new();
    let mut peak = 0.0f32;
    let mut frame = from;
    while frame < to {
        let wanted = ((to - frame) as usize).min(CHUNK);
        let got = file.read(frame, &mut buf[..wanted * channels], &mut bytes)?;
        if got == 0 {
            break;
        }
        for samples in buf[..got * channels].chunks_exact(channels) {
            let (l, r) = item.channels.route(samples[0], samples[right]);
            peak = peak.max(l.abs()).max(r.abs());
        }
        frame += got as u64;
    }
    Ok(peak)
}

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

/// Почему запись не открылась.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unopened {
    /// Файл на месте и читается, но это не WAV: звук из него сначала надо распаковать.
    Packed(String),
    /// Файла нет, или он не читается.
    Broken(String),
}

impl Unopened {
    /// Причина словами.
    pub fn why(&self) -> &str {
        match self {
            Unopened::Packed(why) | Unopened::Broken(why) => why,
        }
    }
}

impl From<WavError> for Unopened {
    fn from(e: WavError) -> Self {
        match e {
            WavError::Io(e) => Unopened::Broken(e.to_string()),
            WavError::Format(why) => Unopened::Packed(why),
        }
    }
}

/// Все записи, которые редактор открывал: файл открывается один раз, сколько бы проектов и
/// элементов на него ни ссылалось.
#[derive(Default)]
pub struct Library {
    files: HashMap<String, Result<Arc<WavFile>, Unopened>>,
}

impl Library {
    /// Открыть запись или вернуть уже открытую. Ошибка запоминается: файл, которого нет, не
    /// ищется на диске при каждой перерисовке.
    pub fn open(&mut self, path: &str) -> Result<Arc<WavFile>, Unopened> {
        self.files
            .entry(path.to_string())
            .or_insert_with(|| Ok(Arc::new(WavFile::open(Path::new(path))?)))
            .clone()
    }

    /// Что отвечать на [`Library::open`] про эту запись: распакованный звук вместо самого файла или
    /// причина, по которой он не распаковался.
    pub fn put(&mut self, path: &str, opened: Result<Arc<WavFile>, Unopened>) {
        self.files.insert(path.to_string(), opened);
    }

    /// Забыть запись: следующий `open` прочитает файл заново.
    pub fn forget(&mut self, path: &str) {
        self.files.remove(path);
    }

    /// Забыть запись, если она не открылась: следующий `open` попробует ещё раз.
    pub fn forget_failure(&mut self, path: &str) {
        if self.files.get(path).is_some_and(Result::is_err) {
            self.files.remove(path);
        }
    }

    /// Записи проекта. Те, что не открылись, в набор не попадают и звучат тишиной; их список
    /// с причинами идёт вторым значением.
    pub fn bank(&mut self, project: &Project) -> (SourceBank, Vec<(SourceId, Unopened)>) {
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

/// Кадров за один проход разгона цепочки эффектов.
const WARM_BLOCK: usize = 4096;

/// Быстрый пуск: сколько секунд хвоста ревербераторов цепочка разгоняет самое большее.
const QUICK_TAIL_SECS: f64 = 0.5;

/// У скольких дорожек есть индикаторы уровня: у остальных индикатор стоит.
pub const METER_TRACKS: usize = 64;

/// У скольких эффектов дорожек сразу живут индикаторы (сжатие компрессора, де-эссера и лимитера,
/// закрытие гейта): у остальных индикатор стоит.
pub const METER_EFFECTS: usize = 32;

/// Места для индикаторов эффектов мастера. Они свои: сколько бы эффектов ни было на дорожках,
/// сжатие на мастере видно.
pub const METER_MASTER_EFFECTS: usize = 8;

/// Пики звука за отрезок воспроизведения: что дала каждая дорожка после своих эффектов,
/// огибающей, громкости и панорамы (до мастера), и что вышло из мастера. Пик — наибольший по
/// модулю сэмпл, по каналам: левый и правый. Дорожки, которые не звучали (заглушены, без соло,
/// громкость в ноль), в пики не попадают. Здесь же показания индикаторов эффектов этих дорожек и
/// мастера. Размер постоянный: пики идут в обработчик звуковой карты и обратно без выделения
/// памяти.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Levels {
    /// Пики мастера: то, что ушло в карту.
    pub master: [f32; 2],
    count: usize,
    tracks: [(TrackId, [f32; 2]); METER_TRACKS],
    fx_count: usize,
    fx: [(EffectId, FxMeter); METER_EFFECTS + METER_MASTER_EFFECTS],
}

impl Default for Levels {
    fn default() -> Self {
        Levels {
            master: [0.0; 2],
            count: 0,
            tracks: [(TrackId(0), [0.0; 2]); METER_TRACKS],
            fx_count: 0,
            fx: [(
                EffectId(0),
                FxMeter {
                    level_db: crate::dynamics::METER_SILENT_DB,
                    reduction_db: 0.0,
                },
            ); METER_EFFECTS + METER_MASTER_EFFECTS],
        }
    }
}

impl Levels {
    /// Пики дорожек, которые звучали.
    pub fn tracks(&self) -> &[(TrackId, [f32; 2])] {
        &self.tracks[..self.count]
    }

    /// Пики дорожки `id`, если она звучала.
    pub fn track(&self, id: TrackId) -> Option<[f32; 2]> {
        self.tracks()
            .iter()
            .find(|(track, _)| *track == id)
            .map(|(_, peak)| *peak)
    }

    /// Добавить пики дорожки: по каждому каналу остаётся наибольшее. Сверх `METER_TRACKS`
    /// дорожек пики не берутся.
    pub fn add_track(&mut self, id: TrackId, peak: [f32; 2]) {
        if let Some((_, have)) = self.tracks[..self.count]
            .iter_mut()
            .find(|(track, _)| *track == id)
        {
            have[0] = have[0].max(peak[0]);
            have[1] = have[1].max(peak[1]);
        } else if self.count < METER_TRACKS {
            self.tracks[self.count] = (id, peak);
            self.count += 1;
        }
    }

    /// Показания индикаторов эффектов, через которые шёл звук.
    pub fn effects(&self) -> &[(EffectId, FxMeter)] {
        &self.fx[..self.fx_count]
    }

    /// Показания индикатора эффекта `id`, если звук через него шёл.
    pub fn effect(&self, id: EffectId) -> Option<FxMeter> {
        self.effects()
            .iter()
            .find(|(effect, _)| *effect == id)
            .map(|(_, meter)| *meter)
    }

    /// Добавить показания индикатора эффекта дорожки: остаётся наибольший уровень и наибольшее
    /// ослабление. Сверх `METER_EFFECTS` эффектов показания не берутся.
    pub fn add_effect(&mut self, id: EffectId, meter: FxMeter) {
        self.put_effect(id, meter, METER_EFFECTS);
    }

    /// Добавить показания индикатора эффекта мастера: для них остаются свои места.
    pub fn add_master_effect(&mut self, id: EffectId, meter: FxMeter) {
        self.put_effect(id, meter, self.fx.len());
    }

    /// Показания эффекта `id`: к тем, что уже есть, или на новое место, пока занято меньше `room`.
    fn put_effect(&mut self, id: EffectId, meter: FxMeter, room: usize) {
        if let Some((_, have)) = self.fx[..self.fx_count]
            .iter_mut()
            .find(|(effect, _)| *effect == id)
        {
            have.merge(&meter);
        } else if self.fx_count < room {
            self.fx[self.fx_count] = (id, meter);
            self.fx_count += 1;
        }
    }

    /// Пики за оба отрезка: по каждой дорожке и каналу наибольшее.
    pub fn merge(&mut self, other: &Levels) {
        self.master[0] = self.master[0].max(other.master[0]);
        self.master[1] = self.master[1].max(other.master[1]);
        for (id, peak) in other.tracks() {
            self.add_track(*id, *peak);
        }
        for (id, meter) in other.effects() {
            // чей это эффект, здесь уже не видно: берётся любое свободное место
            self.put_effect(*id, *meter, self.fx.len());
        }
    }
}

/// Наибольший по модулю сэмпл каждого канала в паре буферов «левый, правый»: в `now` против
/// `was`. Так из суммы дорожек выделяется то, что добавила одна.
fn added_peak(now: &[f32], was: &[f32]) -> [f32; 2] {
    let mut peak = [0.0f32; 2];
    for (now, was) in now.chunks_exact(2).zip(was.chunks_exact(2)) {
        peak[0] = peak[0].max((now[0] - was[0]).abs());
        peak[1] = peak[1].max((now[1] - was[1]).abs());
    }
    peak
}

/// Плавный переход: первые `fade` кадров `new` идут от звука `old` к своему, дальше `new` как
/// есть. Там, где звук один и тот же, разность равна нулю, и `new` не меняется ни на бит.
pub(crate) fn crossfade(new: &mut [f32], old: &[f32], fade: usize) {
    let frames = new.chunks_exact_mut(2).zip(old.chunks_exact(2)).take(fade);
    for (k, (new, old)) in frames.enumerate() {
        let g = (k + 1) as f32 / fade as f32;
        new[0] = old[0] + (new[0] - old[0]) * g;
        new[1] = old[1] + (new[1] - old[1]) * g;
    }
}

/// Состояние проекта, которое звучало до правки.
#[derive(Clone)]
struct BeforeEdit {
    project: Arc<Project>,
    bank: SourceBank,
    /// За сколько кадров звук переходит от него к новому.
    fade: usize,
}

/// Панорама как баланс: по центру оба канала в полную силу.
fn pan_gains(track: &Track, gain: f32) -> (f32, f32) {
    (
        gain * (1.0 - track.pan).clamp(0.0, 1.0),
        gain * (1.0 + track.pan).clamp(0.0, 1.0),
    )
}

/// Сведение. Копия сведения продолжает звук с того же места с той же памятью эффектов: так
/// воспроизведение доигрывает прежнее состояние проекта, не сбивая звук нового.
#[derive(Clone)]
pub struct Mixer {
    rate: u32,
    /// Кусок записи, из которого считается текущий блок.
    source_buf: Vec<f32>,
    bytes: Vec<u8>,
    /// Множитель огибающей громкости дорожки на каждом кадре блока.
    envelope: Vec<f32>,
    /// Цепочки эффектов дорожек и мастера.
    chains: HashMap<ChainOf, Chain>,
    /// Звук дорожки с эффектами до её громкости и панорамы.
    track_buf: Vec<f32>,
    /// Звук перед блоком, на котором разгоняется цепочка, начатая заново.
    warm_buf: Vec<f32>,
    /// Быстрый пуск: хвост ревербератора разгоняется не дольше `QUICK_TAIL_SECS` секунд.
    quick_start: bool,
    /// Считать пики для индикаторов уровня.
    metering: bool,
    /// Пики с тех пор, как их забрали.
    levels: Levels,
    /// Сумма дорожек до очередной дорожки: по разности видно, что она добавила.
    before: Vec<f32>,
    /// Сумма дорожек мимо выхода: перед эффектами мастера, а пока мастер молчит — для одних
    /// индикаторов дорожек.
    sum_buf: Vec<f32>,
    /// Следующий блок — первый после правки: с чего он начинается.
    before_edit: Option<BeforeEdit>,
}

impl Mixer {
    /// Сведение на частоте `rate`.
    pub fn new(rate: u32) -> Mixer {
        Mixer {
            rate: rate.max(1),
            source_buf: Vec::new(),
            bytes: Vec::new(),
            envelope: Vec::new(),
            chains: HashMap::new(),
            track_buf: Vec::new(),
            warm_buf: Vec::new(),
            quick_start: false,
            metering: false,
            levels: Levels::default(),
            before: Vec::new(),
            sum_buf: Vec::new(),
            before_edit: None,
        }
    }

    /// Считать пики для индикаторов уровня (`take_levels`). Так считает воспроизведение; готовый
    /// файл пиков не считает. Звук от этого не меняется.
    pub fn set_metering(&mut self, on: bool) {
        if on && !self.metering {
            // что эффекты накопили, пока индикаторов не было, индикаторам не нужно
            self.forget_meters();
        }
        self.metering = on;
    }

    /// Забыть показания, которые накопили цепочки.
    fn forget_meters(&mut self) {
        for chain in self.chains.values_mut() {
            chain.take_meters(|_, _| {});
        }
    }

    /// Быстрый пуск. Обычно цепочка эффектов, начатая с нового места, разгоняется на всём звуке,
    /// отзвук которого там ещё слышен: с любого места звучит то же, что при игре подряд. У долгого
    /// ревербератора это секунды звука на каждую дорожку. С быстрым пуском хвост ревербератора
    /// разгоняется не дольше полсекунды: пуск и перескок повтора не ждут, а отзвук того, что
    /// звучало больше секунды назад, в первые мгновения не слышен. Так считает воспроизведение;
    /// готовый файл считается без него.
    pub fn set_quick_start(&mut self, on: bool) {
        self.quick_start = on;
    }

    /// Проект поправили на ходу, и следующий блок — первый после правки: до него звучал `project` с
    /// записями `bank`. Так говорит воспроизведение, которое само плавно переходит от прежнего звука
    /// к новому на выходе. Но правка дорожек скачком входит и в эффекты мастера, а они помнят звук:
    /// фильтр на скачок звенит, а лимитер и шумоподавление отдают его позже, чем кончится переход
    /// на выходе, и слышен щелчок. Поэтому сумма дорожек на входе эффектов мастера тоже переходит от
    /// прежней к новой за `fade` кадров. Без эффектов на мастере от этого ничего не меняется.
    pub fn after_edit(&mut self, project: Arc<Project>, bank: SourceBank, fade: usize) {
        self.before_edit = Some(BeforeEdit { project, bank, fade });
    }

    /// Пики всего, что сведено с прошлого раза.
    pub fn take_levels(&mut self) -> Levels {
        std::mem::take(&mut self.levels)
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Посчитать стерео начиная с кадра `start` (кадр 0 — начало проекта). `out` — пары
    /// «левый, правый»; прежнее содержимое затирается. Звук дорожки идёт через её эффекты, потом
    /// через огибающую, громкость и панораму. Сумма дорожек идёт через эффекты мастера, потом через
    /// его громкость; заглушённый мастер даёт тишину. Огибающая громкости дорожки считается на
    /// каждом кадре по его месту на ленте. Дорожка со своей задержкой звучит позже или раньше целиком.
    ///
    /// С пиками (`set_metering`) дорожки и эффекты мастера считаются и тогда, когда мастер молчит:
    /// их индикаторы живут, хотя в выход ничего не идёт.
    pub fn render(&mut self, project: &Project, bank: &SourceBank, start: i64, out: &mut [f32]) {
        out.fill(0.0);
        let mut before_edit = self.before_edit.take();
        // память эффектов, которых больше нет, не нужна
        self.chains.retain(|of, _| match of {
            ChainOf::Master => project.master.has_active_effects(),
            ChainOf::Track(id) => project.track(*id).is_some_and(Track::has_active_effects),
        });
        if out.is_empty() {
            return;
        }
        // мастер на 0 дБ — ровно единица: нетронутые куски записи по-прежнему идут бит в бит
        let master = if project.master.mute {
            0.0
        } else {
            db_to_gain(project.master.gain_db)
        };
        if master == 0.0 && !self.metering {
            return;
        }
        if master != 0.0 && !project.master.has_active_effects() {
            // эффектов нет: громкость мастера входит в громкость каждой дорожки
            self.add_tracks(project, bank, start, master, out);
        } else {
            let fx = &project.master.fx;
            let goes_on = |chain: &Chain| chain.fits(fx) && chain.next() == Some(start);
            if !self.chains.get(&ChainOf::Master).is_some_and(goes_on) {
                // цепочка начнётся заново, и разгон пройдёт уже на новом звуке: скачка в ней нет
                before_edit = None;
            }
            let mut sum = std::mem::take(&mut self.sum_buf);
            sum.resize(out.len(), 0.0);
            self.through_effects(ChainOf::Master, fx, start, &mut sum, |mixer, at, out| {
                // прежнее состояние доигрывает копия: память эффектов нового звука не сбивается
                let old = before_edit.take().map(|before| {
                    let mut old = vec![0.0; out.len().min(before.fade * 2)];
                    mixer
                        .clone()
                        .tracks_dry(&before.project, &before.bank, at, &mut old);
                    (old, before.fade)
                });
                mixer.tracks_dry(project, bank, at, out);
                if let Some((old, fade)) = old {
                    crossfade(out, &old, fade);
                }
            });
            // пока мастер молчит, сумму слышат только индикаторы
            if master != 0.0 {
                for (out, sound) in out.iter_mut().zip(&sum) {
                    *out = sound * master;
                }
            }
            self.sum_buf = sum;
        }
        // при заглушённом мастере выход — тишина, и пик мастера остаётся нулём
        if self.metering {
            for frame in out.chunks_exact(2) {
                self.levels.master[0] = self.levels.master[0].max(frame[0].abs());
                self.levels.master[1] = self.levels.master[1].max(frame[1].abs());
            }
        }
    }

    /// Добавить в `out` звук дорожек на кадрах выхода с `start`: каждой — через её эффекты,
    /// огибающую, громкость и панораму. `through` — общий множитель всех дорожек.
    ///
    /// Дорожка с задержкой берётся со своего места ленты: на кадре `start` звучит то, что стоит на
    /// ленте раньше него на её задержку. Так сдвигается вся дорожка сразу, с огибающей и эффектами,
    /// а внутри неё ничего не меняется. Задержка берётся целыми кадрами: нетронутые записи и с ней
    /// идут бит в бит.
    fn add_tracks(
        &mut self,
        project: &Project,
        bank: &SourceBank,
        start: i64,
        through: f32,
        out: &mut [f32],
    ) {
        let frames = (out.len() / 2) as i64;
        let metering = self.metering;
        let mut before = std::mem::take(&mut self.before);
        let any_solo = project.tracks.iter().any(|t| t.solo);
        for track in &project.tracks {
            if track.mute || (any_solo && !track.solo) {
                continue;
            }
            let gain = db_to_gain(track.gain_db) * through;
            if gain == 0.0 {
                continue;
            }
            if metering {
                before.clear();
                before.extend_from_slice(out);
            }
            let start = start - track.delay.to_frames_round(self.rate);
            // буфер огибающей берётся из сведения на время дорожки: элементы пишутся через `self`
            let mut envelope = std::mem::take(&mut self.envelope);
            let shaped = !track.volume_envelope.is_empty();
            if shaped {
                envelope.clear();
                envelope.extend(
                    (start..start + frames)
                        .map(|frame| db_to_gain(track.envelope_db(Time::from_frames(frame, self.rate)))),
                );
            }
            let shape = shaped.then_some(&envelope[..]);
            let (left, right) = pan_gains(track, gain);
            if track.has_active_effects() {
                let mut sound = std::mem::take(&mut self.track_buf);
                sound.resize(out.len(), 0.0);
                self.through_effects(
                    ChainOf::Track(track.id),
                    &track.fx,
                    start,
                    &mut sound,
                    |mixer, at, out| mixer.track_dry(track, bank, at, out),
                );
                for (k, (frame, wet)) in out.chunks_exact_mut(2).zip(sound.chunks_exact(2)).enumerate() {
                    let g = shape.map_or(1.0, |shape| shape[k]);
                    frame[0] += wet[0] * g * left;
                    frame[1] += wet[1] * g * right;
                }
                self.track_buf = sound;
            } else {
                self.add_items(track, bank, start, (left, right), shape, out);
            }
            self.envelope = envelope;
            if metering {
                // индикатор дорожки стоит до мастера: громкость мастера из пика убирается
                let [l, r] = added_peak(out, &before);
                self.levels.add_track(track.id, [l / through, r / through]);
            }
        }
        self.before = before;
    }

    /// Звук, который приходит на вход эффекта `effect` цепочки `of`, на кадрах выхода с `start`. У
    /// дорожки это её записи через включённые эффекты выше него, до огибающей, громкости и
    /// панорамы: заглушение дорожки и соло здесь не важны, и её задержка тоже — берётся то, что
    /// стоит на ленте в этом месте. У мастера — сумма дорожек, которые слышно, через включённые
    /// эффекты мастера выше него. Если такого эффекта нет — звук после всей цепочки, если нет дорожки —
    /// тишина. Цепочка каждый раз начинается заново и сначала разгоняется на звуке перед `start`, как
    /// при пуске воспроизведения с этого места.
    pub fn effect_input(
        &mut self,
        project: &Project,
        bank: &SourceBank,
        of: ChainOf,
        effect: EffectId,
        start: i64,
        out: &mut [f32],
    ) {
        let fx = project.chain(of).unwrap_or_default();
        let upto = fx.iter().position(|e| e.id == effect).unwrap_or(fx.len());
        let mut chain = Chain::new(&fx[..upto], self.rate);
        match of {
            ChainOf::Master => self.run_chain(&mut chain, start, out, |mixer, at, out| {
                mixer.tracks_dry(project, bank, at, out)
            }),
            ChainOf::Track(id) => match project.track(id) {
                Some(track) => self.run_chain(&mut chain, start, out, |mixer, at, out| {
                    mixer.track_dry(track, bank, at, out)
                }),
                None => out.fill(0.0),
            },
        }
    }

    /// Звук через эффекты `fx` цепочки `of` на кадрах выхода с `start`; `sound` затирается. `dry`
    /// даёт звук до эффектов. Цепочка продолжает с прошлого блока или собирается заново, если
    /// эффекты переставили, добавили или убрали.
    fn through_effects(
        &mut self,
        of: ChainOf,
        fx: &[Effect],
        start: i64,
        sound: &mut [f32],
        dry: impl FnMut(&mut Mixer, i64, &mut [f32]),
    ) {
        let mut chain = match self.chains.remove(&of) {
            Some(chain) if chain.fits(fx) => chain,
            _ => Chain::new(fx, self.rate),
        };
        chain.update(fx);
        self.run_chain(&mut chain, start, sound, dry);
        if self.metering {
            let levels = &mut self.levels;
            chain.take_meters(|id, meter| match of {
                ChainOf::Master => levels.add_master_effect(id, meter),
                ChainOf::Track(_) => levels.add_effect(id, meter),
            });
        }
        self.chains.insert(of, chain);
    }

    /// Пропустить через `chain` звук `dry` на кадрах выхода с `start`; `sound` затирается.
    /// Цепочка, которая ждёт другой блок, начинается заново и разгоняется на звуке перед
    /// `start`: на полсекунде, на хвостах своих ревербераторов (с быстрым пуском — не дольше
    /// полсекунды) и ещё на своей задержке. Звук берётся на задержку цепочки вперёд и выходит на
    /// своём месте ленты.
    fn run_chain(
        &mut self,
        chain: &mut Chain,
        start: i64,
        sound: &mut [f32],
        mut dry: impl FnMut(&mut Mixer, i64, &mut [f32]),
    ) {
        if chain.is_empty() {
            dry(self, start, sound);
            return;
        }
        let frames = (sound.len() / 2) as i64;
        let latency = chain.latency() as i64;
        if chain.next() != Some(start) {
            chain.restart();
            let mut warm = std::mem::take(&mut self.warm_buf);
            warm.resize(WARM_BLOCK * 2, 0.0);
            // индикаторы показывают то, что слышно, а не разгон
            let metering = std::mem::replace(&mut self.metering, false);
            let tail_max = self
                .quick_start
                .then(|| (QUICK_TAIL_SECS * f64::from(self.rate)) as usize);
            let mut at = start - chain.warm(tail_max) as i64 - latency;
            while at < start {
                let n = (start - at).min(WARM_BLOCK as i64) as usize;
                let part = &mut warm[..n * 2];
                dry(self, at + latency, part);
                chain.process(part);
                at += n as i64;
            }
            self.warm_buf = warm;
            self.metering = metering;
            // разгон мастера прошёл и через цепочки дорожек
            self.forget_meters();
            chain.take_meters(|_, _| {});
        }
        dry(self, start + latency, sound);
        chain.process(sound);
        chain.set_next(start + frames);
    }

    /// Сумма дорожек на кадрах выхода с `start`: то, что приходит на эффекты мастера. `out`
    /// затирается.
    fn tracks_dry(&mut self, project: &Project, bank: &SourceBank, start: i64, out: &mut [f32]) {
        out.fill(0.0);
        self.add_tracks(project, bank, start, 1.0, out);
    }

    /// Записи дорожки на кадрах выхода с `start` как есть: с громкостью и фейдами элементов, без
    /// эффектов, огибающей, громкости и панорамы дорожки. `out` затирается.
    fn track_dry(&mut self, track: &Track, bank: &SourceBank, start: i64, out: &mut [f32]) {
        out.fill(0.0);
        self.add_items(track, bank, start, (1.0, 1.0), None, out);
    }

    /// Добавить в `out` звук элементов дорожки на кадрах выхода с `start`, с множителями каналов
    /// `gains`. `shape` — множитель огибающей дорожки на тех же кадрах, если она есть.
    fn add_items(
        &mut self,
        track: &Track,
        bank: &SourceBank,
        start: i64,
        gains: (f32, f32),
        shape: Option<&[f32]>,
        out: &mut [f32],
    ) {
        let frames = (out.len() / 2) as i64;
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
            let shape = shape.map(|shape| &shape[(first - start) as usize..(end - start) as usize]);
            self.add_item(item, file, gains, shape, first, slice);
        }
    }

    /// Добавить в `out` звук элемента на кадрах выхода начиная с `first`, с множителями левого и
    /// правого канала `gains`. `shape` — множитель огибающей дорожки на тех же кадрах, если у
    /// дорожки есть огибающая.
    fn add_item(
        &mut self,
        item: &Item,
        file: &WavFile,
        (left_gain, right_gain): (f32, f32),
        shape: Option<&[f32]>,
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
            // огибающая дорожки на кадре: без неё множитель не нужен, и нетронутое идёт бит в бит
            let shape = shape.map_or(1.0, |shape| shape[k]);
            if n >= fade_in_until && n < fade_out_from {
                return shape;
            }
            let rel = ((n as i128 * tps).div_euclid(rate) - pos_ticks) as f64;
            let mut g = 1.0f64;
            if n < fade_in_until {
                g *= item.fade_in.shape.gain(rel / fade_in);
            }
            if n >= fade_out_from {
                g *= item.fade_out.shape.gain((len - rel) / fade_out);
            }
            g as f32 * shape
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
