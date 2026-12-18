//! План зала сверху: сцена вверху, зал вниз. Антенны и певцов можно таскать мышью, кружок на конце
//! стрелки — поворачивать. Кабели от рэка удлиняются сами. Карта приёма раскрашивает зал по уровню,
//! который получит база, если певец встанет в эту точку (окно −20…−60 dBm на входе базы — зелёным).
//! Карта считается в своём потоке через 200 мс после последней правки, как у страницы тренажёра.

use super::devices::color;
use super::{Bench, Sel};
use egui::{
    Align2, Color32, CursorIcon, FontId, Painter, Pos2, Rect, RichText, Sense, Shape, Stroke, Ui, Vec2,
};
use mixpilot_rf::catalog::{antenna_model, cable_loss_db, catalog, rx_model};
use mixpilot_rf::coverage::{coverage, level_zone, CoverageMap, LEVEL_ZONES};
use mixpilot_rf::edit::{cable_of, clamp_to_venue, patch_antenna, performer_mut, rack_pos, set_cable};
use mixpilot_rf::model::{chain_budget, performer_at, AntennaState, RxState, Scene, TxState};
use mixpilot_rf::units::{fmt_dbm, js_round, num, sgn};
use mixpilot_rf::venue::{AreaKind, Material, Pt, Venue};
use mixpilot_ui::theme;
use std::hash::{Hash, Hasher};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Поля вокруг зала на плане, м.
const PAD: f64 = 0.7;
/// «Только сцена»: столько метров зала от края сцены.
const NEAR: f64 = 15.0;
/// Шаг карты приёма, м.
const STEP: f64 = 0.5;
/// Карта считается через столько после последней правки.
const MAP_AFTER: Duration = Duration::from_millis(200);
const DEG: f64 = std::f64::consts::PI / 180.0;
/// Кружок, который на плане мельче этого (в точках экрана), мышь всё равно берёт.
const GRAB: f64 = 7.0;
/// Отступ от стен, ближе которого антенну и певца не поставить, м.
const MARGIN: f64 = 0.3;

const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

const BACK: Color32 = rgb(0x0b0e12);
const FLOOR: Color32 = rgb(0x13171c);
const AREA_EDGE: Color32 = rgb(0x2f3741);
const STAGE: Color32 = rgb(0x262c35);
const FOH: Color32 = rgb(0x1f2733);
const SEAT: Color32 = rgb(0x1c222a);
const AREA_TEXT: Color32 = rgb(0x6e7781);
const WALL: Color32 = rgb(0x6e7781);
const CONCRETE: Color32 = rgb(0x8b949e);
const METAL: Color32 = rgb(0xe3a33b);
const FABRIC: Color32 = rgb(0x4b5563);
const NOISE: Color32 = rgb(0xf0c36a);
const CABLE: Color32 = rgb(0x7d8590);
const RACK: Color32 = rgb(0x30363d);
const RACK_EDGE: Color32 = rgb(0x8b949e);
const PERSON: Color32 = rgb(0xe6e8eb);
const LABEL: Color32 = rgb(0xc9d1d9);
const ANT: Color32 = rgb(0x58a6ff);
const ANT_BODY: Color32 = rgb(0x0f2236);
const ANT_TEXT: Color32 = rgb(0x9ecbff);

/// За что взяли мышью.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Grip {
    Antenna,
    AntennaTurn,
    Performer,
    PerformerTurn,
}

#[derive(Clone, Debug, PartialEq)]
struct Drag {
    grip: Grip,
    id: String,
}

/// Карта приёма, готовая к показу: для какой расстановки и какого размера в метрах.
struct Map {
    key: u64,
    texture: egui::TextureHandle,
    size: (f64, f64),
}

/// Карта, которая считается в своём потоке.
struct Job {
    key: u64,
    result: mpsc::Receiver<Option<CoverageMap>>,
}

/// Что помнит план между кадрами.
pub(crate) struct PlanState {
    /// Весь зал или только сцена и первые ряды.
    pub whole: bool,
    pub show_map: bool,
    drag: Option<Drag>,
    map: Option<Map>,
    job: Option<Job>,
    /// Расстановка, для которой нужна карта, и с какого времени она такая.
    wanted: Option<(u64, Instant)>,
}

impl Default for PlanState {
    fn default() -> PlanState {
        PlanState {
            whole: false,
            show_map: true,
            drag: None,
            map: None,
            job: None,
            wanted: None,
        }
    }
}

impl PlanState {
    /// Площадку начали заново: вид плана тот же, карта и перетаскивание — заново.
    pub fn reset(&self) -> PlanState {
        PlanState {
            whole: self.whole,
            show_map: self.show_map,
            ..PlanState::default()
        }
    }
}

/// Метры плана ↔ точки экрана.
struct Geo {
    origin: Pos2,
    /// Точек на метр.
    k: f64,
}

impl Geo {
    fn pos(&self, p: Pt) -> Pos2 {
        Pos2::new(
            self.origin.x + ((p.x + PAD) * self.k) as f32,
            self.origin.y + ((p.y + PAD) * self.k) as f32,
        )
    }

    fn m(&self, p: Pos2) -> Pt {
        Pt {
            x: (p.x - self.origin.x) as f64 / self.k - PAD,
            y: (p.y - self.origin.y) as f64 / self.k - PAD,
        }
    }

    fn w(&self, m: f64) -> f32 {
        (m * self.k) as f32
    }

    fn rect(&self, x0: f64, y0: f64, x1: f64, y1: f64) -> Rect {
        Rect::from_min_max(self.pos(Pt { x: x0, y: y0 }), self.pos(Pt { x: x1, y: y1 }))
    }

    /// Подпись как у страницы: `y` — строка текста (базовая линия), размер в метрах.
    fn text(&self, painter: &Painter, at: Pt, text: &str, size: f64, color: Color32, strong: bool) {
        let px = self.w(size).max(1.0);
        let font = if strong {
            theme::strong(px)
        } else {
            FontId::proportional(px)
        };
        painter.text(
            self.pos(Pt {
                x: at.x,
                y: at.y - size * 0.35,
            }),
            Align2::CENTER_CENTER,
            text,
            font,
            color,
        );
    }
}

/// Число с запятой и не больше одного знака после неё: 2,5; 3.
pub(super) fn comma(v: f64) -> String {
    num((v * 10.0).round() / 10.0).replace('.', ",")
}

/// Половина лепестка антенны по уровню −3 дБ, градусы; 0 — круговая.
fn beam_deg(n: f64) -> f64 {
    if n <= 0.0 {
        return 0.0;
    }
    // 10·n·lg((1 + cos θ) / 2) = −3
    let c = 2.0 * 10f64.powf(-3.0 / (10.0 * n)) - 1.0;
    (c.clamp(-1.0, 1.0).acos() / DEG).clamp(25.0, 75.0)
}

fn turn_handle(a: &AntennaState) -> Pt {
    let az = a.azimuth_deg * DEG;
    Pt {
        x: a.pos.x + az.cos() * 1.6,
        y: a.pos.y + az.sin() * 1.6,
    }
}

fn face_handle(at: Pt, facing_deg: f64) -> Pt {
    Pt {
        x: at.x + (facing_deg * DEG).cos() * 0.9,
        y: at.y + (facing_deg * DEG).sin() * 0.9,
    }
}

/// Что под мышью: сверху антенны (как на странице, они нарисованы последними), потом певцы.
fn grab(scene: &Scene, at: Pt, k: f64) -> Option<Drag> {
    let near = |p: Pt, r: f64| (p.x - at.x).hypot(p.y - at.y) <= r.max(GRAB / k);
    for a in scene.antennas.iter().rev() {
        let take = |grip| {
            Some(Drag {
                grip,
                id: a.id.clone(),
            })
        };
        if near(a.pos.xy(), 0.42) {
            return take(Grip::Antenna);
        }
        if beam_deg(antenna_model(&a.model).beam_n) > 0.0 && near(turn_handle(a), 0.24) {
            return take(Grip::AntennaTurn);
        }
    }
    for p in scene.performers.iter().rev() {
        let pos = performer_at(p, 0.0);
        let take = |grip| {
            Some(Drag {
                grip,
                id: p.id.clone(),
            })
        };
        if near(pos, 0.38) {
            return take(Grip::Performer);
        }
        if near(face_handle(pos, p.facing_deg), 0.2) {
            return take(Grip::PerformerTurn);
        }
    }
    None
}

/// Подсказка под мышью: что это за стена, антенна, источник шума.
fn hover_text(scene: &Scene, at: Pt, k: f64) -> Option<String> {
    if let Some(drag) = grab(scene, at, k) {
        return match drag.grip {
            Grip::Antenna => scene.antennas.iter().find(|a| a.id == drag.id).map(|a| {
                format!(
                    "{}: {}, высота {} м",
                    a.name,
                    antenna_model(&a.model).name,
                    comma(a.pos.z)
                )
            }),
            Grip::AntennaTurn => Some("повернуть".into()),
            Grip::Performer | Grip::PerformerTurn => None,
        };
    }
    let v = &scene.venue;
    if let Some(n) = v
        .noise
        .iter()
        .filter(|n| n.id != "led")
        .find(|n| (n.pos.x - at.x).hypot(n.pos.y - 0.3 - at.y) <= 0.5f64.max(GRAB / k))
    {
        return Some(format!("{}: шумит в эфир", n.name));
    }
    v.walls
        .iter()
        .find(|w| segment_distance(at, w.a, w.b) <= 0.2f64.max(4.0 / k))
        .map(|w| format!("{}: {}", w.name, w.material.info().name))
}

fn segment_distance(p: Pt, a: Pt, b: Pt) -> f64 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len = dx * dx + dy * dy;
    let t = if len > 0.0 {
        (((p.x - a.x) * dx + (p.y - a.y) * dy) / len).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p.x - a.x - t * dx).hypot(p.y - a.y - t * dy)
}

/// Тянут мышью: поставить или повернуть то, что взяли.
fn drag_to(scene: &mut Scene, drag: &Drag, p: Pt) {
    let r1 = |v: f64| js_round(v * 10.0) / 10.0;
    match drag.grip {
        Grip::Antenna => {
            let q = clamp_to_venue(&scene.venue, p, MARGIN);
            patch_antenna(scene, &drag.id, |a| {
                a.pos.x = r1(q.x);
                a.pos.y = r1(q.y);
            });
        }
        Grip::AntennaTurn => patch_antenna(scene, &drag.id, |a| {
            a.azimuth_deg = js_round((p.y - a.pos.y).atan2(p.x - a.pos.x) / DEG);
        }),
        Grip::Performer => {
            let q = clamp_to_venue(&scene.venue, p, MARGIN);
            if let Some(perf) = performer_mut(scene, &drag.id) {
                perf.pos = Pt {
                    x: r1(q.x),
                    y: r1(q.y),
                };
            }
        }
        Grip::PerformerTurn => {
            if let Some(perf) = performer_mut(scene, &drag.id) {
                let deg = js_round((p.y - perf.pos.y).atan2(p.x - perf.pos.x) / DEG);
                perf.facing_deg = (deg + 360.0).rem_euclid(360.0);
            }
        }
    }
}

/// Расстановка, от которой зависит карта: она поменялась — карта считается заново.
fn map_key(scene: &Scene, rx: &RxState, tx: &TxState) -> u64 {
    let text = serde_json::to_string(&(
        &scene.venue.id,
        &scene.antennas,
        &rx.feeds,
        rx.attenuator_db,
        tx.freq_mhz,
        tx.power_mw,
        tx.tilt_deg,
        tx.grip_on_antenna,
        &tx.model,
        &scene.splitters,
    ))
    .unwrap_or_default();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

impl Map {
    fn new(ctx: &egui::Context, key: u64, map: &CoverageMap) -> Map {
        let mut rgba = Vec::with_capacity(map.level.len() * 4);
        for &level in &map.level {
            rgba.extend_from_slice(&level_zone(f64::from(level)).rgba);
        }
        let image = egui::ColorImage::from_rgba_unmultiplied([map.nx, map.ny], &rgba);
        Map {
            key,
            texture: ctx.load_texture("rf-coverage", image, egui::TextureOptions::LINEAR),
            size: (map.nx as f64 * map.step, map.ny as f64 * map.step),
        }
    }
}

/// Карта для этой расстановки: готовая, считается или ждёт, пока правки утихнут на 200 мс.
fn update_map(ctx: &egui::Context, plan: &mut PlanState, scene: &Scene, rx: &RxState, tx: &TxState) -> u64 {
    let key = map_key(scene, rx, tx);
    if let Some(job) = &plan.job {
        match job.result.try_recv() {
            Ok(map) => {
                let done = job.key;
                plan.job = None;
                if let Some(map) = map {
                    plan.map = Some(Map::new(ctx, done, &map));
                }
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => plan.job = None,
        }
    }
    let ready =
        plan.map.as_ref().is_some_and(|m| m.key == key) || plan.job.as_ref().is_some_and(|j| j.key == key);
    if ready || plan.drag.is_some() {
        plan.wanted = None;
        return key;
    }
    let now = Instant::now();
    match plan.wanted {
        Some((wanted, since)) if wanted == key => {
            let left = MAP_AFTER.saturating_sub(now.duration_since(since));
            if !left.is_zero() || plan.job.is_some() {
                // прошлая карта ещё считается: новая начнётся, когда та придёт
                ctx.request_repaint_after(left.max(Duration::from_millis(20)));
                return key;
            }
            plan.wanted = None;
            let (send, result) = mpsc::channel();
            let (scene, rx_id, tx_id, wake) = (scene.clone(), rx.id.clone(), tx.id.clone(), ctx.clone());
            let started = std::thread::Builder::new()
                .name("карта приёма".into())
                .spawn(move || {
                    let _ = send.send(coverage(&scene, &rx_id, &tx_id, STEP));
                    wake.request_repaint();
                });
            if started.is_ok() {
                plan.job = Some(Job { key, result });
            }
        }
        _ => {
            plan.wanted = Some((key, now));
            ctx.request_repaint_after(MAP_AFTER);
        }
    }
    key
}

/// Зал: антенны и певцы на плане, карта приёма, свойства выбранной антенны.
pub(super) fn hall(ui: &mut Ui, bench: &mut Bench) {
    let active = bench
        .scene
        .receivers
        .iter()
        .position(|r| r.id == bench.active_rx)
        .unwrap_or(0);
    let rx = bench.scene.receivers.get(active).cloned();
    // карта — для базы, с которой работают, и её передатчика по задумке
    let tx = bench
        .scene
        .txs
        .get(active)
        .or_else(|| bench.scene.txs.iter().find(|t| t.id == bench.hand_tx))
        .cloned();
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut bench.plan.show_map, RichText::new("карта приёма").size(13.0));
        let other = if bench.plan.whole {
            "только сцена"
        } else {
            "весь зал"
        };
        if ui.link(RichText::new(other).size(13.0)).clicked() {
            bench.plan.whole = !bench.plan.whole;
        }
    });
    if bench.plan.show_map {
        if let (Some(rx), Some(tx)) = (&rx, &tx) {
            let name = if rx.lcd_name.trim().is_empty() {
                rx.name.as_str()
            } else {
                rx.lcd_name.trim()
            };
            ui.label(
                RichText::new(format!(
                    "для базы «{name}» и передатчика «{}»: если певец встанет сюда",
                    tx.name
                ))
                .size(12.0)
                .color(theme::text_dim()),
            );
        }
    }

    let (width, depth) = {
        let v = &bench.scene.venue;
        (
            v.width,
            if bench.plan.whole {
                v.depth
            } else {
                v.depth.min(NEAR)
            },
        )
    };
    let w = ui.available_width().max(160.0);
    let k = f64::from(w) / (width + 2.0 * PAD);
    let h = ((depth + 2.0 * PAD) * k) as f32;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click_and_drag());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Image, true, "План зала"));
    let geo = Geo { origin: rect.min, k };

    // мышь: нажали — выбрали, тянут — двигают
    let (pressed, origin, pointer, escape) = ui.input(|i| {
        (
            i.pointer.primary_pressed(),
            i.pointer.press_origin(),
            i.pointer.interact_pos(),
            i.key_pressed(egui::Key::Escape),
        )
    });
    if pressed && response.is_pointer_button_down_on() {
        if let Some(at) = origin.or(pointer) {
            let drag = grab(&bench.scene, geo.m(at), k);
            match &drag {
                Some(d) if matches!(d.grip, Grip::Antenna | Grip::AntennaTurn) => {
                    bench.sel = Some(Sel::Antenna(d.id.clone()));
                }
                Some(d) => {
                    bench.sel = Some(Sel::Performer(d.id.clone()));
                    // певца взяли — в руках его передатчик
                    if let Some(t) = bench.scene.txs.iter().find(|t| t.performer == d.id) {
                        bench.hand_tx = t.id.clone();
                    }
                }
                None => bench.sel = None,
            }
            bench.plan.drag = drag;
        }
    }
    if let Some(drag) = bench.plan.drag.clone() {
        if !response.is_pointer_button_down_on() || escape {
            bench.plan.drag = None;
        } else if response.dragged() {
            if let Some(p) = pointer {
                drag_to(&mut bench.scene, &drag, geo.m(p));
                bench.touched();
            }
        }
    }
    if bench.plan.drag.is_some() {
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    } else if let Some(p) = response.hover_pos() {
        let at = geo.m(p);
        if grab(&bench.scene, at, k).is_some() {
            ui.ctx().set_cursor_icon(CursorIcon::Grab);
        }
        if let Some(text) = hover_text(&bench.scene, at, k) {
            response.on_hover_text_at_pointer(text);
        }
    }

    let key = match (bench.plan.show_map, &rx, &tx) {
        (true, Some(rx), Some(tx)) => Some(update_map(ui.ctx(), &mut bench.plan, &bench.scene, rx, tx)),
        _ => None,
    };

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 6.0, BACK);
    statics(&painter, &geo, &bench.scene.venue);
    if let (Some(map), Some(key)) = (&bench.plan.map, key) {
        let tint = if map.key == key {
            Color32::WHITE
        } else {
            Color32::WHITE.gamma_multiply(0.4)
        };
        painter.image(
            map.texture.id(),
            geo.rect(0.0, 0.0, map.size.0, map.size.1),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            tint,
        );
    }
    figures(&painter, &geo, bench);

    if bench.plan.show_map {
        legend(ui);
    }
    ui.add_space(4.0);
    match bench.sel.clone() {
        Some(Sel::Antenna(id)) if bench.scene.antennas.iter().any(|a| a.id == id) => antenna_panel(ui, bench, &id),
        Some(Sel::Performer(id)) => {
            let name = bench
                .scene
                .performers
                .iter()
                .find(|p| p.id == id)
                .map(|p| p.name.clone())
                .unwrap_or_default();
            note(
                ui,
                &format!(
                    "«{name}»: тащите кружок, чтобы поставить певца в другое место; маленький кружок впереди — \
                     куда он смотрит."
                ),
            );
        }
        _ => note(
            ui,
            "Антенны и певцов можно таскать мышью. Маленький кружок на конце стрелки антенны — повернуть её. \
             Нажмите на антенну — её высота, наклон, модель и кабель.",
        ),
    }
}

fn note(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).size(12.0).color(theme::text_dim())).wrap());
}

/// Стены, зоны, экран — то, что не двигают.
fn statics(painter: &Painter, geo: &Geo, v: &Venue) {
    painter.rect_filled(geo.rect(0.0, 0.0, v.width, v.depth), 0.0, FLOOR);
    for a in &v.areas {
        let r = geo.rect(a.x0, a.y0, a.x1, a.y1);
        match a.kind {
            AreaKind::Stage => {
                painter.rect_filled(r, 0.0, STAGE);
            }
            AreaKind::Foh => {
                painter.rect_filled(r, 0.0, FOH);
            }
            AreaKind::Audience => seats(painter, geo, a.x0, a.y0, a.x1, a.y1),
            AreaKind::Rack => {}
        }
        painter.rect_stroke(
            r,
            0.0,
            Stroke::new(geo.w(0.05), AREA_EDGE),
            egui::StrokeKind::Middle,
        );
        let y = if a.kind == AreaKind::Stage {
            a.y1 - 0.4
        } else {
            a.y0 + 0.9
        };
        let mut name = a.name.clone();
        if let Some(z) = a.floor_z.filter(|z| *z != 0.0) {
            name.push_str(&format!(" (подиум {} м)", comma(z)));
        }
        geo.text(
            painter,
            Pt {
                x: (a.x0 + a.x1) / 2.0,
                y,
            },
            &name,
            0.55,
            AREA_TEXT,
            false,
        );
    }
    for w in &v.walls {
        let width = if w.id == "led" { 0.3 } else { 0.22 };
        let c = match w.material {
            Material::Concrete => CONCRETE,
            Material::Metal => METAL,
            Material::Fabric => FABRIC,
            _ => WALL,
        };
        // концы стены квадратные: линия чуть длиннее, как у страницы
        let (dx, dy) = (w.b.x - w.a.x, w.b.y - w.a.y);
        let len = dx.hypot(dy).max(1e-9);
        let (ex, ey) = (dx / len * width / 2.0, dy / len * width / 2.0);
        let a = geo.pos(Pt {
            x: w.a.x - ex,
            y: w.a.y - ey,
        });
        let b = geo.pos(Pt {
            x: w.b.x + ex,
            y: w.b.y + ey,
        });
        let stroke = Stroke::new(geo.w(width), c);
        if w.material == Material::Fabric {
            painter.extend(Shape::dashed_line(&[a, b], stroke, geo.w(0.4), geo.w(0.3)));
        } else {
            painter.line_segment([a, b], stroke);
        }
        if w.id == "led" {
            geo.text(
                painter,
                Pt {
                    x: (w.a.x + w.b.x) / 2.0,
                    y: w.a.y + 0.75,
                },
                "LED-экран",
                0.45,
                METAL,
                false,
            );
        }
    }
    for n in v.noise.iter().filter(|n| n.id != "led") {
        bolt(painter, geo, n.pos.xy());
    }
}

/// Молния — источник помех на плане (знака молнии в шрифтах окна нет).
fn bolt(painter: &Painter, geo: &Geo, at: Pt) {
    let p = |dx: f64, dy: f64| {
        geo.pos(Pt {
            x: at.x + dx,
            y: at.y - 0.28 + dy,
        })
    };
    let points = vec![p(0.12, -0.36), p(-0.1, 0.02), p(0.09, 0.02), p(-0.12, 0.36)];
    painter.add(egui::Shape::line(
        points,
        Stroke::new(geo.w(0.09).max(1.5), NOISE),
    ));
}

/// Ряды кресел зрителей: кресло 0,4 × 0,45 м через 0,6 × 0,9 м от угла зала.
fn seats(painter: &Painter, geo: &Geo, x0: f64, y0: f64, x1: f64, y1: f64) {
    let clip = painter.clip_rect().intersect(geo.rect(x0, y0, x1, y1));
    let painter = painter.with_clip_rect(clip);
    let round = egui::CornerRadius::same(geo.w(0.08).round().clamp(0.0, 255.0) as u8);
    let mut y = (y0 / 0.9).floor() * 0.9;
    while y < y1 {
        let mut x = (x0 / 0.6).floor() * 0.6;
        while x < x1 {
            painter.rect_filled(geo.rect(x + 0.1, y + 0.15, x + 0.5, y + 0.6), round, SEAT);
            x += 0.6;
        }
        y += 0.9;
    }
}

/// Кабели, рэк, певцы и антенны.
fn figures(painter: &Painter, geo: &Geo, bench: &Bench) {
    let scene = &bench.scene;
    let rack = rack_pos(&scene.venue);
    for a in &scene.antennas {
        painter.extend(Shape::dashed_line(
            &[geo.pos(rack), geo.pos(a.pos.xy())],
            Stroke::new(geo.w(0.05).max(1.0), CABLE),
            geo.w(0.25),
            geo.w(0.18),
        ));
    }
    let r = geo.rect(rack.x - 0.6, rack.y - 0.35, rack.x + 0.6, rack.y + 0.35);
    painter.rect(
        r,
        geo.w(0.08),
        RACK,
        Stroke::new(geo.w(0.05).max(1.0), RACK_EDGE),
        egui::StrokeKind::Middle,
    );
    geo.text(
        painter,
        Pt {
            x: rack.x,
            y: rack.y + 0.95,
        },
        "рэк",
        0.42,
        RACK_EDGE,
        false,
    );
    for p in &scene.performers {
        let t = scene.txs.iter().find(|t| t.performer == p.id);
        let pos = performer_at(p, 0.0);
        let face = face_handle(pos, p.facing_deg);
        let sel = matches!(&bench.sel, Some(Sel::Performer(id)) if *id == p.id);
        let off = t.is_some_and(|t| !t.on);
        painter.line_segment(
            [geo.pos(pos), geo.pos(face)],
            Stroke::new(geo.w(0.06).max(1.0), PERSON),
        );
        painter.circle_filled(geo.pos(face), geo.w(0.2), PERSON);
        let fill = t.map_or(Color32::from_gray(0x88), |t| color(&t.color));
        let edge = if sel {
            Stroke::new(geo.w(0.12), theme::accent())
        } else {
            Stroke::new(geo.w(0.06).max(1.0), PERSON)
        };
        let (fill, edge) = if off {
            (
                fill.gamma_multiply(0.45),
                Stroke::new(edge.width, edge.color.gamma_multiply(0.45)),
            )
        } else {
            (fill, edge)
        };
        painter.circle(geo.pos(pos), geo.w(0.38), fill, edge);
        geo.text(
            painter,
            Pt {
                x: pos.x,
                y: pos.y - 0.6,
            },
            &p.name,
            0.42,
            LABEL,
            false,
        );
    }
    let beam_fill = Color32::from_rgba_unmultiplied(88, 166, 255, 31);
    let beam_edge = Stroke::new(
        geo.w(0.03).max(0.8),
        Color32::from_rgba_unmultiplied(88, 166, 255, 115),
    );
    for a in &scene.antennas {
        let m = antenna_model(&a.model);
        let c = a.pos.xy();
        let beam = beam_deg(m.beam_n);
        let sel = matches!(&bench.sel, Some(Sel::Antenna(id)) if *id == a.id);
        if beam > 0.0 {
            let radius = 3.2;
            let az = a.azimuth_deg;
            let mut points = vec![geo.pos(c)];
            let n = 24;
            for s in 0..=n {
                let deg = az - beam + 2.0 * beam * f64::from(s) / f64::from(n);
                points.push(geo.pos(Pt {
                    x: c.x + radius * (deg * DEG).cos(),
                    y: c.y + radius * (deg * DEG).sin(),
                }));
            }
            painter.add(Shape::convex_polygon(points, beam_fill, beam_edge));
            let handle = turn_handle(a);
            painter.line_segment(
                [geo.pos(c), geo.pos(handle)],
                Stroke::new(geo.w(0.07).max(1.0), ANT),
            );
            painter.circle_filled(geo.pos(handle), geo.w(0.24), ANT);
        } else {
            painter.circle(geo.pos(c), geo.w(1.6), beam_fill, beam_edge);
        }
        let edge = if sel {
            Stroke::new(geo.w(0.13), Color32::WHITE)
        } else {
            Stroke::new(geo.w(0.09), ANT)
        };
        painter.circle(geo.pos(c), geo.w(0.42), ANT_BODY, edge);
        geo.text(
            painter,
            Pt {
                x: c.x,
                y: c.y + 0.16,
            },
            &a.id,
            0.45,
            ANT_TEXT,
            true,
        );
        geo.text(
            painter,
            Pt {
                x: c.x,
                y: c.y + 0.95,
            },
            &format!("{} м", comma(a.pos.z)),
            0.36,
            ANT_TEXT,
            false,
        );
    }
}

/// Цвета карты приёма.
fn legend(ui: &mut Ui) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 2.0);
        for z in LEVEL_ZONES {
            let [r, g, b, a] = z.rgba;
            let alpha = ((f32::from(a) / 255.0 + 0.35).min(1.0) * 255.0) as u8;
            let (rect, _) = ui.allocate_exact_size(Vec2::new(12.0, 10.0), Sense::hover());
            ui.painter()
                .rect_filled(rect, 2.0, Color32::from_rgba_unmultiplied(r, g, b, alpha));
            ui.label(RichText::new(z.text).size(11.0).color(theme::text_dim()));
            ui.add_space(8.0);
        }
    });
}

/// Свойства выбранной антенны: модель, высота, наклон, кабель — и что из этого получает каждая база.
fn antenna_panel(ui: &mut Ui, bench: &mut Bench, id: &str) {
    let Some(a) = bench.scene.antennas.iter().find(|a| a.id == id).cloned() else {
        return;
    };
    let m = antenna_model(&a.model);
    let cab = cable_of(&bench.scene, &a.id);
    let f = bench.scene.receivers.first().map_or(640.0, |r| r.freq_mhz);
    let budget = bench.scene.receivers.first().and_then(|rx| {
        let feed = std::iter::once(&rx.feeds.a)
            .chain(rx.feeds.b.as_ref())
            .find(|feed| feed.antenna == a.id)?;
        Some(chain_budget(
            &bench.scene,
            feed,
            rx.freq_mhz,
            rx.attenuator_db,
            rx_model(&rx.model),
        ))
    });
    let center = Pt {
        x: bench.scene.venue.width / 2.0,
        y: 3.0,
    };
    type Change = Box<dyn FnOnce(&mut AntennaState)>;
    let mut change: Option<Change> = None;
    let mut cable: Option<&'static str> = None;

    ui.separator();
    ui.label(RichText::new(format!("Антенна {}", a.id)).font(theme::strong(14.0)));
    let caption = |ui: &mut Ui, text: String| {
        ui.label(RichText::new(text).size(12.0).color(theme::text_dim()));
    };
    ui.columns(2, |cols| {
        caption(&mut cols[0], "Модель".into());
        let width = cols[0].available_width();
        egui::ComboBox::from_id_salt(("rf-antenna-model", id))
            .selected_text(m.name)
            .width(width)
            .show_ui(&mut cols[0], |ui| {
                for x in &catalog().antennas {
                    if ui.selectable_label(x.id == a.model, x.name).clicked() && x.id != a.model {
                        let model = x.id.to_string();
                        change = Some(Box::new(move |a: &mut AntennaState| a.model = model));
                    }
                }
            });
        caption(&mut cols[1], format!("Высота: {} м", comma(a.pos.z)));
        cols[1].spacing_mut().slider_width = cols[1].available_width();
        let mut z = a.pos.z;
        if cols[1]
            .add(
                egui::Slider::new(&mut z, 0.5..=6.0)
                    .step_by(0.1)
                    .show_value(false),
            )
            .changed()
        {
            let z = (z * 10.0).round() / 10.0;
            change = Some(Box::new(move |a: &mut AntennaState| a.pos.z = z));
        }
    });
    ui.add_space(4.0);
    ui.columns(2, |cols| {
        caption(&mut cols[0], "Наклон элементов".into());
        let leans = [
            (0.0, "вертикально"),
            (45.0, "45° вправо (буква V)"),
            (-45.0, "45° влево (буква V)"),
            (90.0, "горизонтально"),
        ];
        let shown = leans
            .iter()
            .find(|(d, _)| *d == a.lean_deg)
            .map_or_else(|| format!("{}°", num(a.lean_deg)), |(_, t)| t.to_string());
        let width = cols[0].available_width();
        egui::ComboBox::from_id_salt(("rf-antenna-lean", id))
            .selected_text(shown)
            .width(width)
            .show_ui(&mut cols[0], |ui| {
                for (deg, text) in leans {
                    if ui.selectable_label(deg == a.lean_deg, text).clicked() && deg != a.lean_deg {
                        change = Some(Box::new(move |a: &mut AntennaState| a.lean_deg = deg));
                    }
                }
            });
        caption(
            &mut cols[1],
            format!("Куда смотрит: {}°", num(js_round(a.azimuth_deg))),
        );
        cols[1].horizontal_wrapped(|ui| {
            if ui.link(RichText::new("на центр сцены").size(12.0)).clicked() {
                let deg = js_round((center.y - a.pos.y).atan2(center.x - a.pos.x) / DEG);
                change = Some(Box::new(move |a: &mut AntennaState| a.azimuth_deg = deg));
            }
            if ui.link(RichText::new("развернуть").size(12.0)).clicked() {
                let deg = js_round(a.azimuth_deg + 180.0);
                change = Some(Box::new(move |a: &mut AntennaState| a.azimuth_deg = deg));
            }
        });
    });
    ui.add_space(4.0);
    ui.columns(2, |cols| {
        let mut enclosed = a.enclosed_db > 0.0;
        if cols[0]
            .checkbox(
                &mut enclosed,
                RichText::new("стоит в рэке / за металлом (−15 дБ)").size(12.0),
            )
            .changed()
        {
            let db = if enclosed { 15.0 } else { 0.0 };
            change = Some(Box::new(move |a: &mut AntennaState| a.enclosed_db = db));
        }
        let length = cab.as_ref().map(|(_, len)| *len);
        caption(
            &mut cols[1],
            format!(
                "Кабель до рэка: {}",
                length.map_or("—".to_string(), |l| format!("{} м", comma(l)))
            ),
        );
        let now = cab.as_ref().map_or("rg8x", |(model, _)| model.as_str());
        let option = |c: &mixpilot_rf::catalog::CableModel| {
            format!(
                "{}{} — {}",
                c.name,
                if c.ohms == 75 { " (75 Ом!)" } else { "" },
                length.map_or(String::new(), |l| format!(
                    "−{} дБ",
                    format!("{:.1}", cable_loss_db(c, l, f)).replace('.', ",")
                ))
            )
        };
        let shown = catalog()
            .cables
            .iter()
            .find(|c| c.id == now)
            .map(option)
            .unwrap_or_default();
        let width = cols[1].available_width();
        egui::ComboBox::from_id_salt(("rf-antenna-cable", id))
            .selected_text(shown)
            .width(width)
            .show_ui(&mut cols[1], |ui| {
                for c in &catalog().cables {
                    if ui.selectable_label(c.id == now, option(c)).clicked() && c.id != now {
                        cable = Some(c.id);
                    }
                }
            });
    });
    let mut text = format!(
        "{}: {} dBi{}{}{}.",
        m.name,
        comma(m.gain_dbi),
        if m.beam_n > 0.0 {
            ", направленная — смотреть на сцену"
        } else {
            ", круговая"
        },
        if m.circular {
            ", круговая поляризация"
        } else {
            ""
        },
        if m.needs_chassis {
            ". Штырь работает только прикрученным к базе — на стойке без «земли» он плохой"
        } else {
            ""
        },
    );
    if let Some(budget) = &budget {
        let items: Vec<String> = budget
            .items
            .iter()
            .map(|i| format!("{} {} дБ", i.label, sgn(i.gain_db, 1)))
            .collect();
        text.push_str(&format!(" Тракт до базы: {}.", items.join(", ")));
    }
    ui.add_space(4.0);
    note(ui, &text);
    if let Some(sim) = &bench.sim {
        egui::Grid::new(("rf-antenna-table", id))
            .num_columns(3)
            .spacing(Vec2::new(14.0, 3.0))
            .striped(false)
            .show(ui, |ui| {
                let head = |ui: &mut Ui, t: String| {
                    ui.label(RichText::new(t).size(12.0).color(theme::text_dim()));
                };
                head(ui, "База".into());
                head(ui, format!("Своё на {}", a.id));
                head(ui, "Шум".into());
                ui.end_row();
                for (i, r) in sim.receivers.iter().enumerate() {
                    let branch = if r.a.antenna == a.id {
                        Some(&r.a)
                    } else {
                        r.b.as_ref().filter(|b| b.antenna == a.id)
                    };
                    let Some(b) = branch else {
                        continue;
                    };
                    let name = bench.scene.txs.get(i).map_or(r.rx.clone(), |t| t.name.clone());
                    ui.label(RichText::new(name).size(12.0));
                    let c = if b.wanted_dbm > -20.0 {
                        theme::error()
                    } else if b.wanted_dbm < -60.0 {
                        theme::warning()
                    } else {
                        theme::ok()
                    };
                    ui.label(RichText::new(fmt_dbm(b.wanted_dbm)).size(12.0).color(c));
                    ui.label(
                        RichText::new(fmt_dbm(b.noise_dbm))
                            .size(12.0)
                            .color(theme::text_dim()),
                    );
                    ui.end_row();
                }
            });
    }
    if let Some(change) = change {
        patch_antenna(&mut bench.scene, &a.id, change);
        bench.touched();
    }
    if let Some(model) = cable {
        set_cable(&mut bench.scene, &a.id, model);
        bench.touched();
    }
}
