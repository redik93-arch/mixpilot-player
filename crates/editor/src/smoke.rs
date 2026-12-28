//! Проверка «программа запускается и работает»: `mixpilot-editor --smoke`.
//!
//! Настоящее окно само проходит короткий сценарий — импорт записи, спектрограмма на ленте, пуск
//! с открытым микшером и индикаторами, разрез, эквалайзер дорожки и лимитер мастера во время
//! звука, маркер с именем, экспорт с измерением готового файла, сохранение и повторное открытие
//! проекта, импорт сжатой записи, пробный урок от первого экрана до отчёта — и закрывается. Так
//! готовую сборку проверяют там, где за компьютером никого нет. Тот же сценарий идёт в тестах без
//! окна.

use crate::app::EditorApp;
use crate::editor::{db_text, NoticeKind};
use crate::lesson::{prepare, Clock, LessonOptions, LessonRun, Stage, MOCK_ENV};
use crate::media::{Spectrum, Wave};
use crate::pane::{counts, PaneAction};
use crate::{probe, theme};
use egui::{Color32, ColorImage, ViewportCommand};
use mixpilot_editor_audio::WavFile;
use mixpilot_editor_core::{file, Action, Band, BandKind, ChainOf, EffectKind, EffectType, Limiter, Time};
use mixpilot_editor_lesson::report::completed;
use mixpilot_editor_lesson::session::{Regime, Status};
use mixpilot_editor_lesson::Severity;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Сколько ждать любого шага, прежде чем считать, что программа застряла.
const STEP_LIMIT: Duration = Duration::from_secs(30);
const RATE: u32 = probe::RATE;
const SECONDS: u32 = 2;
/// Потолок лимитера, который проверка ставит на мастер, дБFS: пробный тон громче, и лимитеру есть
/// что держать.
const CEILING_DB: f32 = -9.0;
/// Имя, которое проверка даёт своему маркеру. Такого же маркера ждёт первый шаг пробного урока.
const MARKER_NAME: &str = "начало";

/// Чем кончилась проверка: отчёт или причина неудачи.
pub type Outcome = Arc<Mutex<Option<Result<String, String>>>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Import,
    Wave,
    Spectrum,
    SpectrumShown,
    Play,
    Export,
    Unpack,
    Lesson,
    LessonFile,
    Shot,
    Close,
    Finished,
}

impl Step {
    fn name(self) -> &'static str {
        match self {
            Step::Import => "импорт записи",
            Step::Wave => "чтение волны",
            Step::Spectrum => "спектрограмма",
            Step::SpectrumShown => "спектрограмма на ленте",
            Step::Play => "воспроизведение",
            Step::Export => "экспорт и сохранение",
            Step::Unpack => "импорт сжатой записи",
            Step::Lesson => "урок: первый экран и шаги",
            Step::LessonFile => "урок: готовый файл и отчёт",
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
            .unwrap_or_else(|| "Studio ничего не сообщила".into())
    }

    fn advance(&mut self, ctx: &egui::Context) -> Result<Option<Step>, String> {
        match self.step {
            Step::Import => {
                std::fs::create_dir_all(&self.dir)
                    .map_err(|e| format!("папка {}: {e}", self.dir.display()))?;
                // имя с русскими буквами и пробелом: такие пути в Windows встречаются на каждом шагу
                let wav = self.dir.join("проба записи.wav");
                probe::write_tone(&wav, SECONDS).map_err(|e| format!("запись пробного файла: {e}"))?;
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
                        editor.set_spectrogram(true);
                        Ok(Some(Step::Spectrum))
                    }
                    Some(Wave::Failed(why)) => Err(why.clone()),
                    _ => Ok(None),
                }
            }
            Step::Spectrum => {
                let source = self.app.editor.project().sources[0].id;
                match self.app.editor.spectrum_of(source) {
                    Some(Spectrum::Ready(_)) => Ok(Some(Step::SpectrumShown)),
                    Some(Spectrum::Failed(why)) => Err(why.clone()),
                    Some(Spectrum::Building(_)) => Ok(None),
                    None => Err("спектрограмму никто не строит".into()),
                }
            }
            Step::SpectrumShown => {
                // этот кадр лента уже нарисовала спектрограммой: её картинки ушли в видеокарту
                let editor = &mut self.app.editor;
                editor.set_spectrogram(false);
                // звук идёт при открытом микшере: окно рисует его столбики с индикаторами
                editor.set_mixer_open(true);
                editor.toggle_play();
                if !editor.playing() {
                    return Err("звук не пошёл".into());
                }
                Ok(Some(Step::Play))
            }
            Step::Play => {
                let editor = &mut self.app.editor;
                if editor.playhead().is_none_or(|t| t < Time::from_millis(400)) {
                    return Ok(None);
                }
                // индикаторы показывают то, что уже ушло в карту
                let track = editor.project().tracks[0].id;
                let heard = |channels: [crate::meters::Channel; 2]| channels.iter().any(|c| c.peak > 0.0);
                if !heard(editor.meters().track(track)) || !heard(editor.meters().master()) {
                    return Err("индикаторы уровня не показали звук".into());
                }
                editor.set_mixer_open(false);
                // разрез и маркер ставятся прямо во время звука, по звучащему месту
                editor.split();
                if editor.project().item_count() != 2 {
                    return Err(format!(
                        "после разреза элементов: {}",
                        editor.project().item_count()
                    ));
                }
                // эквалайзер с фильтром низа ставится тоже во время звука: дальше звук и готовый
                // файл идут через него
                let track = editor.project().tracks[0].id;
                let eq = editor
                    .add_effect(track, EffectType::Equalizer)
                    .ok_or("эквалайзер не встал на дорожку")?;
                let filter = Action::SetEqualizer {
                    chain: track.into(),
                    effect: eq,
                    bands: vec![Band::new(BandKind::HighPass, 80.0)],
                };
                if editor.apply(filter).is_none() {
                    return Err("фильтр низа не встал в эквалайзер".into());
                }
                // а лимитер на мастер: через него пойдёт весь звук проекта
                let limiter = editor
                    .add_effect(ChainOf::Master, EffectType::Limiter)
                    .ok_or("лимитер не встал на мастер")?;
                let ceiling = Action::SetLimiter {
                    chain: ChainOf::Master,
                    effect: limiter,
                    limiter: Limiter {
                        ceiling_db: CEILING_DB,
                        ..Limiter::default()
                    },
                };
                if editor.apply(ceiling).is_none() {
                    return Err("потолок лимитера мастера не изменился".into());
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
                    .ok_or("Studio не запомнила готовый файл")?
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
                // истинный пик бывает чуть выше потолка: лимитер держит сэмплы, а не кривую между ними
                if (measured.true_peak_db - f64::from(CEILING_DB)).abs() > 0.5 {
                    return Err(format!(
                        "лимитер мастера держит {} дБ, а истинный пик готового файла {} дБ",
                        db_text(CEILING_DB),
                        db_text(measured.true_peak_db as f32)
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
                let filtered = matches!(
                    opened.tracks.first().and_then(|track| track.fx.first()).map(|e| &e.kind),
                    Some(EffectKind::Equalizer(eq)) if eq.bands.len() == 1
                );
                let limited = matches!(
                    opened.master.fx.first().map(|e| &e.kind),
                    Some(EffectKind::Limiter(limiter)) if limiter.ceiling_db == CEILING_DB
                );
                let same = opened.item_count() == 2 && named && filtered && limited;
                if !same || editor.session().is_dirty() {
                    return Err("проект открылся не таким, каким был сохранён".into());
                }
                let mp3 = self.dir.join("сжатая запись.mp3");
                std::fs::write(&mp3, probe::PACKED).map_err(|e| format!("запись пробного mp3: {e}"))?;
                self.app.editor.import_files(&[mp3]);
                if !self.app.editor.importing() {
                    return Err(self.said());
                }
                Ok(Some(Step::Unpack))
            }
            Step::Unpack => {
                let editor = &mut self.app.editor;
                if editor.importing() {
                    return Ok(None);
                }
                let laid = editor
                    .project()
                    .sources
                    .last()
                    .filter(|_| editor.project().item_count() == 3);
                let Some(source) = laid else {
                    return Err(self.said());
                };
                let info = editor.file_of(source.id).map(|file| file.info());
                let info = info.ok_or("рабочая копия записи не открылась")?;
                if (info.sample_rate, info.channels, info.frames) != (RATE, 1, u64::from(RATE)) {
                    return Err(format!(
                        "mp3 распакован не так: {} Гц, каналов {}, кадров {}",
                        info.sample_rate, info.channels, info.frames
                    ));
                }
                editor.undo();
                Ok(Some(Step::Lesson))
            }
            Step::Lesson => {
                self.start_lesson(ctx)?;
                Ok(Some(Step::LessonFile))
            }
            Step::LessonFile => {
                if !self.end_lesson(ctx)? {
                    return Ok(None);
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

    /// Что урок сказал ученику последним: этим объясняется, почему он не пошёл дальше.
    fn lesson_said(&self) -> String {
        let Some(lesson) = self.app.lesson() else {
            return "урока в окне нет".into();
        };
        let last = lesson
            .session()
            .map(|session| session.last_message().to_string())
            .filter(|message| !message.is_empty());
        lesson
            .flash()
            .map(str::to_string)
            .or(last)
            .unwrap_or_else(|| self.said())
    }

    /// Номер шага урока, с нуля.
    fn lesson_step(&self) -> Option<usize> {
        Some(self.app.lesson()?.session()?.active())
    }

    /// Пробный урок: первый экран, два шага руками и «Проверить» на третьем. Урок идёт в пробном
    /// режиме: вход через MChat ему не нужен, итог никуда не уходит, настройки MixPilot не читаются.
    fn start_lesson(&mut self, ctx: &egui::Context) -> Result<(), String> {
        let lesson =
            probe::write(&self.dir.join("уроки")).map_err(|e| format!("запись пробного урока: {e}"))?;
        let options = LessonOptions {
            lesson,
            students: Some(self.dir.join("ученики")),
            regime: Some(Regime::Learn),
            student: Some("Проверка сборки".into()),
            data: None,
        };
        let mock = |name: &str| (name == MOCK_ENV).then(|| "1".to_string());
        let setup = prepare(&options, &mock, None, env!("CARGO_PKG_VERSION"))?;
        let wake = ctx.clone();
        self.app.set_lesson(LessonRun::new(
            setup,
            Clock::system(),
            Arc::new(move || wake.request_repaint()),
        ));
        self.app.act(PaneAction::Start, ctx);
        if self.app.lesson().map(LessonRun::stage) != Some(Stage::Running) {
            return Err(format!("урок не начался: {}", self.said()));
        }

        // шаг 1: маркер с именем, потом мини-тест
        let editor = &mut self.app.editor;
        editor.set_cursor(Time::from_millis(1000));
        let marker = editor.add_marker().ok_or("маркер урока не встал")?;
        editor.rename_marker(marker, MARKER_NAME);
        self.app.act(PaneAction::AnswerStepQuiz(vec![Some(0)]), ctx);
        self.app.act(PaneAction::Next, ctx);
        if self.lesson_step() != Some(1) {
            return Err(format!("первый шаг не пройден: {}", self.lesson_said()));
        }

        // шаг 2: начало подрезано, элемент подвинут к началу проекта
        let editor = &mut self.app.editor;
        let item = editor
            .project()
            .tracks
            .first()
            .and_then(|track| track.items.first())
            .map(|item| item.id)
            .ok_or("в проекте урока нет записи")?;
        let cut = Time::from_millis(700);
        editor.apply(Action::TrimStart { item, to: cut });
        editor.apply(Action::Move {
            items: vec![item],
            delta: Time::ZERO - cut,
            track_delta: 0,
        });
        self.app.act(PaneAction::Next, ctx);
        if self.lesson_step() != Some(2) {
            return Err(format!("второй шаг не пройден: {}", self.lesson_said()));
        }

        // шаг 3: «Проверить» собирает готовый файл; он будет готов через несколько кадров
        self.app.act(PaneAction::Check, ctx);
        if self.app.lesson().and_then(LessonRun::awaiting).is_none() {
            return Err(format!(
                "готовый файл урока не начал собираться: {}",
                self.lesson_said()
            ));
        }
        Ok(())
    }

    /// Дождаться готового файла урока, закончить урок и убедиться, что отчёт записан. Возвращает
    /// `false`, пока ждать ещё нужно.
    fn end_lesson(&mut self, ctx: &egui::Context) -> Result<bool, String> {
        let Some(lesson) = self.app.lesson() else {
            return Err("урок пропал из окна".into());
        };
        if lesson.awaiting().is_some() {
            return Ok(false);
        }
        let session = lesson.session().ok_or("урок не начат")?;
        if lesson.stage() == Stage::Running {
            let failed: Vec<String> = session
                .checks_of(&session.step().id)
                .filter(|check| check.severity == Severity::Hard && check.status != Status::Ok)
                .map(|check| format!("{}: {} {}", check.message, check.value, check.detail))
                .collect();
            if !failed.is_empty() {
                return Err(format!(
                    "проверки готового файла не выполнены: {}",
                    failed.join("; ")
                ));
            }
            self.app.act(PaneAction::Next, ctx);
            self.app.act(PaneAction::AnswerQuiz(vec![Some(0)]), ctx);
            return Ok(false);
        }
        // урок кончился; волна его записи дочитывается, чтобы попасть на снимок окна
        if self.app.editor.busy() || lesson.busy() {
            return Ok(false);
        }
        if !completed(session) {
            return Err(format!("урок пройден не до конца: {}", self.lesson_said()));
        }
        let written = lesson
            .report()
            .and_then(|report| std::fs::metadata(report).ok())
            .is_some_and(|meta| meta.len() > 0);
        if !written {
            return Err(format!(
                "отчёт урока не записан: {}",
                lesson.problems().join("; ")
            ));
        }
        if self.app.editor.session().is_dirty() {
            return Err("работа ученика не сохранена в его проект".into());
        }
        let counts = counts(session);
        let quiz = session.quiz().map_or(String::new(), |quiz| {
            format!(", тест {} из {}", quiz.correct, quiz.total())
        });
        self.notes.push(format!(
            "Урок: пробный урок пройден от первого экрана до отчёта, проверок выполнено {} из {}{quiz}",
            counts.ok, counts.total
        ));
        Ok(true)
    }

    fn finish(&mut self, ctx: &egui::Context, result: Result<(), String>) {
        self.step = Step::Finished;
        // урок убирается с панели; пробные файлы больше не нужны, открытые записи сначала отпускаем
        self.app.act(PaneAction::Close, ctx);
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
                "Проверка пройдена: запись импортирована, спектрограмма построена и показана, звук \
                 шёл, индикаторы и микшер его показали, разрез, эквалайзер, лимитер мастера, маркер с \
                 именем, экспорт, сохранение и открытие проекта сработали, mp3 распакован и лёг на ленту, \
                 пробный урок пройден до отчёта."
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
    let panel = share(count(&[theme::panel()]));
    let item = share(count(&[theme::item(), theme::item_selected()]));
    let wave = share(count(&[theme::wave()]));
    if panel < 3.0 || item < 0.5 || wave < 0.2 {
        return Err(format!(
            "окно нарисовано не так, как ожидалось: панели занимают {panel:.2}% снимка, элементы {item:.2}%, \
             волна {wave:.2}%"
        ));
    }
    Ok(())
}
