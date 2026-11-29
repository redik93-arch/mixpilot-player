//! Окно редактора: меню, панель команд, лента, строка транспорта.

use crate::commands::Command;
use crate::dialogs::{Dialogs, PROJECT_EXTENSION};
use crate::editor::{db_text, Editor, ExportStage, Exported, NoticeKind, Saved};
use crate::theme;
use crate::timeline::Timeline;
use egui::{
    pos2, vec2, Align, Align2, Button, Color32, FontId, Layout, Painter, Rect, Response, RichText, Role,
    Sense, Shape, Stroke, Ui, ViewportCommand, WidgetInfo,
};
use mixpilot_editor_audio::Player;
use mixpilot_editor_core::{format_clock, MarkerId, Time};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// Что собирались сделать, когда выяснилось, что в проекте есть несохранённые правки.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Pending {
    New,
    /// Открыть проект: названный или тот, что выберут в окне.
    Open(Option<PathBuf>),
    Close,
}

enum Answer {
    Save,
    Discard,
    Cancel,
}

pub struct EditorApp {
    pub editor: Editor,
    timeline: Timeline,
    dialogs: Box<dyn Dialogs>,
    question: Option<Pending>,
    /// На вопрос о несохранённом уже ответили: окно можно закрывать.
    closing: bool,
    /// Заголовок, который сейчас стоит у окна.
    title: String,
    /// Открыто ли окно с измерениями готового файла.
    results_open: bool,
    /// Который по счёту готовый файл в нём уже показан: новый открывает окно сам.
    results_seen: u64,
}

impl EditorApp {
    /// Окно с пустым проектом. `player` — открытый выход на звуковую карту, `dialogs` — окна
    /// выбора файла.
    pub fn new(ctx: &egui::Context, player: Player, dialogs: Box<dyn Dialogs>) -> EditorApp {
        theme::apply(ctx);
        let mut editor = Editor::new(player);
        let wake = ctx.clone();
        editor.set_wake(Arc::new(move || wake.request_repaint()));
        EditorApp {
            editor,
            timeline: Timeline::default(),
            dialogs,
            question: None,
            closing: false,
            title: String::new(),
            results_open: false,
            results_seen: 0,
        }
    }

    /// Открыть то, что назвали при запуске или бросили в окно: проект или записи.
    pub fn open_paths(&mut self, paths: &[PathBuf], ctx: &egui::Context) {
        if paths.is_empty() {
            return;
        }
        let is_project = |path: &PathBuf| {
            path.extension()
                .is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case(PROJECT_EXTENSION))
        };
        match paths.iter().find(|p| is_project(p)) {
            Some(project) => self.guard(Pending::Open(Some(project.clone())), ctx),
            None => {
                self.editor.import_files(paths);
            }
        }
    }

    /// Работа, которой не нужен экран: забрать готовые волны, заметить конец проекта и конец
    /// экспорта. Вызывается перед каждым кадром, а пока окно свёрнуто — вместо него.
    pub fn background(&mut self, ctx: &egui::Context) {
        self.editor.tick();
        if !self.editor.busy() {
            return;
        }
        // пока идёт звук или фоновая работа, окно перерисовывается само, без движения мыши
        let hidden = ctx.input(|i| i.viewport().visible()) == Some(false);
        if self.editor.playing() && !hidden {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_millis(60));
        }
    }

    /// Нарисовать окно и обработать то, что сделал человек. Вызывается на каждый кадр.
    pub fn show(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();

        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        self.open_paths(&dropped, &ctx);

        if ctx.input(|i| i.viewport().close_requested()) && !self.closing && self.editor.session().is_dirty()
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.question = Some(Pending::Close);
        }
        if self.question.is_none() {
            self.shortcuts(&ctx);
        }

        egui::Panel::top("menu").show(ui, |ui| self.menu(ui));
        egui::Panel::top("toolbar").show(ui, |ui| self.toolbar(ui));
        egui::Panel::bottom("transport").show(ui, |ui| self.transport(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| self.timeline.show(ui, &mut self.editor));
        self.results(&ctx);
        self.ask(&ctx);

        let title = self.editor.title();
        if title != self.title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    // ---- команды ----

    /// Можно ли сейчас выполнить команду: неактивные пункты меню серые.
    pub fn enabled(&self, command: Command) -> bool {
        let editor = &self.editor;
        match command {
            Command::Save => editor.session().is_dirty() || editor.session().file().is_none(),
            Command::Export => !editor.project().end().is_zero() && editor.export_progress().is_none(),
            Command::Results => editor.last_export().is_some(),
            Command::Undo => editor.session().can_undo(),
            Command::Redo => editor.session().can_redo(),
            Command::Delete | Command::RippleDelete => !editor.selection().is_empty(),
            Command::Split | Command::SelectAll | Command::ZoomFit => editor.project().item_count() > 0,
            Command::StopReturn => editor.playing(),
            _ => true,
        }
    }

    /// Название пункта меню. У отмены в нём видно, что именно отменится.
    fn label(&self, command: Command) -> String {
        match command {
            Command::Undo => match self.editor.session().undo_label() {
                Some(what) => format!("Отменить: {what}"),
                None => "Отменить".into(),
            },
            Command::Redo => match self.editor.session().redo_label() {
                Some(what) => format!("Вернуть: {what}"),
                None => "Вернуть".into(),
            },
            other => other.label().into(),
        }
    }

    pub fn run(&mut self, command: Command, ctx: &egui::Context) {
        match command {
            Command::New => self.guard(Pending::New, ctx),
            Command::Open => self.guard(Pending::Open(None), ctx),
            Command::Save => {
                self.save();
            }
            Command::SaveAs => {
                self.save_as();
            }
            Command::Import => {
                let paths = self.dialogs.import_audio();
                if !paths.is_empty() {
                    self.editor.import_files(&paths);
                } else {
                    self.no_dialogs("Перетащите запись WAV в окно редактора.");
                }
            }
            Command::Export => {
                let name = format!("{}.wav", self.editor.project_name());
                match self.dialogs.export_audio(&name) {
                    Some(path) => {
                        self.editor.export_wav(&path);
                    }
                    None => self.no_dialogs("Готовый файл в этой сборке можно записать только в Windows."),
                }
            }
            Command::Quit => ctx.send_viewport_cmd(ViewportCommand::Close),
            Command::Undo => self.editor.undo(),
            Command::Redo => self.editor.redo(),
            Command::Split => self.editor.split(),
            Command::Delete => self.editor.delete(false),
            Command::RippleDelete => self.editor.delete(true),
            Command::SelectAll => self.editor.select_all(),
            Command::Marker => {
                self.editor.add_marker();
            }
            Command::NamedMarker => {
                if let Some(marker) = self.editor.add_marker() {
                    self.timeline.name_marker(&mut self.editor, marker);
                }
            }
            Command::PlayStop => self.editor.toggle_play(),
            Command::StopReturn => self.editor.stop_and_return(),
            Command::GoStart => self.editor.go_start(),
            Command::GoEnd => self.editor.go_end(),
            Command::ZoomIn => self.editor.zoom(1.5),
            Command::ZoomOut => self.editor.zoom(1.0 / 1.5),
            Command::ZoomFit => self.editor.zoom_fit(),
            Command::Results => self.results_open = !self.results_open,
        }
    }

    /// В окне выбора ничего не выбрали. Если окон на этой системе нет вовсе, подсказать, как быть.
    fn no_dialogs(&mut self, advice: &str) {
        if !self.dialogs.available() {
            self.editor.notify(
                NoticeKind::Warning,
                format!("На этой системе нет окна выбора файла. {advice}"),
            );
        }
    }

    fn save(&mut self) -> bool {
        match self.editor.save() {
            Saved::Done => true,
            Saved::Failed => false,
            Saved::NeedsPath => self.save_as(),
        }
    }

    fn save_as(&mut self) -> bool {
        let name = format!("{}.{PROJECT_EXTENSION}", self.editor.project_name());
        match self.dialogs.save_project(&name) {
            Some(path) => self.editor.save_as(&path),
            None => {
                self.no_dialogs("Запустите редактор с именем файла проекта, чтобы сохранять в него.");
                false
            }
        }
    }

    /// Сделать то, что заменит открытый проект, но сначала спросить о несохранённых правках.
    fn guard(&mut self, pending: Pending, ctx: &egui::Context) {
        if self.editor.session().is_dirty() {
            self.question = Some(pending);
        } else {
            self.proceed(pending, ctx);
        }
    }

    fn proceed(&mut self, pending: Pending, ctx: &egui::Context) {
        match pending {
            Pending::New => self.editor.new_project(),
            Pending::Open(path) => match path.or_else(|| self.dialogs.open_project()) {
                Some(path) => {
                    self.editor.open_project(&path);
                }
                None => self.no_dialogs("Перетащите файл проекта в окно редактора."),
            },
            Pending::Close => {
                self.closing = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }

    /// Ждёт ли окно ответа на вопрос о несохранённых правках.
    pub fn asking(&self) -> bool {
        self.question.is_some()
    }

    /// Имя какого маркера сейчас набирают на линейке.
    pub fn naming_marker(&self) -> Option<MarkerId> {
        self.timeline.naming()
    }

    fn ask(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.question.clone() else {
            return;
        };
        let name = self.editor.project_name();
        let mut answer = None;
        let modal = egui::Modal::new(egui::Id::unique("unsaved")).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.heading("Сохранить изменения?");
            ui.add_space(4.0);
            ui.label(format!("В проекте «{name}» есть несохранённые правки."));
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.button("Сохранить").clicked() {
                    answer = Some(Answer::Save);
                }
                if ui.button("Не сохранять").clicked() {
                    answer = Some(Answer::Discard);
                }
                if ui.button("Отмена").clicked() {
                    answer = Some(Answer::Cancel);
                }
            });
        });
        if modal.should_close() && answer.is_none() {
            answer = Some(Answer::Cancel);
        }
        match answer {
            Some(Answer::Save) => {
                self.question = None;
                if self.save() {
                    self.proceed(pending, ctx);
                }
            }
            Some(Answer::Discard) => {
                self.question = None;
                self.proceed(pending, ctx);
            }
            Some(Answer::Cancel) => self.question = None,
            None => {}
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        // пока человек печатает имя или число, клавиши принадлежат полю ввода. Рамка на кнопке,
        // которую переводит Tab, клавиш не отнимает: пробел по-прежнему пускает звук
        if ctx.text_edit_focused() {
            return;
        }
        for command in Command::ALL {
            // нажатие и повторы зажатой клавиши забираются из событий кадра: до кнопок окна они
            // не доходят. Лишние Shift и Alt клавише не мешают, как и в самом egui
            let (pressed, held) = ctx.input_mut(|input| {
                let (mut pressed, mut held) = (false, false);
                input.events.retain(|event| match event {
                    egui::Event::Key {
                        key,
                        modifiers,
                        pressed: true,
                        repeat,
                        ..
                    } if command
                        .shortcuts()
                        .iter()
                        .any(|s| s.logical_key == *key && modifiers.matches_logically(s.modifiers)) =>
                    {
                        if *repeat {
                            held = true;
                        } else {
                            pressed = true;
                        }
                        false
                    }
                    _ => true,
                });
                (pressed, held)
            });
            if (pressed || (held && command.repeats())) && self.enabled(command) {
                self.run(command, ctx);
            }
        }
    }

    // ---- части окна ----

    fn menu_item(&mut self, ui: &mut Ui, command: Command) {
        let mut button = Button::new(self.label(command));
        if let Some(keys) = command.shortcut_text() {
            button = button.shortcut_text(keys);
        }
        if ui.add_enabled(self.enabled(command), button).clicked() {
            ui.close();
            let ctx = ui.ctx().clone();
            self.run(command, &ctx);
        }
    }

    fn menu(&mut self, ui: &mut Ui) {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("Файл", |ui| {
                for command in [Command::New, Command::Open, Command::Save, Command::SaveAs] {
                    self.menu_item(ui, command);
                }
                ui.separator();
                self.menu_item(ui, Command::Import);
                self.menu_item(ui, Command::Export);
                ui.separator();
                self.menu_item(ui, Command::Quit);
            });
            ui.menu_button("Правка", |ui| {
                self.menu_item(ui, Command::Undo);
                self.menu_item(ui, Command::Redo);
                ui.separator();
                for command in [Command::Split, Command::Delete, Command::RippleDelete] {
                    self.menu_item(ui, command);
                }
                ui.separator();
                self.menu_item(ui, Command::SelectAll);
                ui.separator();
                self.menu_item(ui, Command::Marker);
                self.menu_item(ui, Command::NamedMarker);
            });
            ui.menu_button("Вид", |ui| {
                for command in [Command::ZoomIn, Command::ZoomOut, Command::ZoomFit] {
                    self.menu_item(ui, command);
                }
                ui.separator();
                self.menu_item(ui, Command::Results);
            });
            ui.menu_button("Транспорт", |ui| {
                for command in [
                    Command::PlayStop,
                    Command::StopReturn,
                    Command::GoStart,
                    Command::GoEnd,
                ] {
                    self.menu_item(ui, command);
                }
            });
        });
    }

    /// Кнопка панели: короткое название, а в подсказке полное и клавиши.
    fn tool(&mut self, ui: &mut Ui, command: Command, text: &str) {
        let hint = match command.shortcut_text() {
            Some(keys) => format!("{} ({keys})", self.label(command)),
            None => self.label(command),
        };
        let response = ui
            .add_enabled(self.enabled(command), Button::new(text))
            .on_hover_text(hint);
        if response.clicked() {
            let ctx = ui.ctx().clone();
            self.run(command, &ctx);
        }
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        ui.add_space(3.0);
        ui.horizontal(|ui| {
            self.tool(ui, Command::Import, "Импорт");
            self.tool(ui, Command::Export, "Экспорт");
            ui.separator();
            self.tool(ui, Command::Undo, "Отменить");
            self.tool(ui, Command::Redo, "Вернуть");
            ui.separator();
            self.tool(ui, Command::Split, "Разрезать");
            self.tool(ui, Command::Delete, "Удалить");
            self.tool(ui, Command::Marker, "Маркер");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.tool(ui, Command::ZoomFit, "Весь проект");
                self.tool(ui, Command::ZoomIn, "Крупнее");
                self.tool(ui, Command::ZoomOut, "Мельче");
            });
        });
        ui.add_space(3.0);
    }

    fn transport(&mut self, ui: &mut Ui) {
        ui.add_space(5.0);
        ui.horizontal(|ui| {
            let ctx = ui.ctx().clone();
            if icon_button(ui, "В начало", "В начало (Home)", false, paint_to_start).clicked() {
                self.run(Command::GoStart, &ctx);
            }
            let playing = self.editor.playing();
            let (label, hint) = if playing {
                ("Стоп", "Стоп (Пробел)")
            } else {
                ("Пуск", "Пуск (Пробел)")
            };
            let paint = if playing { paint_stop } else { paint_play };
            if icon_button(ui, label, hint, playing, paint).clicked() {
                self.run(Command::PlayStop, &ctx);
            }
            if icon_button(ui, "В конец", "В конец (End)", false, paint_to_end).clicked() {
                self.run(Command::GoEnd, &ctx);
            }
            ui.add_space(8.0);
            let clock = format_clock(self.editor.now());
            ui.label(
                RichText::new(clock)
                    .font(FontId::monospace(20.0))
                    .color(if playing { theme::PLAYHEAD } else { theme::TEXT }),
            )
            .on_hover_text("Место курсора, а во время звука — место, которое звучит");
            ui.add_space(12.0);

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let output = self
                    .editor
                    .player()
                    .output_name()
                    .unwrap_or("нет выхода")
                    .to_string();
                ui.label(RichText::new(output).color(theme::TEXT_FAINT))
                    .on_hover_text("Куда идёт звук");
                ui.label(RichText::new(self.editor.summary()).color(theme::TEXT_DIM))
                    .on_hover_text("Частота проекта и его длина");
                ui.separator();
                if let Some(progress) = self.editor.export_progress() {
                    if ui.button("Отмена").clicked() {
                        self.editor.cancel_export();
                    }
                    let stage = match self.editor.export_stage() {
                        Some(ExportStage::Measuring) => "Измерение",
                        _ => "Экспорт",
                    };
                    ui.add(
                        egui::ProgressBar::new(progress)
                            .desired_width(160.0)
                            .text(format!("{stage}: {:.0}%", progress * 100.0)),
                    );
                }
                // сообщение занимает всё место, что осталось между часами и правым краем
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    if let Some(notice) = self.editor.notice() {
                        let color = match notice.kind {
                            NoticeKind::Info => theme::TEXT_DIM,
                            NoticeKind::Warning => theme::WARNING,
                            NoticeKind::Error => theme::ERROR,
                        };
                        ui.add(egui::Label::new(RichText::new(&notice.text).color(color)).truncate())
                            .on_hover_text(&notice.text);
                    }
                });
            });
        });
        ui.add_space(5.0);
    }
}

/// Сколько мест щелчков показывает окно измерений.
const CLICKS_SHOWN: usize = 4;

impl EditorApp {
    /// Окно с измерениями готового файла: что на самом деле легло на диск.
    fn results(&mut self, ctx: &egui::Context) {
        let count = self.editor.export_count();
        if count != self.results_seen {
            // новый готовый файл показывает свои измерения сам
            self.results_seen = count;
            self.results_open = true;
        }
        let Some(exported) = self.editor.last_export() else {
            self.results_open = false;
            return;
        };
        if !self.results_open {
            return;
        }
        let mut open = true;
        let mut jump = None;
        // над строкой транспорта, у правого края
        let corner = ctx.content_rect().right_bottom() - vec2(14.0, 68.0);
        egui::Window::new("Готовый файл")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .pivot(Align2::RIGHT_BOTTOM)
            .default_pos(corner)
            .show(ctx, |ui| jump = results_table(ui, exported));
        self.results_open = open;
        if let Some(time) = jump {
            self.editor.set_cursor(time);
            let width = self.editor.lane_width;
            self.editor.view.reveal(time, width);
        }
    }
}

/// Секунды для показа: два знака и запятая.
fn seconds_text(seconds: f64) -> String {
    format!("{seconds:.2} с").replace('.', ",")
}

/// Строки окна измерений. Возвращает место щелчка, на которое нажали: туда нужно поставить курсор.
fn results_table(ui: &mut Ui, exported: &Exported) -> Option<Time> {
    let mut jump = None;
    let name = exported
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    ui.label(RichText::new(name).strong())
        .on_hover_text(exported.path.display().to_string());
    ui.add_space(4.0);
    let row = |ui: &mut Ui, name: &str, hint: &str, value: RichText| {
        ui.label(RichText::new(name).color(theme::TEXT_DIM))
            .on_hover_text(hint);
        ui.label(value);
        ui.end_row();
    };
    egui::Grid::new("results")
        .num_columns(2)
        .spacing(vec2(18.0, 5.0))
        .show(ui, |ui| {
            row(ui, "Длина", "Длина готового файла", format_clock(exported.length).into());
            let Ok(measure) = &exported.measure else {
                return;
            };
            row(
                ui,
                "Громкость",
                "Громкость всего файла по EBU R 128 (интегральная)",
                format!("{} LUFS", db_text(measure.lufs_integrated as f32)).into(),
            );
            row(
                ui,
                "Истинный пик",
                "Наибольшее значение волны, считая и то, что между сэмплами",
                format!("{} dBTP", db_text(measure.true_peak_db as f32)).into(),
            );
            let clipping = if measure.clip_runs == 0 {
                RichText::new("нет")
            } else {
                RichText::new(format!(
                    "мест: {}, сэмплов: {}",
                    measure.clip_runs, measure.clipped_samples
                ))
                .color(theme::WARNING)
            };
            row(
                ui,
                "Перегруз",
                "Места, где два и больше сэмплов подряд стоят на полной шкале",
                clipping,
            );
            row(
                ui,
                "Тишина в начале",
                "Сколько секунд в начале файла тише −60 дБFS",
                seconds_text(measure.leading_silence).into(),
            );
            row(
                ui,
                "Тишина в конце",
                "Сколько секунд в конце файла тише −60 дБFS",
                seconds_text(measure.trailing_silence).into(),
            );
            ui.label(RichText::new("Щелчки").color(theme::TEXT_DIM))
                .on_hover_text(
                    "Разрывы волны: стык или начало звука без фейда. Нажмите на время, чтобы поставить туда курсор.",
                );
            if measure.clicks == 0 {
                ui.label("нет");
            } else {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(measure.clicks.to_string()).color(theme::WARNING));
                    for seconds in measure.click_times.iter().take(CLICKS_SHOWN) {
                        let time = Time::from_secs_f64(*seconds);
                        if ui.link(format_clock(time)).clicked() {
                            jump = Some(time);
                        }
                    }
                    if measure.clicks > CLICKS_SHOWN {
                        ui.label("…");
                    }
                });
            }
            ui.end_row();
        });
    if let Err(why) = &exported.measure {
        ui.add_space(4.0);
        ui.label(RichText::new(format!("Измерения нет: {why}.")).color(theme::WARNING));
    }
    jump
}

impl eframe::App for EditorApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.background(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

/// Кнопка со значком, нарисованным линиями: шрифт со значками редактору не нужен.
fn icon_button(
    ui: &mut Ui,
    label: &str,
    hint: &str,
    active: bool,
    paint: fn(&Painter, Rect, Color32),
) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(38.0, 28.0), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    let fill = if active {
        theme::PLAYHEAD.gamma_multiply(0.3)
    } else {
        ui.style().interact(&response).weak_bg_fill
    };
    ui.painter().rect_filled(rect, 5.0, fill);
    let side = 12.0;
    let icon = Rect::from_center_size(rect.center(), vec2(side, side));
    paint(
        ui.painter(),
        icon,
        if active { theme::PLAYHEAD } else { theme::TEXT },
    );
    response.on_hover_text(hint)
}

fn paint_play(painter: &Painter, rect: Rect, color: Color32) {
    painter.add(Shape::convex_polygon(
        vec![
            rect.left_top(),
            pos2(rect.right(), rect.center().y),
            rect.left_bottom(),
        ],
        color,
        Stroke::NONE,
    ));
}

fn paint_stop(painter: &Painter, rect: Rect, color: Color32) {
    painter.rect_filled(rect.shrink(0.5), 1.5, color);
}

fn paint_to_start(painter: &Painter, rect: Rect, color: Color32) {
    let bar = Rect::from_min_max(rect.left_top(), pos2(rect.left() + 2.5, rect.bottom()));
    painter.rect_filled(bar, 0.5, color);
    painter.add(Shape::convex_polygon(
        vec![
            rect.right_top(),
            pos2(rect.left() + 3.5, rect.center().y),
            rect.right_bottom(),
        ],
        color,
        Stroke::NONE,
    ));
}

fn paint_to_end(painter: &Painter, rect: Rect, color: Color32) {
    let bar = Rect::from_min_max(pos2(rect.right() - 2.5, rect.top()), rect.right_bottom());
    painter.rect_filled(bar, 0.5, color);
    painter.add(Shape::convex_polygon(
        vec![
            rect.left_top(),
            pos2(rect.right() - 3.5, rect.center().y),
            rect.left_bottom(),
        ],
        color,
        Stroke::NONE,
    ));
}
