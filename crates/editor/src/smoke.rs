//! Проверка «программа запускается и работает»: `mixpilot-editor --smoke`.
//!
//! Настоящее окно само проходит короткий сценарий — импорт записи, пуск, разрез во время звука,
//! маркер с именем, экспорт с измерением готового файла, сохранение и повторное открытие проекта —
//! и закрывается. Так готовую сборку проверяют там, где за компьютером никого нет. Тот же сценарий
//! идёт в тестах без окна.

use crate::app::EditorApp;
use crate::editor::{db_text, NoticeKind};
use crate::media::Wave;
use crate::theme;
use egui::{Color32, ColorImage, ViewportCommand};
use mixpilot_editor_audio::{SampleFormat, WavFile, WavWriter};
use mixpilot_editor_core::{file, Time};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Сколько ждать любого шага, прежде чем считать, что программа застряла.
const STEP_LIMIT: Duration = Duration::from_secs(30);
const RATE: u32 = 44_100;
const SECONDS: u32 = 2;
/// Имя, которое проверка даёт своему маркеру.
const MARKER_NAME: &str = "начало";

/// Чем кончилась проверка: отчёт или причина неудачи.
pub type Outcome = Arc<Mutex<Option<Result<String, String>>>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Import,
    Wave,
    Play,
    Export,
    Shot,
    Close,
    Finished,
}

impl Step {
    fn name(self) -> &'static str {
        match self {
            Step::Import => "импорт записи",
            Step::Wave => "чтение волны",
            Step::Play => "воспроизведение",
            Step::Export => "экспорт и сохранение",
            Step::Shot => "снимок окна",
            Step::Close | Step::Finished => "закрытие",
        }
    }
}

pub struct Smoke {
    pub app: EditorApp,
    dir: PathBuf,
    step: Step,
    frames: u32,
    began: Instant,
    step_began: Instant,
    /// Проверять ли то, что нарисовано в окне. Без настоящего окна снимок взять неоткуда.
    want_shot: bool,
    shot_asked: bool,
    shot: Arc<Mutex<Option<Arc<ColorImage>>>>,
    notes: Vec<String>,
    outcome: Outcome,
}

impl Smoke {
    /// `dir` — пустая папка для файлов проверки; `graphics` — чем рисуется окно (для отчёта).
    pub fn new(
        app: EditorApp,
        dir: PathBuf,
        want_shot: bool,
        graphics: Option<String>,
        outcome: Outcome,
    ) -> Smoke {
        let mut notes = Vec::new();
        if let Some(graphics) = graphics {
            notes.push(format!("Графика: {graphics}"));
        }
        let player = app.editor.player();
        let output = player.output_name().unwrap_or("нет выхода");
        notes.push(match player.output_problem() {
            Some(problem) => format!("Звук: {output}, {} Гц ({problem})", player.rate()),
            None => format!("Звук: {output}, {} Гц", player.rate()),
        });
        Smoke {
            app,
            dir,
            step: Step::Import,
            frames: 0,
            began: Instant::now(),
            step_began: Instant::now(),
            want_shot,
            shot_asked: false,
            shot: Arc::default(),
            notes,
            outcome,
        }
    }

    /// Проверка закончилась (удачно или нет).
    pub fn finished(&self) -> bool {
        self.step == Step::Finished
    }

    /// Нарисовать кадр окна и сделать следующий шаг проверки.
    pub fn frame(&mut self, ui: &mut egui::Ui) {
        self.app.show(ui);
        let ctx = ui.ctx().clone();
        self.frames += 1;
        if self.step == Step::Finished {
            return;
        }
        if self.frames == 1 {
            self.say("окно рисуется, первый шаг");
        }
        match self.advance(&ctx) {
            Ok(Some(next)) => {
                self.say(&format!("шаг «{}» пройден", self.step.name()));
                self.step = next;
                self.step_began = Instant::now();
            }
            Ok(None) => {
                if self.step_began.elapsed() > STEP_LIMIT {
                    let why = format!(
                        "шаг «{}» не закончился за {} с",
                        self.step.name(),
                        STEP_LIMIT.as_secs()
                    );
                    self.finish(&ctx, Err(why));
                }
            }
            Err(why) => {
                let why = format!("шаг «{}»: {why}", self.step.name());
                self.finish(&ctx, Err(why));
            }
        }
        ctx.request_repaint();
    }

    /// Ход проверки, строка за строкой: если она застрянет, по последней строке видно где.
    fn say(&self, what: &str) {
        eprintln!("[{:6.2} с] {what}", self.began.elapsed().as_secs_f64());
    }

    /// Последнее сообщение редактора: им объясняется неудача команды.
    fn said(&self) -> String {
        self.app
            .editor
            .notice()
            .map(|n| n.text.clone())
            .unwrap_or_else(|| "редактор ничего не сообщил".into())
    }

    fn advance(&mut self, ctx: &egui::Context) -> Result<Option<Step>, String> {
        match self.step {
            Step::Import => {
                std::fs::create_dir_all(&self.dir)
                    .map_err(|e| format!("папка {}: {e}", self.dir.display()))?;
                // имя с русскими буквами и пробелом: такие пути в Windows встречаются на каждом шагу
                let wav = self.dir.join("проба записи.wav");
                write_tone(&wav).map_err(|e| format!("запись пробного файла: {e}"))?;
                if self.app.editor.import_files(&[wav]) != 1 {
                    return Err(self.said());
                }
                let project = self.app.editor.project();
                if project.sample_rate != RATE || project.item_count() != 1 {
                    return Err(format!(
                        "после импорта в проекте {} Гц и элементов: {}",
                        project.sample_rate,
                        project.item_count()
                    ));
                }
                Ok(Some(Step::Wave))
            }
            Step::Wave => {
                let editor = &mut self.app.editor;
                let source = editor.project().sources[0].id;
                match editor.wave_of(source) {
                    Some(Wave::Ready(_)) => {
                        editor.toggle_play();
                        if !editor.playing() {
                            return Err("звук не пошёл".into());
                        }
                        Ok(Some(Step::Play))
                    }
                    Some(Wave::Failed(why)) => Err(why.clone()),
                    _ => Ok(None),
                }
            }
            Step::Play => {
                let editor = &mut self.app.editor;
                if editor.playhead().is_none_or(|t| t < Time::from_millis(400)) {
                    return Ok(None);
                }
                // разрез и маркер ставятся прямо во время звука, по звучащему месту
                editor.split();
                if editor.project().item_count() != 2 {
                    return Err(format!(
                        "после разреза элементов: {}",
                        editor.project().item_count()
                    ));
                }
                let marker = editor.add_marker().ok_or("маркер не встал")?;
                // имя с русскими буквами должно пережить файл проекта
                if !editor.rename_marker(marker, MARKER_NAME) || editor.project().markers.len() != 1 {
                    return Err("маркер не получил имя".into());
                }
                editor.toggle_play();
                if editor.playing() || editor.cursor() < Time::from_millis(400) {
                    return Err("звук не остановился там, где его остановили".into());
                }
                editor.export_wav(&self.dir.join("готовый файл.wav"));
                if editor.export_progress().is_none() {
                    return Err(self.said());
                }
                Ok(Some(Step::Export))
            }
            Step::Export => {
                if self.app.editor.export_progress().is_some() {
                    return Ok(None);
                }
                let good = self
                    .app
                    .editor
                    .notice()
                    .is_some_and(|n| n.kind == NoticeKind::Info && n.text.starts_with("Готово"));
                if !good {
                    return Err(self.said());
                }
                let info = WavFile::open(&self.dir.join("готовый файл.wav"))
                    .map_err(|e| format!("готовый файл не читается: {e}"))?
                    .info();
                if (info.sample_rate, info.channels, info.frames) != (RATE, 2, (RATE * SECONDS) as u64) {
                    return Err(format!(
                        "готовый файл не тот: {} Гц, каналов {}, кадров {}",
                        info.sample_rate, info.channels, info.frames
                    ));
                }
                // редактор сам измерил записанный файл: числа те же на любой системе
                let measured = self
                    .app
                    .editor
                    .last_export()
                    .ok_or("редактор не запомнил готовый файл")?
                    .measure
                    .clone()
                    .map_err(|why| format!("готовый файл не измерен: {why}"))?;
                let loudness = measured.lufs_integrated;
                if measured.frames != info.frames
                    || !(-14.0..-4.0).contains(&loudness)
                    || measured.clip_runs != 0
                    || measured.clicks != 0
                {
                    return Err(format!(
                        "измерение готового файла не то: кадров {}, {loudness:.2} LUFS, перегрузов {}, щелчков {}",
                        measured.frames, measured.clip_runs, measured.clicks
                    ));
                }
                self.notes.push(format!(
                    "Готовый файл: {} LUFS, истинный пик {} dBTP, перегруза и щелчков нет",
                    db_text(loudness as f32),
                    db_text(measured.true_peak_db as f32)
                ));
                let project = self.dir.join(format!("проба.{}", file::EXTENSION));
                let editor = &mut self.app.editor;
                if !editor.save_as(&project) {
                    return Err(self.said());
                }
                editor.undo();
                editor.undo();
                if !editor.project().markers.is_empty() {
                    return Err("отмена не убрала маркер".into());
                }
                if !editor.open_project(&project) {
                    return Err(self.said());
                }
                let opened = editor.project();
                let named = opened.markers.len() == 1 && opened.markers[0].name == MARKER_NAME;
                if opened.item_count() != 2 || !named || editor.session().is_dirty() {
                    return Err("проект открылся не таким, каким был сохранён".into());
                }
                Ok(Some(if self.want_shot { Step::Shot } else { Step::Close }))
            }
            Step::Shot => {
                if !self.shot_asked {
                    self.shot_asked = true;
                    let (slot, wake) = (self.shot.clone(), ctx.clone());
                    ctx.request_screenshot(move |image| {
                        *slot.lock().expect("замок снимка") = Some(image);
                        wake.request_repaint();
                    });
                    return Ok(None);
                }
                let Some(image) = self.shot.lock().expect("замок снимка").take() else {
                    return Ok(None);
                };
                looks_right(&image)?;
                self.notes.push(format!(
                    "Снимок окна: {}×{}, панели, элементы и волна на месте",
                    image.size[0], image.size[1]
                ));
                Ok(Some(Step::Close))
            }
            Step::Close | Step::Finished => {
                self.finish(ctx, Ok(()));
                Ok(None)
            }
        }
    }

    fn finish(&mut self, ctx: &egui::Context, result: Result<(), String>) {
        self.step = Step::Finished;
        // пробные файлы больше не нужны; открытые записи сначала отпускаем
        self.app.editor.new_project();
        // плеер закрывает прежние записи в своём потоке, чуть позже, а Windows не убирает папку,
        // пока в ней открыт файл: пробуем, пока не получится (обычно с первого раза)
        for _ in 0..40 {
            if std::fs::remove_dir_all(&self.dir).is_ok() || !self.dir.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let report = result.map(|()| {
            let mut lines = vec![
                "Проверка пройдена: запись импортирована, звук шёл, разрез, маркер с именем, экспорт, \
                 сохранение и открытие проекта сработали."
                    .to_string(),
            ];
            lines.append(&mut self.notes);
            lines.push(format!(
                "Кадров: {} за {:.1} с",
                self.frames,
                self.began.elapsed().as_secs_f64()
            ));
            lines.join("\n")
        });
        *self.outcome.lock().expect("замок итога") = Some(report);
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }
}

impl eframe::App for Smoke {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.app.background(ctx);
        // на сборочной машине на окно некому смотреть, и система может счесть его скрытым:
        // проверка идёт и тогда
        ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.frame(ui);
    }
}

/// Пробная запись: две секунды тона, стерео, 16 бит. Частота 44,1 кГц нарочно не та, что у
/// большинства звуковых карт: тогда проверяется и пересчёт частоты при воспроизведении.
fn write_tone(path: &Path) -> std::io::Result<()> {
    let mut writer = WavWriter::create(path, RATE, 2, SampleFormat::Pcm16)?;
    let mut block = Vec::with_capacity(2 * 4096);
    for frame in 0..RATE * SECONDS {
        let t = frame as f32 / RATE as f32;
        // громкость плавно ходит, чтобы волну было видно на снимке как волну, а не как брусок
        let sample = 0.6 * (t * 330.0 * std::f32::consts::TAU).sin() * (0.35 + 0.65 * (t * 2.0).sin().abs());
        block.extend_from_slice(&[sample, sample * 0.8]);
        if block.len() >= 2 * 4096 {
            writer.write(&block)?;
            block.clear();
        }
    }
    writer.write(&block)?;
    writer.finish()?;
    Ok(())
}

/// Похож ли снимок окна на редактор с записью на ленте: есть панели, элементы и волна. Так
/// ловится окно, которое открылось, но осталось чёрным или нарисовалось не теми цветами.
pub fn looks_right(image: &ColorImage) -> Result<(), String> {
    let close = |a: Color32, b: Color32| {
        let near = |x: u8, y: u8| x.abs_diff(y) <= 4;
        near(a.r(), b.r()) && near(a.g(), b.g()) && near(a.b(), b.b())
    };
    let count = |colors: &[Color32]| {
        image
            .pixels
            .iter()
            .filter(|pixel| colors.iter().any(|color| close(**pixel, *color)))
            .count()
    };
    let total = image.pixels.len().max(1);
    let share = |n: usize| n as f64 * 100.0 / total as f64;
    let panel = share(count(&[theme::PANEL]));
    let item = share(count(&[theme::ITEM, theme::ITEM_SELECTED]));
    let wave = share(count(&[theme::WAVE]));
    if panel < 3.0 || item < 0.5 || wave < 0.2 {
        return Err(format!(
            "окно нарисовано не так, как ожидалось: панели занимают {panel:.2}% снимка, элементы {item:.2}%, \
             волна {wave:.2}%"
        ));
    }
    Ok(())
}
