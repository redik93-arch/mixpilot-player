//! Окно эффектов дорожки (FX): слева цепочка эффектов, справа настройки выбранного. У эквалайзера
//! график с ручками полос и таблица полос, у шумоподавления отпечаток шума, у гейта порог и времена.
//!
//! Числа в окне тянут или набирают, как громкость дорожки: пока жест идёт, изменение видно и
//! слышно, а в историю оно ложится одним шагом, когда жест кончился. Escape бросает его.

use crate::editor::{capitalize, db_text, seconds_text, Editor};
use crate::theme;
use crate::timeline::{parse_db, HEADER_WIDTH};
use egui::{
    pos2, vec2, Align, Align2, Button, DragValue, FontId, Grid, Id, Key, Layout, Painter, Pos2, Rect,
    Response, RichText, Role, Sense, Shape, Stroke, Ui, Vec2, WidgetInfo,
};
use mixpilot_editor_audio::equalizer_response;
use mixpilot_editor_core::effect::{
    hertz_text, BANDS_MAX, BAND_GAIN_MAX_DB, FREQ_MAX, FREQ_MIN, GATE_RANGE_MAX_DB, GATE_THRESHOLD_MIN_DB,
    NOISE_THRESHOLD_MAX_DB, REDUCTION_MAX_DB, WIDTH_MAX, WIDTH_MIN,
};
use mixpilot_editor_core::{
    format_clock, Action, Band, BandKind, Denoise, Effect, EffectId, EffectKind, EffectType, Equalizer, Gate,
    Track, TrackId,
};
use std::ops::RangeInclusive;

/// Ширина цепочки эффектов слева.
const CHAIN_WIDTH: f32 = 290.0;
/// Размер графика эквалайзера и отпечатка шума.
const GRAPH_SIZE: Vec2 = vec2(440.0, 170.0);
/// Шкала графика эквалайзера по громкости: от −24 до +24 дБ.
const GRAPH_DB: f32 = 24.0;
/// Радиус ручки полосы на графике.
const HANDLE_RADIUS: f32 = 7.5;
/// На каком расстоянии от ручки полосы указатель её берёт.
const HANDLE_PX: f32 = 11.0;
/// Сетка графика по частоте: где линии и что под ними написано.
const FREQ_GRID: [(f32, &str); 8] = [
    (50.0, "50"),
    (100.0, "100"),
    (200.0, "200"),
    (500.0, "500"),
    (1000.0, "1к"),
    (2000.0, "2к"),
    (5000.0, "5к"),
    (10_000.0, "10к"),
];

/// Окно эффектов. Какая дорожка в нём открыта и какой эффект выбран, помнит редактор: окно только
/// показывает их и переводит щелчки в его команды.
#[derive(Default)]
pub struct EffectsWindow {
    /// Изменение, которое сейчас тянут или набирают, и поле, в котором это делают.
    pending: Option<(Id, Action)>,
    /// Поле с изменением нарисовано в этом кадре: если нет, его жест брошен.
    pending_seen: bool,
    /// Полоса, ручку которой тянут на графике.
    handle: Option<usize>,
}

/// Как показывать и читать число в поле.
struct Field {
    range: RangeInclusive<f32>,
    speed: f64,
    text: fn(f64) -> String,
    parse: fn(&str) -> Option<f64>,
}

fn decibels(value: f64) -> String {
    format!("{} дБ", db_text(value as f32))
}

/// Глубина: без знака, она всегда вниз.
fn depth(value: f64) -> String {
    format!("{} дБ", db_text(value as f32).trim_start_matches('+'))
}

fn millis(value: f64) -> String {
    if value < 10.0 {
        format!("{value:.1} мс").replace('.', ",")
    } else {
        format!("{} мс", value.round())
    }
}

fn octaves(value: f64) -> String {
    format!("{value:.2} окт").replace('.', ",")
}

/// Частота в поле: точнее, чем в подписях, чтобы было видно, как она меняется под мышью.
fn hertz_field(value: f64) -> String {
    if value < 1000.0 {
        format!("{} Гц", value.round())
    } else if value < 10_000.0 {
        format!("{:.2} кГц", value / 1000.0).replace('.', ",")
    } else {
        format!("{:.1} кГц", value / 1000.0).replace('.', ",")
    }
}

/// Прочитать набранную частоту: «100», «100 Гц», «2,87 кГц», «2.87k», «3к».
pub fn parse_hertz(text: &str) -> Option<f64> {
    let text = text.trim().to_lowercase().replace(',', ".").replace(' ', "");
    let (number, scale) = if let Some(rest) = text
        .strip_suffix("кгц")
        .or_else(|| text.strip_suffix("khz"))
        .or_else(|| text.strip_suffix('к'))
        .or_else(|| text.strip_suffix('k'))
    {
        (rest, 1000.0)
    } else {
        let rest = text
            .strip_suffix("гц")
            .or_else(|| text.strip_suffix("hz"))
            .unwrap_or(&text);
        (rest, 1.0)
    };
    let value: f64 = number.parse().ok()?;
    value.is_finite().then_some(value * scale)
}

const FREQ: Field = Field {
    range: FREQ_MIN..=FREQ_MAX,
    speed: 1.0,
    text: hertz_field,
    parse: parse_hertz,
};

const BAND_GAIN: Field = Field {
    range: -BAND_GAIN_MAX_DB..=BAND_GAIN_MAX_DB,
    speed: 0.1,
    text: decibels,
    parse: parse_db,
};

const WIDTH: Field = Field {
    range: WIDTH_MIN..=WIDTH_MAX,
    speed: 0.01,
    text: octaves,
    parse: parse_db,
};

// ---------------------------------------------------------------- график

/// Место частоты на графике: шкала логарифмическая, от 20 Гц до 20 кГц.
fn x_of(rect: Rect, hz: f32) -> f32 {
    let share = (hz.max(FREQ_MIN) / FREQ_MIN).ln() / (FREQ_MAX / FREQ_MIN).ln();
    rect.left() + rect.width() * share
}

fn hz_of(rect: Rect, x: f32) -> f32 {
    let share = ((x - rect.left()) / rect.width()).clamp(0.0, 1.0);
    FREQ_MIN * (FREQ_MAX / FREQ_MIN).powf(share)
}

/// Высота на графике для громкости в шкале `low..=high`; поля сверху и снизу — под подписи.
fn y_of(rect: Rect, db: f32, low: f32, high: f32) -> f32 {
    let share = (db.clamp(low, high) - low) / (high - low);
    rect.bottom() - 16.0 - share * (rect.height() - 24.0)
}

fn db_of(rect: Rect, y: f32, low: f32, high: f32) -> f32 {
    let share = (rect.bottom() - 16.0 - y) / (rect.height() - 24.0);
    low + share.clamp(0.0, 1.0) * (high - low)
}

/// Частоты графика, по одной на точку ширины.
fn graph_freqs(rect: Rect) -> Vec<f64> {
    let n = rect.width().max(2.0) as usize;
    (0..n)
        .map(|i| {
            f64::from(hz_of(
                rect,
                rect.left() + rect.width() * i as f32 / (n - 1) as f32,
            ))
        })
        .collect()
}

/// Фон графика, сетка частот и подписи громкости слева.
fn grid(painter: &Painter, rect: Rect, low: f32, high: f32, levels: &[(f32, String)]) {
    painter.rect_filled(rect, 4.0, theme::lane());
    let faint = Stroke::new(1.0, theme::lane_line());
    let font = FontId::proportional(10.5);
    for (hz, label) in FREQ_GRID {
        let x = x_of(rect, hz);
        painter.vline(x, rect.y_range(), faint);
        painter.text(
            pos2(x, rect.bottom() - 3.0),
            Align2::CENTER_BOTTOM,
            label,
            font.clone(),
            theme::text_faint(),
        );
    }
    for (db, label) in levels {
        let y = y_of(rect, *db, low, high);
        painter.hline(rect.x_range(), y, faint);
        painter.text(
            pos2(rect.left() + 4.0, y - 1.0),
            Align2::LEFT_BOTTOM,
            label,
            font.clone(),
            theme::text_faint(),
        );
    }
}

/// Где на графике стоит ручка полосы: у полос с усилением — на их усилении, у фильтров и выреза
/// — на кривой, на их частоте.
fn handle_pos(rect: Rect, band: &Band, curve_db: f32) -> Pos2 {
    let db = if band.kind.has_gain() {
        band.gain_db
    } else {
        curve_db
    };
    pos2(
        x_of(rect, band.freq),
        y_of(rect, db, -GRAPH_DB, GRAPH_DB).clamp(rect.top() + 8.0, rect.bottom() - 18.0),
    )
}

impl EffectsWindow {
    /// Нарисовать окно, если оно открыто. Вызывается на каждый кадр.
    pub fn show(&mut self, ctx: &egui::Context, editor: &mut Editor) {
        let Some(track_id) = editor.effects_track() else {
            self.drop_pending(editor);
            return;
        };
        // то, что видно и слышно: во время жеста в нём уже новое число
        let project = editor.shown_snapshot();
        let Some(index) = project.track_index(track_id) else {
            return;
        };
        let track = &project.tracks[index];
        let rate = project.sample_rate;
        self.pending_seen = false;
        let mut open = true;
        let corner = ctx.content_rect().left_top() + vec2(HEADER_WIDTH + 24.0, 96.0);
        egui::Window::new(format!("Эффекты дорожки {} · {}", index + 1, track.name))
            .id(Id::unique("effects-window"))
            .open(&mut open)
            .collapsible(false)
            .auto_sized()
            .default_pos(corner)
            .show(ctx, |ui| {
                let row = ui.horizontal_top(|ui| {
                    let chain = ui.vertical(|ui| {
                        ui.set_width(CHAIN_WIDTH);
                        self.chain(ui, editor, track);
                    });
                    ui.add_space(14.0);
                    ui.vertical(|ui| {
                        ui.set_width(GRAPH_SIZE.x);
                        match editor.chosen_effect().and_then(|id| track.effect(id)) {
                            Some(effect) => self.settings(ui, editor, track.id, effect, rate),
                            None => {
                                ui.label(
                                    "Эффектов на дорожке нет. Нажмите «Добавить эффект»: эквалайзер \
                                     уберёт гул и звон, шумоподавление вычтет ровный шум, гейт закроет \
                                     паузы.",
                                );
                            }
                        }
                    });
                    chain.response.rect.right() + 7.0 + ui.spacing().item_spacing.x / 2.0
                });
                // черта между цепочкой и настройками: высотой с то, что нарисовано, а не с окно
                ui.painter().vline(
                    row.inner,
                    row.response.rect.y_range(),
                    Stroke::new(1.0, theme::panel_edge()),
                );
            });
        if self.pending.is_some() && !self.pending_seen {
            // поле с незаконченным жестом пропало: выбрали другой эффект или его не стало
            self.drop_pending(editor);
        }
        if !open {
            self.drop_pending(editor);
            editor.close_effects();
        }
    }

    /// Бросить незаконченный жест: на экране и в звуке снова то, что записано.
    fn drop_pending(&mut self, editor: &mut Editor) {
        if self.pending.take().is_some() {
            editor.end_preview();
        }
        self.handle = None;
    }

    /// Жест над полем `response`. `changed` — действие, которое поле дало в этом кадре.
    fn follow(&mut self, ui: &Ui, editor: &mut Editor, response: &Response, changed: Option<Action>) {
        if let Some(action) = changed {
            editor.preview(&action);
            self.pending = Some((response.id, action));
        }
        if !self.pending.as_ref().is_some_and(|(id, _)| *id == response.id) {
            return;
        }
        self.pending_seen = true;
        let finished =
            response.drag_stopped() || response.lost_focus() || !(response.dragged() || response.has_focus());
        if !finished {
            return;
        }
        let Some((_, action)) = self.pending.take() else {
            return;
        };
        // Escape бросает набранное число, как у громкости дорожки, и протяжку: её egui прерывает сам
        let dropped =
            (response.lost_focus() || response.drag_stopped()) && ui.input(|i| i.key_pressed(Key::Escape));
        if !dropped && editor.previewing() {
            // звук уже идёт с новым числом: возвращать прежнее перед записью незачем
            editor.apply(action);
        } else {
            editor.end_preview();
        }
    }

    /// Поле с числом: его тянут в сторону или щёлкают и набирают.
    #[allow(clippy::too_many_arguments)]
    fn number(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        value: f32,
        field: &Field,
        speed: Option<f64>,
        label: String,
        hint: &str,
        action: impl FnOnce(f32) -> Action,
    ) {
        let mut edited = value;
        let (text, parse) = (field.text, field.parse);
        let response = ui
            .add(
                DragValue::new(&mut edited)
                    .range(field.range.clone())
                    .speed(speed.unwrap_or(field.speed))
                    .custom_formatter(move |v, _| text(v))
                    .custom_parser(parse),
            )
            .on_hover_text(hint);
        response.widget_info(|| {
            let mut info = WidgetInfo::drag_value(true, f64::from(edited));
            info.label = Some(label.clone());
            info
        });
        let changed = (edited != value).then(|| action(edited));
        self.follow(ui, editor, &response, changed);
    }

    // ---------------------------------------------------------------- цепочка

    fn chain(&mut self, ui: &mut Ui, editor: &mut Editor, track: &Track) {
        ui.label(RichText::new("Звук идёт по цепочке сверху вниз").color(theme::text_dim()));
        ui.add_space(2.0);
        let count = track.fx.len();
        for (place, effect) in track.fx.iter().enumerate() {
            ui.horizontal(|ui| {
                let mut enabled = effect.enabled;
                let hint = if effect.enabled {
                    "Эффект включён. Снимите галочку, чтобы поставить его в обход (bypass): звук пойдёт \
                     мимо, настройки останутся"
                } else {
                    "Эффект в обходе (bypass): звук идёт мимо него. Поставьте галочку, чтобы включить"
                };
                let check = ui.checkbox(&mut enabled, "").on_hover_text(hint);
                check.widget_info(|| {
                    WidgetInfo::selected(
                        Role::CheckBox,
                        true,
                        effect.enabled,
                        format!("Эффект {} включён", place + 1),
                    )
                });
                if check.changed() {
                    editor.set_effect_enabled(track.id, effect.id, enabled);
                }
                let chosen = editor.chosen_effect() == Some(effect.id);
                let mut name = RichText::new(format!("{}. {}", place + 1, effect.title()));
                if !effect.enabled {
                    name = name.color(theme::text_faint()).strikethrough();
                }
                let hint = format!(
                    "{} ({}): {}",
                    effect.title(),
                    effect.kind.kind().english(),
                    effect.kind.describe()
                );
                // кнопки справа, а имя занимает то, что осталось, и обрезается многоточием. Высота
                // строки задана: иначе раскладка справа налево заняла бы всю высоту окна
                let row = vec2(ui.available_width(), ui.spacing().interact_size.y);
                ui.allocate_ui_with_layout(row, Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let remove = ui
                        .add(Button::new("×").small())
                        .on_hover_text("Убрать эффект из цепочки");
                    remove.widget_info(|| {
                        WidgetInfo::labeled(Role::Button, true, format!("Убрать эффект {}", place + 1))
                    });
                    if remove.clicked() {
                        editor.remove_effect(track.id, effect.id);
                    }
                    let down = ui
                        .add_enabled(place + 1 < count, Button::new("↓").small())
                        .on_hover_text("Ниже: звук придёт в этот эффект позже");
                    down.widget_info(|| {
                        WidgetInfo::labeled(
                            Role::Button,
                            place + 1 < count,
                            format!("Ниже эффект {}", place + 1),
                        )
                    });
                    if down.clicked() {
                        editor.move_effect(track.id, effect.id, place + 1);
                    }
                    let up = ui
                        .add_enabled(place > 0, Button::new("↑").small())
                        .on_hover_text("Выше: звук придёт в этот эффект раньше");
                    up.widget_info(|| {
                        WidgetInfo::labeled(Role::Button, place > 0, format!("Выше эффект {}", place + 1))
                    });
                    if up.clicked() {
                        editor.move_effect(track.id, effect.id, place - 1);
                    }
                    ui.add_space(4.0);
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let response = ui
                            .add(Button::selectable(chosen, name).truncate())
                            .on_hover_text(hint);
                        if response.clicked() {
                            editor.choose_effect(effect.id);
                        }
                    });
                });
            });
        }
        ui.add_space(4.0);
        ui.menu_button("Добавить эффект", |ui| {
            for kind in EffectType::ALL {
                let response = ui.button(kind.title()).on_hover_text(format!(
                    "{} ({})",
                    capitalize(kind.hint()),
                    kind.english()
                ));
                if response.clicked() {
                    editor.add_effect(track.id, kind);
                    ui.close();
                }
            }
        });
        ui.add_space(4.0);
        ui.label(
            RichText::new("Потом звук идёт через громкость и панораму дорожки").color(theme::text_faint()),
        );
    }

    // ---------------------------------------------------------------- настройки

    fn settings(&mut self, ui: &mut Ui, editor: &mut Editor, track: TrackId, effect: &Effect, rate: u32) {
        ui.horizontal(|ui| {
            ui.heading(effect.title())
                .on_hover_text(effect.kind.kind().english());
            if !effect.enabled {
                ui.label(RichText::new("в обходе").color(theme::warning()));
            }
        });
        ui.label(RichText::new(capitalize(effect.kind.kind().hint())).color(theme::text_dim()));
        ui.add_space(4.0);
        // у полей каждого эффекта свои имена: жест над полем одного эффекта не переходит на такое же
        // поле другого, когда в окне выбрали другой
        ui.push_id(effect.id, |ui| match &effect.kind {
            EffectKind::Equalizer(eq) => self.equalizer(ui, editor, track, effect.id, eq, rate),
            EffectKind::Denoise(denoise) => self.denoise(ui, editor, track, effect.id, denoise),
            EffectKind::Gate(gate) => self.gate(ui, editor, track, effect.id, *gate),
        });
    }

    // ---------------------------------------------------------------- эквалайзер

    fn equalizer(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        track: TrackId,
        effect: EffectId,
        eq: &Equalizer,
        rate: u32,
    ) {
        let set = |bands: Vec<Band>| Action::SetEqualizer { track, effect, bands };
        self.graph(ui, editor, eq, rate, set);
        ui.add_space(6.0);
        if eq.bands.is_empty() {
            ui.label("Полос нет: эквалайзер звук не меняет. Добавьте полосу: ФВЧ уберёт гул, вырез — звон.");
        } else {
            self.bands(ui, editor, eq, set);
        }
        ui.add_space(4.0);
        let full = eq.bands.len() >= BANDS_MAX;
        ui.add_enabled_ui(!full, |ui| {
            ui.menu_button("Добавить полосу", |ui| {
                for kind in BandKind::ALL {
                    let response = ui.button(kind.title()).on_hover_text(format!(
                        "{} ({})",
                        capitalize(kind.hint()),
                        kind.english()
                    ));
                    if response.clicked() {
                        let mut bands = eq.bands.clone();
                        bands.push(Band::new(kind, Band::default_freq(kind)));
                        editor.apply(set(bands));
                        ui.close();
                    }
                }
            });
        });
    }

    /// График эквалайзера: что он делает с каждой частотой. Ручки полос тянут мышью, двойной
    /// щелчок мимо ручек ставит новую полосу.
    fn graph(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        eq: &Equalizer,
        rate: u32,
        set: impl Fn(Vec<Band>) -> Action,
    ) {
        ui.label(
            RichText::new(
                "Ручки полос тянут мышью: в сторону — частота, вверх и вниз — усиление. Двойной щелчок \
                 мимо ручек ставит новую полосу.",
            )
            .color(theme::text_faint()),
        );
        let (rect, response) = ui.allocate_exact_size(GRAPH_SIZE, Sense::click_and_drag());
        response.widget_info(|| WidgetInfo::labeled(Role::Image, true, "График эквалайзера"));
        let freqs = graph_freqs(rect);
        let curve = equalizer_response(eq, rate, &freqs);
        let at = |hz: f32| f64::from(hz);
        let band_curve: Vec<f32> = eq
            .bands
            .iter()
            .map(|band| equalizer_response(eq, rate, &[at(band.freq)])[0] as f32)
            .collect();
        let handles: Vec<Pos2> = eq
            .bands
            .iter()
            .zip(&band_curve)
            .map(|(band, db)| handle_pos(rect, band, *db))
            .collect();

        // протяжка ручки
        let pointer = response.interact_pointer_pos();
        if response.drag_started() {
            // ручку ищут там, где кнопку нажали: протяжка начинается, когда мышь уже ушла
            let origin = ui.input(|i| i.pointer.press_origin()).or(pointer);
            self.handle = origin.and_then(|pos| {
                handles
                    .iter()
                    .enumerate()
                    .map(|(i, at)| (i, at.distance(pos)))
                    .filter(|(_, distance)| *distance <= HANDLE_PX)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(band, _)| band)
            });
        }
        let mut changed = None;
        if let Some(handle) = self.handle {
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                // Escape бросает протяжку (egui сам её прерывает): полоса возвращается на место
                self.pending = None;
                self.handle = None;
                editor.end_preview();
            } else if let (true, Some(pos), Some(band)) = (response.dragged(), pointer, eq.bands.get(handle))
            {
                let mut moved = *band;
                moved.freq = hz_of(rect, pos.x).round();
                if band.kind.has_gain() {
                    moved.gain_db = (db_of(rect, pos.y, -GRAPH_DB, GRAPH_DB) * 10.0).round() / 10.0;
                }
                if moved != *band {
                    let mut bands = eq.bands.clone();
                    bands[handle] = moved;
                    changed = Some(set(bands));
                }
            }
        }
        if response.drag_stopped() {
            self.handle = None;
        }
        self.follow(ui, editor, &response, changed);
        if response.double_clicked() {
            if let Some(pos) = response.interact_pointer_pos() {
                let near = handles.iter().any(|at| at.distance(pos) <= HANDLE_PX);
                if !near && eq.bands.len() < BANDS_MAX {
                    let mut band = Band::new(BandKind::Peak, hz_of(rect, pos.x).round());
                    band.gain_db = (db_of(rect, pos.y, -GRAPH_DB, GRAPH_DB) * 2.0).round() / 2.0;
                    let mut bands = eq.bands.clone();
                    bands.push(band);
                    editor.apply(set(bands));
                }
            }
        }

        let painter = ui.painter_at(rect);
        let levels: Vec<(f32, String)> = [-18.0f32, -12.0, -6.0, 0.0, 6.0, 12.0, 18.0]
            .into_iter()
            .map(|db| {
                let label = match db {
                    0.0 => "0".to_string(),
                    _ if db.abs() == 12.0 => db_text(db).trim_end_matches(",0").to_string(),
                    _ => String::new(),
                };
                (db, label)
            })
            .collect();
        grid(&painter, rect, -GRAPH_DB, GRAPH_DB, &levels);
        painter.hline(
            rect.x_range(),
            y_of(rect, 0.0, -GRAPH_DB, GRAPH_DB),
            Stroke::new(1.0, theme::panel_edge()),
        );
        // кривая и заливка до нуля: сразу видно, что поднято, а что срезано
        let zero = y_of(rect, 0.0, -GRAPH_DB, GRAPH_DB);
        let fill = theme::accent().gamma_multiply(0.18);
        let mut line = Vec::with_capacity(curve.len());
        for (hz, db) in freqs.iter().zip(&curve) {
            let x = x_of(rect, *hz as f32);
            let y = y_of(rect, *db as f32, -GRAPH_DB, GRAPH_DB);
            painter.vline(x, zero.min(y)..=zero.max(y), Stroke::new(1.0, fill));
            line.push(pos2(x, y));
        }
        painter.add(Shape::line(line, Stroke::new(2.0, theme::accent())));
        for (i, (band, at)) in eq.bands.iter().zip(&handles).enumerate() {
            let held = self.handle == Some(i);
            let color = if band.enabled {
                theme::accent()
            } else {
                theme::text_faint()
            };
            let edge = if held { theme::text() } else { theme::window() };
            painter.circle(*at, HANDLE_RADIUS, color, Stroke::new(1.5, edge));
            painter.text(
                *at,
                Align2::CENTER_CENTER,
                format!("{}", i + 1),
                FontId::proportional(10.5),
                theme::window(),
            );
        }
        // что под указателем: частота и что с ней делает эквалайзер
        if let Some(pos) = response.hover_pos() {
            let hz = hz_of(rect, pos.x);
            let db = equalizer_response(eq, rate, &[f64::from(hz)])[0];
            let text = format!("{}: {}", hertz_text(hz), decibels(db));
            painter.vline(pos.x, rect.y_range(), Stroke::new(1.0, theme::text_faint()));
            painter.text(
                rect.right_top() + vec2(-6.0, 4.0),
                Align2::RIGHT_TOP,
                text,
                FontId::proportional(12.0),
                theme::text_dim(),
            );
        }
    }

    /// Таблица полос: вид, частота, усиление и ширина каждой.
    fn bands(&mut self, ui: &mut Ui, editor: &mut Editor, eq: &Equalizer, set: impl Fn(Vec<Band>) -> Action) {
        let with = |i: usize, change: &dyn Fn(&mut Band)| {
            let mut bands = eq.bands.clone();
            change(&mut bands[i]);
            set(bands)
        };
        Grid::new("eq-bands")
            .num_columns(6)
            .spacing(vec2(8.0, 4.0))
            .show(ui, |ui| {
                for text in ["", "Вид", "Частота", "Усиление", "Ширина", ""] {
                    ui.label(RichText::new(text).color(theme::text_faint()));
                }
                ui.end_row();
                for (i, band) in eq.bands.iter().enumerate() {
                    let number = i + 1;
                    let mut enabled = band.enabled;
                    let check = ui
                        .checkbox(&mut enabled, format!("{number}"))
                        .on_hover_text("Включена ли полоса: выключенная звук не меняет");
                    check.widget_info(|| {
                        WidgetInfo::selected(
                            Role::CheckBox,
                            true,
                            band.enabled,
                            format!("Полоса {number} включена"),
                        )
                    });
                    if check.changed() {
                        editor.apply(with(i, &|b| b.enabled = enabled));
                    }
                    let mut kind = band.kind;
                    egui::ComboBox::from_id_salt(("band-kind", i))
                        .selected_text(kind.title())
                        .width(112.0)
                        .show_ui(ui, |ui| {
                            for other in BandKind::ALL {
                                ui.selectable_value(&mut kind, other, other.title())
                                    .on_hover_text(format!(
                                        "{} ({})",
                                        capitalize(other.hint()),
                                        other.english()
                                    ));
                            }
                        })
                        .response
                        .widget_info(|| {
                            let mut info =
                                WidgetInfo::labeled(Role::ComboBox, true, format!("Вид полосы {number}"));
                            info.current_text_value = Some(band.kind.title().to_string());
                            info
                        });
                    if kind != band.kind {
                        // новый вид — с его обычной шириной: вырез узкий, полоса в октаву
                        let mut fresh = Band::new(kind, band.freq);
                        fresh.enabled = band.enabled;
                        if kind.has_gain() {
                            fresh.gain_db = band.gain_db;
                        }
                        editor.apply(with(i, &|b| *b = fresh));
                    }
                    self.number(
                        ui,
                        editor,
                        band.freq,
                        &FREQ,
                        Some(f64::from(band.freq) * 0.004),
                        format!("Частота полосы {number}"),
                        "Частота: середина полосы, край полки или срез фильтра. Потяните в сторону или \
                         щёлкните и наберите («100», «2,87 кГц»)",
                        |freq| with(i, &|b| b.freq = freq),
                    );
                    if band.kind.has_gain() {
                        self.number(
                            ui,
                            editor,
                            band.gain_db,
                            &BAND_GAIN,
                            None,
                            format!("Усиление полосы {number}"),
                            "Усиление: на сколько громче или тише станет звук в полосе",
                            |gain| with(i, &|b| b.gain_db = gain),
                        );
                    } else {
                        ui.label(RichText::new("—").color(theme::text_faint()));
                    }
                    if band.kind.has_width() {
                        self.number(
                            ui,
                            editor,
                            band.width,
                            &WIDTH,
                            None,
                            format!("Ширина полосы {number}"),
                            "Ширина в октавах: меньше — уже полоса. Звон вырезают узко, на десятую октавы",
                            |width| with(i, &|b| b.width = width),
                        );
                    } else {
                        ui.label(RichText::new("—").color(theme::text_faint()));
                    }
                    let remove = ui.add(Button::new("×").small()).on_hover_text("Убрать полосу");
                    remove.widget_info(|| {
                        WidgetInfo::labeled(Role::Button, true, format!("Убрать полосу {number}"))
                    });
                    if remove.clicked() {
                        let mut bands = eq.bands.clone();
                        bands.remove(i);
                        editor.apply(set(bands));
                    }
                    ui.end_row();
                }
            });
    }

    // ---------------------------------------------------------------- шумоподавление

    fn denoise(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        track: TrackId,
        effect: EffectId,
        denoise: &Denoise,
    ) {
        match &denoise.profile {
            Some(profile) => {
                ui.label(format!(
                    "Отпечаток шума снят: {} с звука от {}. Красная линия — спектр шума, который \
                     вычитается.",
                    seconds_text(profile.len),
                    format_clock(profile.from)
                ));
                profile_graph(ui, &profile.bins, profile.rate);
            }
            None => {
                ui.label(
                    RichText::new("Отпечатка шума нет: пока звук идёт как есть.").color(theme::warning()),
                );
            }
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let take = ui.button("Снять с выделения").on_hover_text(
                "Снять отпечаток шума с выделенного времени: выделите на линейке паузу, где слышен только \
                 шум (Capture noise print)",
            );
            if take.clicked() {
                editor.learn_noise_from_selection(track, effect);
            }
            let learning = editor.noise_learning();
            let mut on = learning.is_some_and(|(t, e, _)| t == track && e == effect);
            let check = ui.checkbox(&mut on, "Запоминать шум").on_hover_text(
                "Пока галочка стоит, всё, что звучит, идёт в отпечаток шума (build noise profile). \
                 Поставьте курсор в паузу, включите, пустите звук на секунду-две, остановите и снимите \
                 галочку",
            );
            if check.changed() {
                editor.set_noise_learning(track, effect, on);
            }
            if let Some((_, _, heard)) = learning.filter(|(t, e, _)| *t == track && *e == effect) {
                ui.label(RichText::new(format!("{} с", seconds_text(heard))).color(theme::error()));
            }
            let reset = ui
                .add_enabled(denoise.profile.is_some(), Button::new("Сбросить"))
                .on_hover_text("Забыть отпечаток шума (Reset): звук снова пойдёт как есть");
            if reset.clicked() {
                editor.reset_noise_profile(track, effect);
            }
        });
        if denoise.profile.is_none() {
            ui.label(
                RichText::new(
                    "Выделите на линейке паузу, где слышен только шум, и нажмите «Снять с выделения». Или \
                     поставьте курсор в такую паузу, включите «Запоминать шум», пустите звук на секунду-две, \
                     остановите и снимите галочку.",
                )
                .color(theme::text_dim()),
            );
        }
        ui.add_space(6.0);
        let set = |reduction_db: f32, threshold_db: f32| Action::SetDenoise {
            track,
            effect,
            reduction_db,
            threshold_db,
        };
        Grid::new("denoise")
            .num_columns(3)
            .spacing(vec2(10.0, 6.0))
            .show(ui, |ui| {
                ui.label("Глубина");
                self.number(
                    ui,
                    editor,
                    denoise.reduction_db,
                    &Field {
                        range: 0.0..=REDUCTION_MAX_DB,
                        speed: 0.1,
                        text: depth,
                        parse: parse_db,
                    },
                    None,
                    "Глубина шумоподавления".into(),
                    "Насколько тише станет шум (Reduction). Глубже — тише фон, но голос может «булькать»",
                    |value| set(value, denoise.threshold_db),
                );
                ui.label(RichText::new("насколько тише станет шум").color(theme::text_faint()));
                ui.end_row();
                ui.label("Порог");
                self.number(
                    ui,
                    editor,
                    denoise.threshold_db,
                    &Field {
                        range: -NOISE_THRESHOLD_MAX_DB..=NOISE_THRESHOLD_MAX_DB,
                        speed: 0.1,
                        text: decibels,
                        parse: parse_db,
                    },
                    None,
                    "Порог шумоподавления".into(),
                    "На сколько выше отпечатка звук ещё считается шумом (Threshold). Выше — уходит больше, \
                 вместе с тихими звуками речи; ниже — фон остаётся «пузырями»",
                    |value| set(denoise.reduction_db, value),
                );
                ui.label(RichText::new("на сколько выше отпечатка ещё шум").color(theme::text_faint()));
                ui.end_row();
            });
    }

    // ---------------------------------------------------------------- гейт

    fn gate(&mut self, ui: &mut Ui, editor: &mut Editor, track: TrackId, effect: EffectId, gate: Gate) {
        let set = |gate: Gate| Action::SetGate { track, effect, gate };
        Grid::new("gate")
            .num_columns(3)
            .spacing(vec2(10.0, 6.0))
            .show(ui, |ui| {
                let rows: [(&str, &str, f32, Field, &str, &str); 5] = [
                    (
                        "Порог",
                        "Threshold",
                        gate.threshold_db,
                        Field {
                            range: GATE_THRESHOLD_MIN_DB..=0.0,
                            speed: 0.2,
                            text: decibels,
                            parse: parse_db,
                        },
                        "Звук тише порога — пауза: гейт её закрывает",
                        "тише — закрыто",
                    ),
                    (
                        "Атака",
                        "Attack",
                        gate.attack_ms,
                        Field {
                            range: 0.1..=100.0,
                            speed: 0.1,
                            text: millis,
                            parse: parse_db,
                        },
                        "Как быстро гейт открывается, когда звук стал громче порога",
                        "как быстро открывается",
                    ),
                    (
                        "Удержание",
                        "Hold",
                        gate.hold_ms,
                        Field {
                            range: 0.0..=1000.0,
                            speed: 1.0,
                            text: millis,
                            parse: parse_db,
                        },
                        "Сколько гейт ждёт открытым после того, как звук стал тише порога: концы слов не \
                     обрезаются",
                        "сколько ждёт открытым",
                    ),
                    (
                        "Восстановление",
                        "Release",
                        gate.release_ms,
                        Field {
                            range: 5.0..=3000.0,
                            speed: 2.0,
                            text: millis,
                            parse: parse_db,
                        },
                        "Как плавно гейт закрывается: короче — резче, длиннее — мягче",
                        "как плавно закрывается",
                    ),
                    (
                        "Глубина",
                        "Range",
                        gate.range_db,
                        Field {
                            range: 0.0..=GATE_RANGE_MAX_DB,
                            speed: 0.2,
                            text: depth,
                            parse: parse_db,
                        },
                        "Насколько тише звук, когда гейт закрыт",
                        "насколько тише паузы",
                    ),
                ];
                for (row, (name, english, value, field, hint, short)) in rows.into_iter().enumerate() {
                    ui.label(name).on_hover_text(english);
                    let hint = format!("{hint} ({english})");
                    self.number(
                        ui,
                        editor,
                        value,
                        &field,
                        None,
                        format!("{name} гейта"),
                        &hint,
                        |value| {
                            let mut next = gate;
                            match row {
                                0 => next.threshold_db = value,
                                1 => next.attack_ms = value,
                                2 => next.hold_ms = value,
                                3 => next.release_ms = value,
                                _ => next.range_db = value,
                            }
                            set(next)
                        },
                    );
                    ui.label(RichText::new(short).color(theme::text_faint()));
                    ui.end_row();
                }
            });
    }
}

/// Отпечаток шума на графике: громкость каждой полосы спектра.
fn profile_graph(ui: &mut Ui, bins: &[f32], rate: u32) {
    let size = vec2(GRAPH_SIZE.x, 120.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Image, true, "Отпечаток шума"));
    let n = bins.len();
    if n < 2 {
        return;
    }
    let bin_hz = rate as f32 / (2 * (n - 1)) as f32;
    let loudest = bins.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    // шкала от самой громкой полосы на 60 дБ вниз
    let high = (loudest / 10.0).ceil() * 10.0 + 6.0;
    let low = high - 66.0;
    let painter = ui.painter_at(rect);
    grid(&painter, rect, low, high, &[]);
    let mut line = Vec::new();
    // полосы, которые выше частоты графика или ниже 20 Гц, не видны; по точке на пиксель
    let mut last_x = f32::NEG_INFINITY;
    for (bin, db) in bins.iter().enumerate().skip(1) {
        let hz = bin as f32 * bin_hz;
        if !(FREQ_MIN..=FREQ_MAX).contains(&hz) {
            continue;
        }
        let x = x_of(rect, hz);
        if x - last_x < 1.0 {
            continue;
        }
        last_x = x;
        line.push(pos2(x, y_of(rect, *db, low, high)));
    }
    painter.add(Shape::line(line, Stroke::new(1.5, theme::error())));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frequencies_are_read_as_people_type_them() {
        assert_eq!(parse_hertz("100"), Some(100.0));
        assert_eq!(parse_hertz("100 Гц"), Some(100.0));
        assert_eq!(parse_hertz("2,87 кГц"), Some(2870.0));
        assert_eq!(parse_hertz("2.87k"), Some(2870.0));
        assert_eq!(parse_hertz("3к"), Some(3000.0));
        assert_eq!(parse_hertz("12 kHz"), Some(12_000.0));
        assert_eq!(parse_hertz("гул"), None);
        assert_eq!(hertz_field(100.0), "100 Гц");
        assert_eq!(hertz_field(2870.0), "2,87 кГц");
        assert_eq!(hertz_field(12_400.0), "12,4 кГц");
        assert_eq!(millis(1.0), "1,0 мс");
        assert_eq!(millis(200.0), "200 мс");
        assert_eq!(depth(18.0), "18,0 дБ");
    }

    #[test]
    fn the_graph_scale_goes_both_ways() {
        let rect = Rect::from_min_size(Pos2::ZERO, GRAPH_SIZE);
        for hz in [20.0, 100.0, 2870.0, 20_000.0] {
            assert!((hz_of(rect, x_of(rect, hz)) - hz).abs() < hz * 1e-4);
        }
        for db in [-24.0, -6.0, 0.0, 12.0] {
            let y = y_of(rect, db, -GRAPH_DB, GRAPH_DB);
            assert!((db_of(rect, y, -GRAPH_DB, GRAPH_DB) - db).abs() < 1e-3);
        }
        assert!(x_of(rect, 1000.0) > x_of(rect, 100.0));
        assert!(y_of(rect, 6.0, -GRAPH_DB, GRAPH_DB) < y_of(rect, 0.0, -GRAPH_DB, GRAPH_DB));
    }
}
