//! Панель эффекта FX 1–4 виртуального пульта дома — как экран эффекта цифрового пульта: вид
//! эффекта, заводские пресеты, ручки, а у дилея ещё темп с TAP и доли такта. Открывается щелчком
//! по имени эффекта на пульте урока и встаёт на место шагов урока, как панель канала.
//!
//! Какие у эффекта ручки, как они подписаны, какие у него пресеты и виды, говорит программа: окно
//! их только рисует, крутит ручки положениями 0…1 и просит программу поставить пресет, вид, долю
//! такта или темп. Экран эффекта рисуется по эффекту в единицах, как его играет программа звука:
//! у реверберации — спад хвоста на низах, серединах и верхах, у дилея — повторы, у хоруса — два
//! голоса, один выше звука, другой ниже.

use crate::channel::{self, toggle_sized, Dial, Head, Heading, Knobs, Live, Need, Open};
use crate::mirror::{db_text, Knob};
use crate::model::{FxDetail, FxEffect, FxTempo};
use egui::{
    pos2, vec2, Align2, Color32, FontId, Id, Pos2, Rect, RichText, Role, Sense, Shape, Stroke, Ui, WidgetInfo,
};
use mixpilot_ui::{graph, theme};
use serde_json::json;
use std::collections::BTreeMap;

/// У ручек эффекта пределов нет: каждая ходит по всему 0…1.
static NO_LIMITS: BTreeMap<String, [f64; 2]> = BTreeMap::new();

/// Удары TAP старше этого не в счёт: темп считается заново, секунды.
const TAP_GAP: f64 = 3.1;
/// Сколько последних ударов TAP в счёт.
const TAP_KEEP: usize = 6;
/// Темп, BPM: от и до.
const BPM_LEAST: f64 = 10.0;
const BPM_MOST: f64 = 300.0;
/// Низ шкалы экрана эффекта, дБ.
const FLOOR_DB: f64 = -60.0;
/// Запас над нулём у экрана ревербератора, дБ: на столько громче середины бывают басы хвоста.
const BASS_DB: f64 = 6.0;
/// Панель уже этого — вид эффекта и пресет встают двумя рядами.
const KIND_AND_PRESET: f32 = 440.0;

/// В обычной шапке у эффекта помещаются ряд с видом и пресетом и под ним ручки в два ряда, в плотной
/// вид и пресет стоят рядом с заголовком.
const NEED: Need = Need {
    roomy: 310.0,
    tight: 222.0,
};

/// Нарисовать панель эффекта. `name` — имя с полосы пульта: его видно, пока программа не прислала
/// панель.
pub(crate) fn show(
    ui: &mut Ui,
    name: &str,
    detail: Option<&FxDetail>,
    _live: &Live,
    open: &Open,
    knobs: &mut Vec<Knob>,
) {
    let title = detail.map_or_else(|| name.to_string(), title);
    // вид и пресет рядом с заголовком видны в самом ряду
    let short = detail.map_or_else(|| title.clone(), |d| format!("FX{}", d.fx));
    let mut none = 0u8;
    let heading = Heading {
        title: &title,
        short: &short,
        id: "fx-tab",
        need: NEED,
        row: detail.map_or(0.0, row_width),
    };
    let Head { wide, low, beside } =
        channel::head(ui, &heading, &[] as &[(u8, &str)], &mut none, open, knobs);
    let Some(d) = detail else {
        channel::waiting(ui, "панель эффекта");
        return;
    };
    let prefix = format!("f.{}.", d.fx.saturating_sub(1));
    let mut knob = Knobs::new(&d.raw, &NO_LIMITS, prefix, knobs, open.fits);
    // вид и пресет — рядом с заголовком, если шапка плотная, иначе под ней: одним рядом, на узкой
    // панели — двумя
    if let Some(place) = beside {
        let mut row = channel::row_beside(ui, place);
        kinds(&mut row, &mut knob, d);
        preset(&mut row, &mut knob, d);
    } else if d.kinds.len() > 1 && ui.available_width() < KIND_AND_PRESET {
        ui.horizontal(|ui| kinds(ui, &mut knob, d));
        ui.add_space(4.0);
        ui.horizontal(|ui| preset(ui, &mut knob, d));
    } else {
        ui.horizontal(|ui| {
            kinds(ui, &mut knob, d);
            preset(ui, &mut knob, d);
        });
    }
    if beside.is_none() {
        ui.add_space(8.0);
    }
    // экран эффекта — шире квадратного графика канала: по ширине у него идёт время
    let side = channel::level_side(ui, wide, low);
    let size = if wide {
        vec2((side * 1.45).min(ui.available_width() * 0.46).max(side), side)
    } else {
        vec2(ui.available_width().min(420.0).max(side), side)
    };
    channel::beside_graph(
        ui,
        wide,
        |ui| screen(ui, size, d),
        |ui| {
            // ряды темпа под ручками дилея: их высота намерена в прошлом кадре
            let rows_id = Id::unique(("fx-tempo-rows", d.fx));
            let rows = d.tempo.as_ref().map_or(0.0, |_| {
                ui.data(|data| data.get_temp::<f32>(rows_id)).unwrap_or(TEMPO_H)
            });
            dials(ui, &mut knob, d, rows);
            if let Some(tempo) = &d.tempo {
                let rows = tempo_rows(ui, &mut knob, d.fx, tempo);
                ui.data_mut(|data| data.insert_temp(rows_id, rows));
            }
            channel::note(ui, &d.note);
            if !d.heard {
                channel::note(
                    ui,
                    "Ручки слышны, когда звук дома считает программа MixPilot. Звук в браузере играет \
                     эффект только по виду и пресету.",
                );
            }
        },
    );
}

/// Ширина ряда с видом и пресетом.
fn row_width(d: &FxDetail) -> f32 {
    let kinds = d.kinds.len();
    let kinds = if kinds > 1 {
        36.0 + 70.0 * kinds as f32
    } else {
        0.0
    };
    kinds + 236.0
}

/// Заголовок панели: «FX2 · реверб · Plate (изменён)».
fn title(d: &FxDetail) -> String {
    let mut text = format!("FX{} · {}", d.fx, d.kind_name);
    if !d.preset.is_empty() {
        text.push_str(&format!(" · {}", d.preset));
        if d.changed {
            text.push_str(" (изменён)");
        }
    }
    text
}

fn dim(text: &str) -> RichText {
    RichText::new(text).color(theme::text_dim()).size(12.5)
}

/// Вид эффекта, если у этого FX их несколько.
fn kinds(ui: &mut Ui, knob: &mut Knobs, d: &FxDetail) {
    if d.kinds.len() < 2 {
        return;
    }
    ui.spacing_mut().item_spacing.x = 4.0;
    ui.label(dim("вид"));
    let mut kind = d.kind;
    let options: Vec<(u32, &str)> = d.kinds.iter().map(|k| (k.kind, k.name.as_str())).collect();
    if crate::screens::segmented(ui, &mut kind, &options, true) && kind != d.kind {
        knob.command(json!({ "type": "mixer-fx-type", "fx": d.fx, "kind": kind }));
    }
    ui.add_space(10.0);
}

/// Пресет эффекта: заводские пресеты списком.
fn preset(ui: &mut Ui, knob: &mut Knobs, d: &FxDetail) {
    ui.spacing_mut().item_spacing.x = 4.0;
    ui.label(dim("пресет"));
    let shown = if d.preset.is_empty() {
        "—".to_string()
    } else if d.changed {
        format!("{} *", d.preset)
    } else {
        d.preset.clone()
    };
    let combo = egui::ComboBox::from_id_salt(("fx-preset", d.fx))
        .selected_text(shown)
        .width(180.0)
        .height(320.0)
        .show_ui(ui, |ui| {
            for name in &d.presets {
                let current = *name == d.preset && !d.changed;
                if ui.selectable_label(current, name).clicked() {
                    knob.command(json!({ "type": "mixer-fx-preset", "fx": d.fx, "name": name }));
                }
            }
        });
    let label = format!("FX{}: пресет", d.fx);
    combo
        .response
        .widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, label.clone()));
    combo.response.on_hover_text(if d.changed {
        "Ручки пресета крутили (звёздочка). Выбрать пресет снова — вернуть его ручки"
    } else {
        "Заводские пресеты эффекта: выбранный ставит все ручки сразу"
    });
}

/// Ручки эффекта: у реверберации шесть, в два ряда; у дилея и хоруса — три в ряд. `under` — высота
/// рядов под ними.
fn dials(ui: &mut Ui, knob: &mut Knobs, d: &FxDetail, under: f32) {
    let labels: Vec<String> = d
        .knobs
        .iter()
        .map(|k| format!("FX{}: {}", d.fx, k.label))
        .collect();
    let dials: Vec<Dial> = d
        .knobs
        .iter()
        .zip(&labels)
        .map(|(k, label)| Dial::new(label, &k.part, &k.text, &k.hint, true).back_to(k.reset))
        .collect();
    if dials.is_empty() {
        return;
    }
    let rows: Vec<&[Dial]> = if dials.len() > 3 {
        let half = dials.len().div_ceil(2);
        vec![&dials[..half], &dials[half..]]
    } else {
        vec![&dials[..]]
    };
    channel::dial_rows(ui, knob, &rows, under);
}

/// Высота рядов темпа, пока их не намерили.
const TEMPO_H: f32 = 64.0;

/// Темп дилея: BPM, TAP, доли такта. Возвращает высоту этих рядов вместе с промежутком над ними.
fn tempo_rows(ui: &mut Ui, knob: &mut Knobs, fx: u32, tempo: &FxTempo) -> f32 {
    let top = ui.cursor().top();
    let taps_id = Id::unique(("fx-taps", fx));
    let now = ui.input(|i| i.time);
    let mut times: Vec<f64> = ui.data(|d| d.get_temp(taps_id)).unwrap_or_default();
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(dim("темп"));
        ui.label(RichText::new(format!("{:.0} BPM", tempo.bpm)).font(theme::strong(15.0)));
        if !tempo.beat.is_empty() {
            ui.label(dim(&format!("удар {}", tempo.beat)));
        }
        let button = ui
            .add(egui::Button::new(RichText::new("TAP").font(theme::strong(13.0))).min_size(vec2(54.0, 26.0)))
            .on_hover_text("Стучите в такт музыке: темп считается по последним ударам, от трёх");
        let label = format!("FX{fx}: TAP");
        button.widget_info(|| WidgetInfo::labeled(Role::Button, true, label.clone()));
        if button.clicked() {
            if let Some(bpm) = tap(&mut times, now) {
                knob.command(json!({ "type": "mixer-fx-tempo", "fx": fx, "bpm": bpm }));
            }
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(TAP_GAP));
        }
        let tapping = times.last().is_some_and(|t| now - t <= TAP_GAP);
        if tapping && times.len() < 3 {
            ui.label(
                RichText::new("стучите дальше")
                    .color(theme::text_faint())
                    .size(12.5),
            );
        }
    });
    ui.data_mut(|d| d.insert_temp(taps_id, times));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = RATIO_GAP;
        let least = match ratio_padding(ui, tempo) {
            Some(padding) => {
                ui.spacing_mut().button_padding.x = padding;
                RATIO_LEAST
            }
            None => channel::TOGGLE,
        };
        ui.label(dim(RATIO_TITLE));
        ui.add_space(RATIO_SPACE);
        for r in &tempo.ratios {
            let label = format!("FX{fx}: доля такта {}", r.name);
            if toggle_sized(ui, &r.name, &label, r.on, true, least) && !r.on {
                knob.command(json!({ "type": "mixer-fx-ratio", "fx": fx, "ratio": r.name }));
            }
        }
    });
    let height = ui.cursor().top() - top;
    let line = match (&tempo.ratio, &tempo.time) {
        (Some(ratio), Some(time)) if tempo.div => {
            format!("Время повтора — от темпа: {ratio} удара, {time}. Ручка времени выключает долю такта.")
        }
        _ => "Время повтора задаёт ручка. Кнопка доли такта ставит его от темпа.".into(),
    };
    channel::note(ui, &line);
    height
}

/// Ряд долей такта: подпись, зазор после неё, промежуток между кнопками и самая маленькая кнопка.
const RATIO_TITLE: &str = "доля такта";
const RATIO_SPACE: f32 = 2.0;
const RATIO_GAP: f32 = 3.0;
const RATIO_LEAST: egui::Vec2 = vec2(22.0, 22.0);
/// Поле кнопки доли такта слева и справа — не уже этого.
const RATIO_PADDING: f32 = 4.0;

/// Поле у кнопок долей такта, с которым они все встают в один ряд. `None` — кнопки обычные: они и так
/// помещаются в ряд или места мало и для узких — тогда рядов будет два.
fn ratio_padding(ui: &Ui, tempo: &FxTempo) -> Option<f32> {
    let width = |text: &str, size: f32| {
        let font = FontId::proportional(size);
        ui.painter()
            .layout_no_wrap(text.into(), font, Color32::WHITE)
            .size()
            .x
    };
    let texts: Vec<f32> = tempo
        .ratios
        .iter()
        .map(|r| width(&r.name, channel::TOGGLE_TEXT))
        .collect();
    let n = texts.len() as f32;
    let room = ui.available_width() - width(RATIO_TITLE, 12.5) - RATIO_SPACE - RATIO_GAP * n;
    let usual = ui.spacing().button_padding.x;
    let taken: f32 = texts
        .iter()
        .map(|w| (w + 2.0 * usual).max(channel::TOGGLE.x))
        .sum();
    let padding = ((room - texts.iter().sum::<f32>()) / (2.0 * n)).floor();
    (taken > room && padding >= RATIO_PADDING).then(|| padding.min(usual))
}

/// Удар TAP в момент `now`, секунды: как у пульта — пауза больше [`TAP_GAP`] начинает счёт
/// заново, в счёт идут последние [`TAP_KEEP`] ударов. Ударов три и больше — темп, BPM.
pub(crate) fn tap(times: &mut Vec<f64>, now: f64) -> Option<f64> {
    if times.last().is_some_and(|t| now - t > TAP_GAP) {
        times.clear();
    }
    times.push(now);
    if times.len() > TAP_KEEP {
        times.remove(0);
    }
    if times.len() < 3 {
        return None;
    }
    let beat = (times[times.len() - 1] - times[0]) / (times.len() - 1) as f64;
    let bpm = (60.0 / beat).round();
    (bpm.is_finite() && bpm >= BPM_LEAST).then(|| bpm.min(BPM_MOST))
}

// ---------------------------------------------------------------- экран эффекта

/// Поле экрана эффекта: по ширине — время от нуля до `span` секунд, по высоте — уровень от `top`
/// (обычно 0 дБ) до [`FLOOR_DB`].
struct TimePlot {
    area: Rect,
    span: f64,
    /// Верх шкалы, дБ.
    top: f64,
}

impl TimePlot {
    fn inside(screen: Rect, span: f64) -> TimePlot {
        TimePlot {
            area: Rect::from_min_max(
                pos2(screen.left() + 30.0, screen.top() + 10.0),
                pos2(screen.right() - 10.0, screen.bottom() - 20.0),
            ),
            span: span.max(0.01),
            top: 0.0,
        }
    }

    fn x(&self, seconds: f64) -> f32 {
        self.area.left() + (seconds / self.span).clamp(0.0, 1.0) as f32 * self.area.width()
    }

    fn y(&self, db: f64) -> f32 {
        let share = (db - self.top) / (FLOOR_DB - self.top);
        self.area.top() + share.clamp(0.0, 1.0) as f32 * self.area.height()
    }

    fn at(&self, seconds: f64, db: f64) -> Pos2 {
        pos2(self.x(seconds), self.y(db))
    }

    /// Сетка: уровни через 20 дБ с подписями слева, время с подписями снизу.
    fn grid(&self, painter: &egui::Painter, screen: Rect) {
        let line = Stroke::new(1.0, theme::screen_grid());
        let font = FontId::proportional(10.0);
        for db in [0.0, -20.0, -40.0, -60.0] {
            let y = self.y(db);
            painter.hline(self.area.x_range(), y, line);
            painter.text(
                pos2(screen.left() + 4.0, y),
                Align2::LEFT_CENTER,
                graph::signed(db),
                font.clone(),
                theme::text_faint(),
            );
        }
        // подпись — под своим делением; у правого края экрана сдвинута внутрь, а та, что налезла
        // бы на соседнюю, пропущена
        let step = time_step(self.span);
        let mut t = 0.0;
        let mut taken = f32::NEG_INFINITY;
        while t <= self.span + 1e-9 {
            let x = self.x(t);
            painter.vline(x, self.area.y_range(), line);
            let galley = painter.layout_no_wrap(seconds_text(t), font.clone(), theme::text_faint());
            let size = galley.size();
            let left = (x - size.x / 2.0).min(screen.right() - 4.0 - size.x);
            if left >= taken + 4.0 {
                painter.galley(
                    pos2(left, screen.bottom() - 4.0 - size.y),
                    galley,
                    theme::text_faint(),
                );
                taken = left + size.x;
            }
            t += step;
        }
    }
}

/// Шаг сетки по времени: не больше шести делений.
fn time_step(span: f64) -> f64 {
    [0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .find(|step| span / step <= 6.0)
        .unwrap_or(20.0)
}

/// Подпись деления времени: «0», «250 мс», «1,5 с», «2 с».
fn seconds_text(t: f64) -> String {
    if t == 0.0 {
        "0".into()
    } else if t < 1.0 - 1e-9 {
        format!("{:.0} мс", t * 1000.0)
    } else {
        let text = format!("{t:.2}");
        let text = text.trim_end_matches('0').trim_end_matches('.');
        format!("{} с", text.replace('.', ","))
    }
}

/// Время словами, как подписи ручек эффекта: «375 мс», «2,20 с».
fn time_words(seconds: f64) -> String {
    if seconds < 1.0 {
        format!("{:.0} мс", seconds * 1000.0)
    } else {
        format!("{:.2} с", seconds).replace('.', ",")
    }
}

/// Длительность экрана: до самого долгого, что на нём есть, с запасом, круглыми долями.
fn nice_span(seconds: f64) -> f64 {
    let s = seconds.max(0.05) * 1.1;
    let step = time_step(s);
    (s / step).ceil() * step
}

/// Экран эффекта размером `size`: что сейчас делает эффект.
fn screen(ui: &mut Ui, size: egui::Vec2, d: &FxDetail) {
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let name = match d.effect.kind.as_str() {
        "echo" => "График дилея",
        "chorus" => "График хоруса",
        _ => "График ревербератора",
    };
    response.widget_info(|| WidgetInfo::labeled(Role::Image, true, name));
    let hint = match d.effect.kind.as_str() {
        "echo" => "Повторы дилея: через сколько они идут и как стихают.",
        "chorus" => "Голоса хоруса: на сколько центов они выше и ниже звука и насколько громкие.",
        _ => {
            "Как стихает хвост: середина и верха — за сколько секунд на 60 дБ, низы — громче они \
              середины или тише."
        }
    };
    response.on_hover_text(hint);
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter_at(rect);
    graph::screen(&painter, rect);
    match d.effect.kind.as_str() {
        "echo" => echoes(&painter, rect, &d.effect),
        "chorus" => voices(&painter, rect, &d.effect),
        _ => decay(&painter, rect, &d.effect),
    }
}

/// Подписи в углу экрана: цветная чёрточка и текст.
fn legend(painter: &egui::Painter, area: Rect, lines: &[(Color32, String)]) {
    let font = FontId::proportional(11.0);
    let galleys: Vec<_> = lines
        .iter()
        .map(|(_, text)| painter.layout_no_wrap(text.clone(), font.clone(), theme::text_dim()))
        .collect();
    // подложка цвета экрана: подписи читаются и поверх столбиков и линий
    let widest = galleys.iter().map(|g| g.size().x).fold(0.0, f32::max);
    if widest > 0.0 {
        let back = Rect::from_min_max(
            pos2(area.right() - 6.0 - widest - 20.0, area.top() + 1.0),
            pos2(area.right() - 2.0, area.top() + 5.0 + 16.0 * lines.len() as f32),
        );
        painter.rect_filled(back, 4.0, theme::screen().gamma_multiply(0.85));
    }
    let mut y = area.top() + 4.0;
    for ((color, _), galley) in lines.iter().zip(galleys) {
        let left = area.right() - 6.0 - galley.size().x;
        if *color != Color32::TRANSPARENT {
            painter.line_segment(
                [pos2(left - 16.0, y + 7.0), pos2(left - 4.0, y + 7.0)],
                Stroke::new(2.5, *color),
            );
        }
        painter.galley(pos2(left, y), galley, theme::text_dim());
        y += 16.0;
    }
}

/// Реверберация и room: спад хвоста после предзадержки — на низах, серединах и верхах. У
/// программы с басами хвоста (`bass`) низы стихают вместе с серединой, только громче её или тише;
/// у прежней — за своё время.
fn decay(painter: &egui::Painter, rect: Rect, e: &FxEffect) {
    let pre = e.predelay.max(0.0);
    let mid = e.decay.max(0.01);
    let high = if e.high_decay > 0.0 { e.high_decay } else { mid };
    let (bass, low) = match e.bass {
        Some(db) => (db.clamp(-BASS_DB, BASS_DB), mid),
        None if e.low_decay > 0.0 => (0.0, e.low_decay),
        None => (0.0, mid),
    };
    // до пола шкалы линия низов идёт столько: спад тот же, а начало выше или ниже нуля
    let low_ends = low * (1.0 - bass / FLOOR_DB);
    let mut plot = TimePlot::inside(rect, nice_span(pre + low_ends.max(mid).max(high)));
    if e.bass.is_some() {
        plot.top = BASS_DB;
    }
    plot.grid(painter, rect);
    let inside = painter.with_clip_rect(plot.area.expand(1.0).intersect(painter.clip_rect()));
    let start = plot.at(pre, 0.0);
    // хвост на серединах — заливкой, все три — линиями
    let tail = [start, plot.at(pre + mid, FLOOR_DB)];
    graph::fill(&inside, &tail, plot.area.bottom(), theme::accent(), 0.3, 0.05);
    let lows = match e.bass {
        Some(_) => format!("низы {} дБ", db_text(bass).replace('.', ",")),
        None => format!("низы {}", time_words(low)),
    };
    let lines = [
        (theme::band(0), bass, low_ends, lows),
        (theme::accent(), 0.0, mid, format!("середина {}", time_words(mid))),
        (theme::band(2), 0.0, high, format!("верха {}", time_words(high))),
    ];
    for (color, from, seconds, _) in &lines {
        inside.line_segment(
            [plot.at(pre, *from), plot.at(pre + seconds, FLOOR_DB)],
            Stroke::new(2.0, *color),
        );
    }
    if pre > 0.0005 {
        inside.extend(Shape::dashed_line(
            &[pos2(start.x, plot.area.top()), pos2(start.x, plot.area.bottom())],
            Stroke::new(1.0, theme::text_dim().gamma_multiply(0.8)),
            3.0,
            3.0,
        ));
    }
    let mut words: Vec<(Color32, String)> = lines
        .into_iter()
        .map(|(color, _, _, words)| (color, words))
        .collect();
    if pre > 0.0005 {
        words.push((
            Color32::TRANSPARENT,
            format!("предзадержка {:.1} мс", pre * 1000.0).replace('.', ","),
        ));
    }
    legend(painter, plot.area, &words);
}

/// Дилей: звук и его повторы через `seconds`, каждый тише на обратную связь.
fn echoes(painter: &egui::Painter, rect: Rect, e: &FxEffect) {
    let every = e.seconds.max(0.001);
    let hold = e.feedback >= 0.999;
    let count = repeats(e.feedback);
    let plot = TimePlot::inside(rect, nice_span(every * (count as f64 + 0.3)));
    plot.grid(painter, rect);
    let inside = painter.with_clip_rect(plot.area.expand(1.0).intersect(painter.clip_rect()));
    let width = (plot.area.width() / (count as f32 + 2.0) * 0.35).clamp(3.0, 12.0);
    let bar = |t: f64, db: f64, color: Color32| {
        let x = plot.x(t);
        let top = plot.y(db);
        inside.rect_filled(
            Rect::from_x_y_ranges(x - width / 2.0..=x + width / 2.0, top..=plot.area.bottom()),
            2.0,
            color,
        );
    };
    bar(0.0, 0.0, theme::text_faint());
    for k in 1..=count {
        let db = if hold || k == 1 {
            0.0
        } else {
            20.0 * e.feedback.max(1e-6).log10() * (k - 1) as f64
        };
        if db < FLOOR_DB {
            break;
        }
        bar(every * k as f64, db, theme::accent());
    }
    let feedback = if hold {
        "удержание: повторы по кругу".to_string()
    } else {
        // без округления вверх, как у подписи ручки
        format!("обратная связь {:.0} %", (e.feedback * 100.0 + 1e-6).floor())
    };
    legend(
        painter,
        plot.area,
        &[
            (theme::text_faint(), "звук".into()),
            (theme::accent(), format!("повтор через {}", time_words(every))),
            (Color32::TRANSPARENT, feedback),
        ],
    );
}

/// Сколько повторов видно на экране дилея: пока они громче [`FLOOR_DB`], но не больше восьми.
fn repeats(feedback: f64) -> usize {
    if feedback >= 0.999 {
        return 6;
    }
    if feedback <= 0.001 {
        return 1;
    }
    let step = -20.0 * feedback.log10();
    (1 + (-FLOOR_DB / step).floor() as usize).clamp(1, 8)
}

/// Громкость голосов хоруса при плотности `density` (0…1), как у программы звука: первый голос с
/// плотностью чуть тише, второй — громче.
fn voice_gains(density: f64) -> [f64; 2] {
    let d = density.clamp(0.0, 1.0);
    [1.0 - 0.3 * d, 0.7 * d]
}

/// Хорус: звук и два голоса рядом с ним — столбики на своей высоте (в центах) и своей громкости.
/// Первый голос сдвинут на детюн, второй — на столько же в другую сторону.
fn voices(painter: &egui::Painter, rect: Rect, e: &FxEffect) {
    let cents = e.detune;
    let reach = cents.abs().max(10.0) * 1.5;
    let area = Rect::from_min_max(
        pos2(rect.left() + 10.0, rect.top() + 10.0),
        pos2(rect.right() - 10.0, rect.bottom() - 20.0),
    );
    // над столбиками — место для подписей: громкий голос не уходит под них
    let bars = area.with_min_y(area.top() + 38.0);
    let x = |c: f64| bars.center().x + (c / reach) as f32 * bars.width() / 2.0;
    let line = Stroke::new(1.0, theme::screen_grid());
    let font = FontId::proportional(10.0);
    for k in 0..=2 {
        painter.hline(bars.x_range(), bars.top() + k as f32 / 2.0 * bars.height(), line);
    }
    let signed = |c: f64| match c.round() {
        c if c > 0.0 => format!("+{c:.0}"),
        c if c < 0.0 => format!("−{:.0}", -c),
        _ => "0".into(),
    };
    let width = (area.width() * 0.05).clamp(5.0, 16.0);
    let bar = |c: f64, gain: f64, color: Color32| {
        painter.vline(x(c), bars.y_range(), line);
        painter.text(
            pos2(x(c), rect.bottom() - 4.0),
            Align2::CENTER_BOTTOM,
            signed(c),
            font.clone(),
            theme::text_faint(),
        );
        if gain > 0.005 {
            let top = bars.bottom() - gain as f32 * bars.height();
            painter.rect_filled(
                Rect::from_x_y_ranges(x(c) - width / 2.0..=x(c) + width / 2.0, top..=bars.bottom()),
                2.0,
                color,
            );
        }
    };
    let [first, second] = voice_gains(e.density);
    if cents.abs() >= 0.5 {
        bar(0.0, 0.0, Color32::TRANSPARENT);
        bar(-cents, second, theme::band(1));
    }
    bar(cents, first, theme::accent());
    let percent = |gain: f64| format!("{:.0} %", gain * 100.0);
    let mut words = vec![(
        theme::accent(),
        format!("голос {} цент., {}", signed(cents), percent(first)),
    )];
    if second > 0.005 {
        words.push((
            theme::band(1),
            format!("голос {} цент., {}", signed(-cents), percent(second)),
        ));
    }
    legend(painter, area, &words);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tap_counts_the_tempo_from_three_beats() {
        let mut times = Vec::new();
        assert_eq!(tap(&mut times, 10.0), None);
        assert_eq!(tap(&mut times, 10.5), None);
        assert_eq!(tap(&mut times, 11.0), Some(120.0));
        // шесть последних ударов, пауза больше 3,1 с — заново
        for k in 3..10 {
            tap(&mut times, 10.0 + 0.5 * k as f64);
        }
        assert_eq!(times.len(), 6);
        assert_eq!(tap(&mut times, 20.0), None);
        assert_eq!(times, vec![20.0]);
        // быстрее 300 BPM не бывает
        let mut fast = Vec::new();
        for k in 0..4 {
            tap(&mut fast, 0.1 * k as f64);
        }
        assert_eq!(tap(&mut fast, 0.4), Some(300.0));
    }

    #[test]
    fn delay_repeats_until_they_are_quiet() {
        assert_eq!(repeats(0.0), 1);
        assert_eq!(repeats(1.0), 6);
        // 30 %: −10,5 дБ на повтор — шесть повторов до −60 дБ
        assert_eq!(repeats(0.3), 6);
        assert_eq!(repeats(0.9), 8);
    }

    #[test]
    fn chorus_voices_trade_loudness_with_density() {
        assert_eq!(voice_gains(0.0), [1.0, 0.0], "без плотности — один голос");
        let [first, second] = voice_gains(1.0);
        assert!((first - 0.7).abs() < 1e-9 && (second - 0.7).abs() < 1e-9);
        assert_eq!(voice_gains(3.0), voice_gains(1.0));
    }

    #[test]
    fn the_time_plot_may_start_above_zero() {
        let mut plot = TimePlot::inside(Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 100.0)), 1.0);
        assert_eq!((plot.y(0.0), plot.y(FLOOR_DB)), (10.0, 80.0));
        plot.top = BASS_DB;
        assert_eq!((plot.y(BASS_DB), plot.y(FLOOR_DB)), (10.0, 80.0));
        assert!((plot.y(0.0) - (10.0 + 70.0 * 6.0 / 66.0)).abs() < 1e-3);
    }

    #[test]
    fn the_time_grid_has_round_steps() {
        assert_eq!(time_step(0.2), 0.05);
        assert_eq!(time_step(2.4), 0.5);
        assert_eq!(time_step(5.6), 1.0);
        assert!((nice_span(2.0) - 2.5).abs() < 1e-9);
        assert_eq!(seconds_text(0.25), "250 мс");
        assert_eq!(seconds_text(1.5), "1,5 с");
        assert_eq!(seconds_text(2.0), "2 с");
        assert_eq!(time_words(0.375), "375 мс");
        assert_eq!(time_words(2.2), "2,20 с");
    }
}
