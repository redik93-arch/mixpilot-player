//! Лента проекта REAPER в уроке курса «Звукоредактор», как `ProjectView.tsx` страницы ученика:
//! дорожки, элементы с фейдами, маркеры и регионы, курсор и выделение времени по снимку
//! инспектора; под лентой — сводка по дорожкам (эффекты, посылы, огибающие, запись) и настройки
//! рендера.
//!
//! Поверх элементов ученика рисуется «призрак» эталона преподавателя: где у него начало, конец и
//! фейды. Ставится он через источник — тот же файл записи, — поэтому стоит там, где надо резать,
//! даже если элемент ещё не трогали. Дорожки, на которые смотрят проверки шага, подсвечены;
//! щелчок по ленте перематывает REAPER.

use crate::course::{
    ItemInfo, ProjectState, ReferenceItem, ReferenceTrack, ReferenceView, TrackInfo, TrackRef,
};
use crate::screens::{plural, small};
use egui::{
    pos2, vec2, Align2, Color32, FontId, Rect, RichText, Role, Sense, Shape, Stroke, StrokeKind, Ui,
    WidgetInfo,
};
use mixpilot_ui::theme;
use std::collections::HashSet;

/// Высота дорожки, зазор между дорожками и высота линейки, точки.
const LANE: f32 = 34.0;
const GAP: f32 = 6.0;
/// линейка: верхний ряд — время, нижний — имена маркеров и полоса регионов
const RULER: f32 = 36.0;
/// где начинается ряд маркеров на линейке
const MARKS: f32 = 15.0;
/// Ширина колонки с именами дорожек.
const NAMES: f32 = 180.0;

/// Фон ленты, дорожки и подсветка дорожек, которые проверяет шаг.
const BACK: Color32 = Color32::from_rgb(13, 17, 23);
const LANE_BACK: Color32 = Color32::from_rgb(22, 26, 31);
const LANE_LIT: Color32 = Color32::from_rgb(29, 42, 31);
const ITEM_BACK: Color32 = Color32::from_rgb(31, 42, 58);
const REGION: Color32 = Color32::from_rgb(110, 64, 201);

/// Что попросили на ленте.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Transport {
    Play,
    Stop,
    /// Перемотать REAPER сюда, секунды.
    Seek(f64),
}

/// `м:сс`, со знаком минус для отрицательных.
pub(crate) fn mmss(s: f64) -> String {
    let a = s.abs();
    format!(
        "{}{}:{:02}",
        if s < 0.0 { "−" } else { "" },
        (a / 60.0).floor(),
        (a % 60.0).floor()
    )
}

/// `м:сс,д` — с десятыми.
pub(crate) fn mmssd(s: f64) -> String {
    let a = s.abs();
    let m = (a / 60.0).floor();
    let sec = a - m * 60.0;
    format!(
        "{}{}:{}{}",
        if s < 0.0 { "−" } else { "" },
        m,
        if sec < 10.0 { "0" } else { "" },
        format!("{sec:.1}").replace('.', ",")
    )
}

/// Громкость в дБ со знаком: `+1,5`, `−3,0`, `−∞`.
pub(crate) fn db(v: f64) -> String {
    if v <= -150.0 {
        return "−∞".into();
    }
    let text = format!("{}{:.1}", if v > 0.0 { "+" } else { "" }, v);
    text.replace('-', "−").replace('.', ",")
}

/// Деления шкалы времени: шаг 1/2/5/10/15/30/60/… с, чтобы на ленте было 6–12 подписей.
pub(crate) fn ticks(length: f64) -> Vec<f64> {
    const STEPS: [f64; 13] = [
        1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1200.0, 1800.0, 3600.0,
    ];
    let step = STEPS
        .iter()
        .copied()
        .find(|s| length / s <= 12.0)
        .unwrap_or(3600.0);
    let mut out = Vec::new();
    let mut t = 0.0;
    while t <= length + 1e-6 {
        out.push(t);
        t += step;
    }
    out
}

/// Имя файла без папки, маленькими буквами.
fn base(file: &str) -> String {
    file.rsplit(['/', '\\']).next().unwrap_or(file).to_lowercase()
}

/// Призрак элемента эталона на ленте ученика.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Ghost {
    pub(crate) pos: f64,
    pub(crate) len: f64,
    pub(crate) fade_in: f64,
    pub(crate) fade_out: f64,
    /// Поставлен через источник: у ученика есть элемент с тем же куском записи.
    pub(crate) mapped: bool,
}

/// Где стоит элемент эталона у ученика. Если у ученика есть элемент с тем же файлом и
/// пересекающимся куском записи, призрак встаёт туда, где этот кусок звучит у ученика сейчас;
/// иначе — по положению в эталоне.
pub(crate) fn ghost_of(reference: &ReferenceItem, items: &[ItemInfo]) -> Ghost {
    let rate = |r: f64| if r > 0.0 { r } else { 1.0 };
    let ref_rate = rate(reference.rate);
    let (src_a, src_b) = (reference.offs, reference.offs + reference.len * ref_rate);
    let host = (!reference.file.is_empty())
        .then(|| {
            items.iter().find(|it| {
                it.take.as_ref().is_some_and(|take| {
                    base(&take.file) == base(&reference.file)
                        && take.offs < src_b
                        && take.offs + it.len * rate(take.rate) > src_a
                })
            })
        })
        .flatten();
    match host.and_then(|h| h.take.as_ref().map(|t| (h, t))) {
        Some((host, take)) => {
            let r = rate(take.rate);
            Ghost {
                pos: host.pos + (reference.offs - take.offs) / r,
                len: reference.len * ref_rate / r,
                fade_in: reference.fade_in,
                fade_out: reference.fade_out,
                mapped: true,
            }
        }
        None => Ghost {
            pos: reference.pos,
            len: reference.len,
            fade_in: reference.fade_in,
            fade_out: reference.fade_out,
            mapped: false,
        },
    }
}

/// Дорожка эталона для дорожки ученика: по имени, иначе по номеру.
fn reference_track<'a>(track: &TrackInfo, reference: &'a ReferenceView) -> Option<&'a ReferenceTrack> {
    let name = track.name.trim().to_lowercase();
    (!name.is_empty())
        .then(|| {
            reference
                .tracks
                .iter()
                .find(|r| r.name.trim().to_lowercase() == name)
        })
        .flatten()
        .or_else(|| reference.tracks.iter().find(|r| r.index == track.index))
}

/// Номера дорожек, на которые смотрят проверки шага.
pub(crate) fn highlighted(project: &ProjectState, tracks: &[TrackRef]) -> HashSet<i64> {
    tracks
        .iter()
        .filter_map(|t| match t {
            TrackRef::Index(i) => Some(*i),
            TrackRef::Name(name) => {
                let name = name.trim().to_lowercase();
                project
                    .tracks
                    .iter()
                    .find(|t| t.name.trim().to_lowercase() == name)
                    .map(|t| t.index)
            }
        })
        .collect()
}

/// Элемент с фейдами: трапеция внутри прямоугольника элемента.
fn item_shape(x: f32, w: f32, top: f32, h: f32, fi: f32, fo: f32) -> Vec<egui::Pos2> {
    let fi = fi.clamp(0.0, w);
    let fo = fo.clamp(0.0, w - fi);
    vec![
        pos2(x, top + h),
        pos2(x + fi, top),
        pos2(x + w - fo, top),
        pos2(x + w, top + h),
    ]
}

/// Описание элемента для подсказки при наведении.
fn item_text(it: &ItemInfo) -> String {
    const CHAN: [&str; 5] = ["стерео", "реверс", "моно (сумма)", "моно L", "моно R"];
    let mut text = format!(
        "{} · {} – {} ({} с) · фейды {} / {} мс · громкость {} дБ",
        it.take.as_ref().map_or("элемент", |t| if t.name.is_empty() {
            "элемент"
        } else {
            &t.name
        }),
        mmssd(it.pos),
        mmssd(it.pos + it.len),
        format!("{:.2}", it.len).replace('.', ","),
        (it.fade_in * 1000.0).round(),
        (it.fade_out * 1000.0).round(),
        db(it.vol)
    );
    if let Some(take) = &it.take {
        let mode = usize::try_from(take.chan_mode)
            .ok()
            .and_then(|i| CHAN.get(i))
            .map_or_else(|| take.chan_mode.to_string(), |s| s.to_string());
        text.push_str(&format!(" · {mode}"));
    }
    if it.mute {
        text.push_str(" · MUTE");
    }
    text
}

/// Ленту целиком: шапка, дорожки, сводка. `show_reference` — показывать ли призрак эталона.
pub(crate) fn show(
    ui: &mut Ui,
    project: &ProjectState,
    reference: Option<&ReferenceView>,
    highlight: &HashSet<i64>,
    show_reference: &mut bool,
    transport: &mut Option<Transport>,
) {
    let tracks = &project.tracks;
    let reference_shown = reference.filter(|_| *show_reference);
    let ghosts: Vec<Vec<Ghost>> = tracks
        .iter()
        .map(|t| {
            reference_shown
                .and_then(|r| reference_track(t, r))
                .map(|rt| rt.items.iter().map(|ri| ghost_of(ri, &t.items)).collect())
                .unwrap_or_default()
        })
        .collect();
    let ghost_end = ghosts.iter().flatten().map(|g| g.pos + g.len).fold(0.0, f64::max);
    let marker_end = project
        .markers
        .iter()
        .map(|m| m.end.unwrap_or(m.pos))
        .chain(
            reference_shown
                .into_iter()
                .flat_map(|r| r.markers.iter().map(|m| m.end.unwrap_or(m.pos))),
        )
        .fold(0.0, f64::max);
    let length = [
        10.0,
        project.project.length,
        project.transport.cursor + 1.0,
        ghost_end,
        marker_end,
    ]
    .into_iter()
    .fold(0.0, f64::max);
    let playing = project.transport.playing;
    let head = project.transport.head();
    let items: usize = tracks.iter().map(|t| t.items.len()).sum();

    // шапка: имя, сводка, транспорт, эталон, последнее действие
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let name = if project.project.name.is_empty() {
            "проект без имени"
        } else {
            &project.project.name
        };
        ui.label(
            RichText::new(format!("{name}{}", if project.project.dirty { " *" } else { "" }))
                .font(theme::strong(theme::body_size(ui.style()))),
        );
        let rate = if project.project.srate_use && project.project.srate > 0.0 {
            format!("{} Гц", project.project.srate)
        } else if project.project.srate > 0.0 {
            format!(
                "частота устройства (в проекте {} не включена)",
                project.project.srate
            )
        } else {
            "частота устройства".into()
        };
        let tabs = if project.project.tabs > 1 {
            format!(" · вкладок {}", project.project.tabs)
        } else {
            String::new()
        };
        let count = tracks.len() as u32;
        let pieces = items as u32;
        ui.label(
            RichText::new(format!(
                "{count} {} · {pieces} {} · {} · {rate}{tabs}",
                plural(count, "дорожка", "дорожки", "дорожек"),
                plural(pieces, "элемент", "элемента", "элементов"),
                mmss(project.project.length)
            ))
            .color(theme::TEXT_DIM),
        );
        let (state, color) = if project.transport.recording {
            ("● запись", theme::ERROR)
        } else if playing {
            ("▶ играет", theme::OK)
        } else {
            ("■ стоп", theme::TEXT_DIM)
        };
        ui.label(RichText::new(format!("{state} {}", mmssd(head))).color(color));
        let button = if playing {
            "■ стоп"
        } else {
            "▶ играть"
        };
        if ui.button(button).on_hover_text("транспорт REAPER").clicked() {
            *transport = Some(if playing { Transport::Stop } else { Transport::Play });
        }
        if reference.is_some() {
            ui.checkbox(show_reference, "эталон")
                .on_hover_text("элементы эталона преподавателя: начало, конец и фейды");
        }
        if !project.project.last_action.is_empty() {
            ui.label(
                RichText::new(format!("последнее действие: {}", project.project.last_action))
                    .italics()
                    .color(theme::TEXT_DIM),
            );
        }
    });
    ui.add_space(6.0);

    // имена дорожек слева, лента справа
    let height = RULER + tracks.len().max(1) as f32 * (LANE + GAP);
    let width = ui.available_width();
    let (whole, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let names = Rect::from_min_size(whole.min, vec2(NAMES.min(width * 0.35), height));
    let canvas = Rect::from_min_max(pos2(names.right() + 8.0, whole.top()), whole.max);
    let painter = ui.painter_at(whole);
    let lit = |index: i64| highlight.contains(&index);
    let dim = |index: i64| !highlight.is_empty() && !lit(index);
    let lane_top = |k: usize| canvas.top() + RULER + k as f32 * (LANE + GAP);

    for (k, t) in tracks.iter().enumerate() {
        let row = Rect::from_min_size(pos2(names.left(), lane_top(k)), vec2(names.width(), LANE));
        name_cell(ui, row, t, lit(t.index), dim(t.index));
    }

    let response = ui.interact(canvas, ui.scope_id().with("ribbon"), Sense::click());
    let x_of = |t: f64| canvas.left() + (t / length) as f32 * canvas.width();
    painter.rect_filled(canvas, 4.0, BACK);
    if let Some((a, b)) = project.transport.selection() {
        let rect = Rect::from_x_y_ranges(x_of(a)..=x_of(b), canvas.y_range());
        painter.rect_filled(rect, 0.0, theme::TIME_SEL.gamma_multiply(0.12));
    }
    let small_font = FontId::proportional(10.0);
    for t in ticks(length) {
        let x = x_of(t);
        painter.line_segment(
            [pos2(x, canvas.top()), pos2(x, canvas.bottom())],
            Stroke::new(1.0, Color32::from_white_alpha(14)),
        );
        painter.text(
            pos2(x + 3.0, canvas.top() + 2.0),
            Align2::LEFT_TOP,
            mmss(t),
            small_font.clone(),
            theme::TEXT_FAINT,
        );
    }
    // маркеры эталона — пунктиром, под маркерами ученика
    for m in reference_shown.map(|r| r.markers.as_slice()).unwrap_or_default() {
        let x = x_of(m.pos);
        painter.extend(Shape::dashed_line(
            &[pos2(x, canvas.top() + MARKS), pos2(x, canvas.bottom())],
            Stroke::new(1.0, theme::GHOST.gamma_multiply(0.8)),
            4.0,
            3.0,
        ));
        painter.text(
            pos2(x + 3.0, canvas.bottom() - 3.0),
            Align2::LEFT_BOTTOM,
            &m.name,
            small_font.clone(),
            theme::GHOST,
        );
    }
    for m in &project.markers {
        let x = x_of(m.pos);
        if let (true, Some(end)) = (m.region, m.end) {
            let rect = Rect::from_min_max(
                pos2(x, canvas.top() + RULER - 6.0),
                pos2(x_of(end).max(x + 1.0), canvas.top() + RULER - 2.0),
            );
            painter.rect_filled(rect, 0.0, REGION);
        }
        let color = if m.region {
            REGION
        } else {
            theme::MARKER.gamma_multiply(0.8)
        };
        painter.line_segment(
            [pos2(x, canvas.top() + MARKS), pos2(x, canvas.bottom())],
            Stroke::new(1.0, color),
        );
        painter.text(
            pos2(x + 3.0, canvas.top() + MARKS + 1.0),
            Align2::LEFT_TOP,
            &m.name,
            small_font.clone(),
            theme::TEXT,
        );
    }
    let mut hover_text: Option<String> = None;
    let pointer = response.hover_pos();
    for (k, t) in tracks.iter().enumerate() {
        let top = lane_top(k);
        let lane = Rect::from_min_size(pos2(canvas.left(), top), vec2(canvas.width(), LANE));
        let back = if lit(t.index) { LANE_LIT } else { LANE_BACK };
        painter.rect_filled(
            lane,
            0.0,
            if dim(t.index) {
                back.gamma_multiply(0.55)
            } else {
                back
            },
        );
        for it in &t.items {
            let x = x_of(it.pos);
            let w = (x_of(it.pos + it.len) - x).max(2.0);
            let fi = x_of(it.pos + it.fade_in) - x;
            let fo = x_of(it.pos + it.len) - x_of(it.pos + it.len - it.fade_out);
            let rect = Rect::from_min_size(pos2(x, top), vec2(w, LANE));
            painter.rect_filled(rect, 2.0, ITEM_BACK);
            let body = if it.mute {
                theme::ITEM_MUTED
            } else if it.selected {
                theme::ITEM_SELECTED
            } else {
                theme::ITEM
            };
            painter.add(Shape::convex_polygon(
                item_shape(x, w, top, LANE, fi, fo),
                body,
                Stroke::NONE,
            ));
            if it.selected {
                painter.rect_stroke(
                    rect,
                    2.0,
                    Stroke::new(1.0, theme::ITEM_EDGE_SELECTED),
                    StrokeKind::Inside,
                );
            }
            if w > 40.0 {
                if let Some(take) = &it.take {
                    painter.with_clip_rect(rect.shrink(1.0)).text(
                        pos2(x + 4.0, top + LANE - 5.0),
                        Align2::LEFT_BOTTOM,
                        &take.name,
                        small_font.clone(),
                        theme::TEXT,
                    );
                }
            }
            if pointer.is_some_and(|p| rect.contains(p)) {
                hover_text = Some(item_text(it));
            }
        }
        for g in &ghosts[k] {
            let x = x_of(g.pos);
            let w = (x_of(g.pos + g.len) - x).max(2.0);
            let fi = x_of(g.pos + g.fade_in) - x;
            let fo = x_of(g.pos + g.len) - x_of(g.pos + g.len - g.fade_out);
            let mut outline = item_shape(x, w, top, LANE, fi, fo);
            painter.add(Shape::convex_polygon(
                outline.clone(),
                theme::GHOST.gamma_multiply(0.14),
                Stroke::NONE,
            ));
            outline.push(outline[0]);
            let stroke = Stroke::new(1.5, theme::GHOST);
            painter.extend(Shape::dashed_line(&outline, stroke, 6.0, 4.0));
            for edge in [x, x + w] {
                painter.extend(Shape::dashed_line(
                    &[pos2(edge, top), pos2(edge, top + LANE)],
                    Stroke::new(1.5, theme::GHOST.gamma_multiply(0.9)),
                    3.0,
                    3.0,
                ));
            }
            let rect = Rect::from_min_size(pos2(x, top), vec2(w, LANE));
            if hover_text.is_none() && pointer.is_some_and(|p| rect.contains(p)) {
                hover_text = Some(format!(
                    "эталон{}: {} – {} ({} с) · фейды {} / {} мс",
                    if g.mapped {
                        ""
                    } else {
                        " (по положению в проекте эталона)"
                    },
                    mmssd(g.pos),
                    mmssd(g.pos + g.len),
                    format!("{:.2}", g.len).replace('.', ","),
                    (g.fade_in * 1000.0).round(),
                    (g.fade_out * 1000.0).round()
                ));
            }
        }
    }
    let x = x_of(head);
    painter.line_segment(
        [pos2(x, canvas.top()), pos2(x, canvas.bottom())],
        Stroke::new(1.5, theme::CURSOR),
    );
    response.widget_info(|| {
        let mut info = WidgetInfo::labeled(Role::Slider, true, "Лента проекта");
        info.value = Some(head);
        info
    });
    let response =
        response.on_hover_text(hover_text.unwrap_or_else(|| "щелчок — перемотать REAPER сюда".into()));
    if response.clicked() {
        if let Some(p) = response.interact_pointer_pos() {
            let share = ((p.x - canvas.left()) / canvas.width()).clamp(0.0, 1.0);
            *transport = Some(Transport::Seek(share as f64 * length));
        }
    }

    // сводка по дорожкам
    ui.add_space(6.0);
    for t in tracks {
        let mut parts = Vec::new();
        if !t.fx.is_empty() {
            let chain: Vec<String> =
                t.fx.iter()
                    .map(|f| {
                        format!(
                            "{}{}{}",
                            f.label(),
                            if f.enabled { "" } else { " (выкл)" },
                            if f.offline { " (офлайн)" } else { "" }
                        )
                    })
                    .collect();
            parts.push(format!("FX: {}", chain.join(" → ")));
        }
        if !t.sends.is_empty() {
            let sends: Vec<String> = t
                .sends
                .iter()
                .map(|s| {
                    format!(
                        "→ {} ({} дБ{})",
                        s.dest.map_or("?".into(), |d| d.to_string()),
                        db(s.vol),
                        if s.mute { ", mute" } else { "" }
                    )
                })
                .collect();
            parts.push(format!("посылы: {}", sends.join(", ")));
        }
        if !t.envelopes.is_empty() {
            let envs: Vec<String> = t
                .envelopes
                .iter()
                .map(|e| {
                    let count = e.count;
                    format!(
                        "{} ({count} {})",
                        e.name,
                        plural(count, "точка", "точки", "точек")
                    )
                })
                .collect();
            parts.push(format!("огибающие: {}", envs.join(", ")));
        }
        if t.armed {
            parts.push(format!(
                "запись: вход {}, мониторинг {}",
                t.rec_input,
                if t.rec_mon != 0.0 { "вкл" } else { "выкл" }
            ));
        }
        if !parts.is_empty() {
            small(
                ui,
                format!("{}. {} · {}", t.index, track_name(t), parts.join(" · ")),
            );
        }
    }
    if !project.master.fx.is_empty() {
        let chain: Vec<String> = project
            .master
            .fx
            .iter()
            .map(|f| format!("{}{}", f.label(), if f.enabled { "" } else { " (выкл)" }))
            .collect();
        small(
            ui,
            format!(
                "Мастер · FX: {} · {} дБ",
                chain.join(" → "),
                db(project.master.vol)
            ),
        );
    }
    let render = &project.render;
    small(
        ui,
        format!(
            "Рендер: {} · {} · каналов {} · {} · папка {} · имя {}",
            render.format_name(),
            if render.srate > 0.0 {
                format!("{} Гц", render.srate)
            } else {
                "частота проекта".into()
            },
            render.channels,
            render.bounds_name(),
            if render.file.is_empty() {
                "—"
            } else {
                &render.file
            },
            if render.pattern.is_empty() {
                "—"
            } else {
                &render.pattern
            },
        ),
    );
}

fn track_name(t: &TrackInfo) -> &str {
    if t.name.is_empty() {
        "без имени"
    } else {
        &t.name
    }
}

/// Имя дорожки слева от ленты и значки: MUTE, SOLO, запись, папка, эффекты.
fn name_cell(ui: &mut Ui, rect: Rect, t: &TrackInfo, lit: bool, dim: bool) {
    let painter = ui.painter_at(rect);
    let color = if lit {
        theme::TEXT
    } else if dim {
        theme::TEXT_FAINT
    } else {
        theme::TEXT_DIM
    };
    if lit {
        painter.rect_filled(rect, 4.0, LANE_LIT);
    }
    let font = if lit {
        theme::strong(13.0)
    } else {
        FontId::proportional(13.0)
    };
    painter.text(
        pos2(rect.left() + 6.0, rect.center().y),
        Align2::LEFT_CENTER,
        format!("{}. {}", t.index, track_name(t)),
        font,
        color,
    );
    let mut badges: Vec<(String, Color32)> = Vec::new();
    if t.mute {
        badges.push(("M".into(), theme::MUTE_ON));
    }
    if t.solo > 0.0 {
        badges.push(("S".into(), theme::SOLO_ON));
    }
    if t.armed {
        badges.push(("REC".into(), theme::ERROR));
    }
    if t.folder_depth == 1 {
        badges.push(("папка".into(), theme::TEXT_DIM));
    }
    let fx = t.fx.iter().filter(|f| !f.offline).count();
    if fx > 0 {
        badges.push((format!("{fx} FX"), theme::FX_ON));
    }
    let mut x = rect.right() - 4.0;
    for (text, color) in badges.iter().rev() {
        let galley = painter.layout_no_wrap(text.clone(), FontId::proportional(10.0), color.to_owned());
        let size = galley.size() + vec2(8.0, 2.0);
        let badge = Rect::from_min_size(pos2(x - size.x, rect.center().y - size.y / 2.0), size);
        painter.rect_stroke(badge, 3.0, Stroke::new(1.0, *color), StrokeKind::Inside);
        painter.galley(badge.min + vec2(4.0, 1.0), galley, *color);
        x = badge.left() - 4.0;
    }
    let mut hint = format!(
        "дорожка {}: громкость {} дБ, панорама {}%",
        t.index,
        db(t.vol),
        (t.pan * 100.0).round()
    );
    if lit {
        hint.push_str(" · проверяется на этом шаге");
    }
    ui.interact(rect, ui.scope_id().with(("track-name", t.index)), Sense::hover())
        .on_hover_text(hint);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::course::TakeInfo;

    fn item(pos: f64, len: f64, file: &str, offs: f64) -> ItemInfo {
        ItemInfo {
            pos,
            len,
            take: Some(TakeInfo {
                file: file.into(),
                offs,
                rate: 1.0,
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn a_ghost_follows_the_same_piece_of_the_recording() {
        // у эталона речь с 3-й секунды записи стоит в начале проекта; ученик ещё не резал:
        // запись лежит с 1-й секунды ленты целиком — призрак встаёт на 4-ю секунду
        let reference = ReferenceItem {
            pos: 0.0,
            len: 5.0,
            file: "C:\\уроки\\Speech.wav".into(),
            offs: 3.0,
            rate: 1.0,
            ..Default::default()
        };
        let ghost = ghost_of(&reference, &[item(1.0, 20.0, "D:/ученики/speech.WAV", 0.0)]);
        assert!(ghost.mapped);
        assert_eq!((ghost.pos, ghost.len), (4.0, 5.0));
        // другой файл — по положению в эталоне
        let ghost = ghost_of(&reference, &[item(1.0, 20.0, "music.wav", 0.0)]);
        assert!(!ghost.mapped);
        assert_eq!(ghost.pos, 0.0);
    }

    #[test]
    fn time_in_words() {
        assert_eq!(mmss(75.9), "1:15");
        assert_eq!(mmss(-3.0), "−0:03");
        assert_eq!(mmssd(65.25), "1:05,2");
        assert_eq!(db(-3.0), "−3,0");
        assert_eq!(db(1.5), "+1,5");
        assert_eq!(db(-200.0), "−∞");
        assert_eq!(ticks(30.0), [0.0, 5.0, 10.0, 15.0, 20.0, 25.0, 30.0]);
        assert_eq!(ticks(10.0).len(), 11);
    }

    #[test]
    fn checks_light_tracks_by_number_and_by_name() {
        let project = ProjectState {
            tracks: vec![
                TrackInfo {
                    index: 1,
                    name: "Речь".into(),
                    ..Default::default()
                },
                TrackInfo {
                    index: 2,
                    name: "Музыка".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let lit = highlighted(&project, &[TrackRef::Index(1), TrackRef::Name(" музыка ".into())]);
        assert_eq!(lit, HashSet::from([1, 2]));
        assert!(highlighted(&project, &[TrackRef::Name("Шум".into())]).is_empty());
    }
}
