//! Экраны эффектов дорожки: что эффект делает со звуком, нарисовано как на экране цифрового
//! пульта.
//!
//! Здесь только рисунок: числа даёт окно эффектов, экран их показывает. Сетка, кривые и ручки
//! на них общие с окном ученика (`mixpilot_ui::graph`).

use crate::theme;
use egui::{
    pos2, vec2, Align2, Color32, FontId, Painter, Pos2, Rect, Response, Role, Sense, Shape, Stroke, Ui, Vec2,
    WidgetInfo,
};
use mixpilot_ui::graph::{self, FreqPlot, Handle, LevelPlot, Mark};

/// Правый и верхний край графиков «вход и выход», дБFS: выше нуля — перегруз.
pub const LEVEL_HIGH_DB: f64 = 6.0;
/// Левый и нижний край графика компрессора и лимитера.
pub const LEVEL_LOW_DB: f64 = -60.0;
/// Левый и нижний край графика гейта: его порог доходит до −80 дБ.
pub const GATE_LOW_DB: f64 = -84.0;
/// Ширина метра рядом с графиком.
pub const METER_W: f32 = 50.0;
/// Низ шкалы метра уровня, дБFS.
const LISTEN_LOW_DB: f32 = -60.0;

fn small() -> FontId {
    FontId::proportional(10.0)
}

/// Число децибел без знака для метра: «6 дБ», «0,5 дБ».
fn plain_db(db: f32) -> String {
    // эффект, который звук не тронул, отдаёт и −0: минус у нуля не пишется
    let db = db.abs();
    if db >= 9.95 {
        format!("{db:.0} дБ")
    } else {
        format!("{db:.1} дБ").replace('.', ",")
    }
}

/// Уровень целыми децибелами, с настоящим знаком минус: «−18 дБ».
fn level_text(db: f64) -> String {
    let text = format!("{db:.0} дБ").replace('-', "−");
    if text == "−0 дБ" {
        "0 дБ".to_string()
    } else {
        text
    }
}

/// Цифры на ручках полос эквалайзера.
const DIGITS: [&str; 16] = [
    "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16",
];

/// Цифра полосы с номером `index` (с нуля).
pub fn digit(index: usize) -> &'static str {
    DIGITS.get(index).copied().unwrap_or("·")
}

/// Цвет полосы эквалайзера с номером `index` (с нуля): восемь цветов по кругу.
pub fn band_color(index: usize) -> Color32 {
    theme::band(index % 8)
}

// ---------------------------------------------------------------- эквалайзер

/// Полоса на экране эквалайзера.
pub struct BandView {
    /// Что полоса делает с частотами экрана ([`FreqPlot::freqs`]), дБ. У выключенной — пусто.
    pub levels: Vec<f64>,
    /// Где стоит её ручка.
    pub handle: Pos2,
    /// Полоса включена.
    pub enabled: bool,
}

/// Кривые эквалайзера: «колокол» каждой полосы её цветом и общая кривая поверх. `on` —
/// эквалайзер включён; у эквалайзера в обходе кривая серая, без «колоколов».
pub fn eq_curves(
    painter: &Painter,
    screen: Rect,
    plot: &FreqPlot,
    freqs: &[f64],
    total: &[f64],
    bands: &[BandView],
    on: bool,
) {
    let zero = plot.y(0.0);
    // кривая идёт от края экрана до края: за полем графика — с тем же наклоном, что у его края
    let to_edges = |mut points: Vec<Pos2>| {
        let n = points.len();
        if n >= 2 {
            let reach = |from: Pos2, next: Pos2, x: f32| {
                pos2(x, from.y + (from.y - next.y) / (from.x - next.x) * (x - from.x))
            };
            let first = reach(points[0], points[1], screen.left());
            let last = reach(points[n - 1], points[n - 2], screen.right());
            points.insert(0, first);
            points.push(last);
        }
        points
    };
    if on {
        for (index, band) in bands.iter().enumerate() {
            if !band.enabled || band.levels.len() != freqs.len() {
                continue;
            }
            let color = band_color(index);
            let points = to_edges(plot.points(freqs, |k| band.levels[k]));
            graph::fill(painter, &points, zero, color, 0.5, 0.1);
            // контур «колокола» — только там, где полоса что-то меняет: вдали от неё он лёг бы
            // на линию нуля
            let outline: Vec<Pos2> = plot
                .points(freqs, |k| band.levels[k])
                .into_iter()
                .zip(&band.levels)
                .filter(|(_, db)| db.abs() > 0.1)
                .map(|(point, _)| point)
                .collect();
            painter.add(Shape::line(outline, Stroke::new(1.0, color.gamma_multiply(0.9))));
        }
    }
    let points = to_edges(plot.points(freqs, |k| total[k]));
    let line = if on { theme::text() } else { theme::text_faint() };
    painter.add(Shape::line(points, Stroke::new(2.0, line)));
}

/// Ручки полос на кривой. `hot` — ручка под указателем, `held` — в руке: она рисуется поверх
/// остальных.
pub fn eq_handles(painter: &Painter, bands: &[BandView], hot: Option<usize>, held: Option<usize>, on: bool) {
    let top = held.or(hot);
    let order = (0..bands.len()).filter(|i| Some(*i) != top).chain(top);
    for index in order {
        let Some(band) = bands.get(index) else {
            continue;
        };
        graph::handle(
            painter,
            &Handle {
                center: band.handle,
                color: band_color(index),
                mark: Mark::Text(digit(index)),
                selected: held == Some(index),
                hot: top == Some(index),
                active: on && band.enabled,
            },
        );
    }
}

// ---------------------------------------------------------------- вход и выход

/// Что эффект делает со звуком прямо сейчас: на графике «вход и выход» это точка.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Live {
    /// Уровень на входе, дБFS.
    pub input: f64,
    /// Уровень на выходе, каким он был бы, если бы эффект звук не убавлял, дБFS.
    pub straight: f64,
    /// На сколько эффект сейчас убавляет, дБ: ноль или больше.
    pub squeeze: f64,
}

/// График «вход и выход»: что на нём нарисовано.
pub struct Transfer<'a> {
    /// Имя графика для экранного диктора.
    pub label: &'a str,
    /// Что видно на графике, для подсказки.
    pub hint: &'a str,
    /// Эффект включён: у эффекта в обходе график серый, без точки уровня.
    pub on: bool,
    /// Левый и нижний край графика, дБFS.
    pub low: f64,
    /// Уровень на выходе по уровню на входе, дБ.
    pub law: &'a dyn Fn(f64) -> f64,
    /// Порог: пунктир сверху вниз.
    pub threshold: Option<f64>,
    /// Потолок: пунктир слева направо.
    pub ceiling: Option<f64>,
    /// Что эффект делает сейчас. `None` — звук через него не идёт.
    pub live: Option<Live>,
}

/// Нарисовать график «вход и выход» со стороной `side`.
pub fn transfer(ui: &mut Ui, side: f32, t: &Transfer) -> Response {
    let (screen, response) = ui.allocate_exact_size(Vec2::splat(side), Sense::hover());
    let live = t.live.filter(|live| t.on && live.input > t.low);
    let name = t.label.to_string();
    response.widget_info(|| {
        let mut info = WidgetInfo::labeled(Role::Image, true, name.clone());
        info.current_text_value = Some(match live {
            Some(live) => format!(
                "уровень {}, тише на {}",
                level_text(live.input),
                plain_db(live.squeeze as f32)
            ),
            None => "звук не идёт".to_string(),
        });
        info
    });
    let response = response.on_hover_text(t.hint);
    if !ui.is_rect_visible(screen) {
        return response;
    }
    let painter = ui.painter_at(screen);
    graph::screen(&painter, screen);
    let plot = LevelPlot::inside(screen, t.low, LEVEL_HIGH_DB);
    plot.grid(&painter, screen);
    let font = small();
    painter.text(
        plot.area.right_bottom() + vec2(-4.0, -3.0),
        Align2::RIGHT_BOTTOM,
        "вход, дБ",
        font.clone(),
        theme::text_faint(),
    );
    painter.text(
        plot.area.left_top() + vec2(4.0, 3.0),
        Align2::LEFT_TOP,
        "выход",
        font.clone(),
        theme::text_faint(),
    );
    let inside = painter.with_clip_rect(plot.area.intersect(painter.clip_rect()));
    let curve = plot.curve(t.law);
    let color = if t.on {
        theme::accent()
    } else {
        theme::text_faint()
    };
    if t.on {
        graph::fill(&inside, &curve, plot.area.bottom(), color, 0.3, 0.04);
    }
    let dashes = Stroke::new(1.0, theme::text_dim().gamma_multiply(0.8));
    // порог: пунктир во всю высоту и подпись у его верха
    let threshold = t.threshold.filter(|db| plot.area.x_range().contains(plot.x(*db)));
    if let Some(db) = threshold {
        let x = plot.x(db);
        inside.extend(Shape::dashed_line(
            &[pos2(x, plot.area.top()), pos2(x, plot.area.bottom())],
            dashes,
            3.0,
            3.0,
        ));
        let left = x > plot.area.center().x;
        inside.text(
            pos2(x + if left { -4.0 } else { 4.0 }, plot.area.top() + 16.0),
            if left { Align2::RIGHT_TOP } else { Align2::LEFT_TOP },
            "порог",
            font.clone(),
            theme::text_dim(),
        );
    }
    // потолок: пунктир во всю ширину и подпись у левого края
    if let Some(db) = t.ceiling.filter(|db| plot.area.y_range().contains(plot.y(*db))) {
        let y = plot.y(db);
        inside.extend(Shape::dashed_line(
            &[pos2(plot.area.left(), y), pos2(plot.area.right(), y)],
            dashes,
            3.0,
            3.0,
        ));
        inside.text(
            pos2(plot.area.left() + 44.0, y + 3.0),
            Align2::LEFT_TOP,
            "потолок",
            font,
            theme::text_dim(),
        );
    }
    inside.add(Shape::line(curve, Stroke::new(2.0, color)));
    if let Some(db) = threshold {
        inside.circle(
            plot.at(db, (t.law)(db)),
            3.5,
            theme::screen(),
            Stroke::new(1.5, color),
        );
    }
    let Some(live) = live else {
        return response;
    };
    // уровень сейчас: точка там, где звук на выходе; над ней — сколько эффект отнял
    let input = live.input.min(LEVEL_HIGH_DB);
    let at = plot.at(input, live.straight - live.squeeze);
    let squeezing = live.squeeze > 0.2;
    if squeezing {
        inside.line_segment(
            [plot.at(input, live.straight), at],
            Stroke::new(3.0, theme::warning()),
        );
    }
    graph::ball(
        &inside,
        at,
        if squeezing {
            theme::warning()
        } else {
            theme::text()
        },
    );
    response
}

/// Метр ослабления рядом с графиком: столбик сверху вниз и число под ним.
pub struct Squeeze<'a> {
    /// Имя метра для экранного диктора: «Компрессор: сжатие».
    pub label: &'a str,
    /// Подпись над столбиком: «сжатие».
    pub title: &'a str,
    pub hint: &'a str,
    /// На сколько эффект сейчас убавляет, дБ: ноль или больше.
    pub db: f32,
    /// Низ шкалы, дБ.
    pub most: f32,
}

pub fn squeeze(ui: &mut Ui, height: f32, s: &Squeeze) {
    let (screen, response) = ui.allocate_exact_size(vec2(METER_W, height), Sense::hover());
    let (label, db) = (s.label.to_string(), s.db);
    response.widget_info(|| {
        let mut info = WidgetInfo::labeled(Role::Meter, true, label.clone());
        info.value = Some(f64::from(db));
        info.current_text_value = Some(plain_db(db));
        info
    });
    response.on_hover_text(s.hint);
    if !ui.is_rect_visible(screen) {
        return;
    }
    let painter = ui.painter_at(screen);
    graph::screen(&painter, screen);
    painter.text(
        pos2(screen.center().x, screen.top() + 5.0),
        Align2::CENTER_TOP,
        s.title,
        small(),
        theme::text_faint(),
    );
    let bar = Rect::from_min_max(
        pos2(screen.left() + 11.0, screen.top() + 22.0),
        pos2(screen.right() - 6.0, screen.bottom() - 28.0),
    );
    graph::reduction(&painter, bar, s.db, s.most);
    let squeezing = s.db >= 0.5;
    painter.text(
        pos2(screen.center().x, screen.bottom() - 6.0),
        Align2::CENTER_BOTTOM,
        if squeezing {
            format!("−{:.0} дБ", s.db)
        } else {
            "0 дБ".into()
        },
        theme::strong(11.5),
        if squeezing {
            theme::warning()
        } else {
            theme::text_faint()
        },
    );
}

/// Метр уровня с порогом рядом с экраном де-эссера: столбик снизу вверх, то, что выше порога, —
/// жёлтым.
pub struct Listen<'a> {
    pub label: &'a str,
    pub title: &'a str,
    pub hint: &'a str,
    /// Уровень сейчас, дБFS. `None` — звук не идёт.
    pub level: Option<f32>,
    /// Порог, дБFS: риска на шкале.
    pub threshold: f32,
}

pub fn listen(ui: &mut Ui, height: f32, l: &Listen) {
    let (screen, response) = ui.allocate_exact_size(vec2(METER_W, height), Sense::hover());
    let (label, level) = (l.label.to_string(), l.level);
    response.widget_info(|| {
        let mut info = WidgetInfo::labeled(Role::Meter, true, label.clone());
        info.value = level.map(f64::from);
        info.current_text_value = Some(match level {
            Some(db) => level_text(f64::from(db)),
            None => "звук не идёт".to_string(),
        });
        info
    });
    response.on_hover_text(l.hint);
    if !ui.is_rect_visible(screen) {
        return;
    }
    let painter = ui.painter_at(screen);
    graph::screen(&painter, screen);
    painter.text(
        pos2(screen.center().x, screen.top() + 5.0),
        Align2::CENTER_TOP,
        l.title,
        small(),
        theme::text_faint(),
    );
    let bar = Rect::from_min_max(
        pos2(screen.left() + 11.0, screen.top() + 22.0),
        pos2(screen.left() + 21.0, screen.bottom() - 28.0),
    );
    painter.rect_filled(bar, 3.0, theme::screen_grid());
    let y_of = |db: f32| {
        let share = ((db - LISTEN_LOW_DB) / -LISTEN_LOW_DB).clamp(0.0, 1.0);
        bar.bottom() - share * bar.height()
    };
    let threshold_y = y_of(l.threshold);
    let level = l.level.filter(|db| *db > LISTEN_LOW_DB);
    if let Some(db) = level {
        let top = y_of(db);
        // до порога столбик спокойный, выше порога — жёлтый: это де-эссер и убавляет
        let calm = Rect::from_min_max(pos2(bar.left(), top.max(threshold_y)), bar.max);
        painter.rect_filled(calm, 3.0, theme::text_dim());
        if top < threshold_y {
            let loud = Rect::from_min_max(pos2(bar.left(), top), pos2(bar.right(), threshold_y));
            painter.rect_filled(loud, 3.0, theme::warning());
        }
    }
    // шкала: 0, −20, −40, −60
    let font = small();
    for mark in [0.0f32, -20.0, -40.0, -60.0] {
        let y = y_of(mark);
        painter.hline(
            bar.right() + 2.0..=bar.right() + 5.0,
            y,
            Stroke::new(1.0, theme::text_faint()),
        );
        let align = if mark == 0.0 {
            Align2::LEFT_TOP
        } else if mark <= LISTEN_LOW_DB {
            Align2::LEFT_BOTTOM
        } else {
            Align2::LEFT_CENTER
        };
        painter.text(
            pos2(bar.right() + 7.0, y),
            align,
            graph::signed(f64::from(mark)),
            font.clone(),
            theme::text_faint(),
        );
    }
    // порог: риска через весь столбик
    painter.hline(
        bar.left() - 4.0..=bar.right() + 4.0,
        threshold_y,
        Stroke::new(2.0, theme::text()),
    );
    let over = level.is_some_and(|db| db > l.threshold);
    painter.text(
        pos2(screen.center().x, screen.bottom() - 6.0),
        Align2::CENTER_BOTTOM,
        match level {
            Some(db) => format!("−{:.0} дБ", -db.min(0.0)),
            None => "—".to_string(),
        },
        theme::strong(11.5),
        if over {
            theme::warning()
        } else {
            theme::text_faint()
        },
    );
}

/// Огонёк с подписью: состояние эффекта одной строкой.
pub fn lamp(ui: &mut Ui, on: bool, color: Color32, text: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (rect, _) = ui.allocate_exact_size(vec2(14.0, 18.0), Sense::hover());
        graph::led(ui.painter(), rect.center(), on, color);
        let ink = if on { theme::text() } else { theme::text_dim() };
        ui.label(egui::RichText::new(text).color(ink));
    });
}

// ---------------------------------------------------------------- де-эссер

/// Экран де-эссера: что на нём нарисовано.
pub struct Esses<'a> {
    pub on: bool,
    /// Частота де-эссера, Гц.
    pub freq: f64,
    /// С какой частоты он слушает звук, Гц.
    pub listen_hz: f64,
    /// Глубина, дБ: сильнее полоса не убавляется.
    pub range_db: f64,
    /// Самая большая глубина: низ шкалы экрана, дБ.
    pub span_db: f64,
    /// Что де-эссер делает с частотой (второе число, Гц), когда убавил свою полосу на первое
    /// число децибел (ноль или больше): усиление, дБ.
    pub response: &'a dyn Fn(f64, f64) -> f64,
    /// На сколько он убавляет сейчас, дБ: ноль или больше.
    pub now_db: f64,
    /// Ручку на экране держат.
    pub held: bool,
}

/// Поле экрана де-эссера: нуль у верха экрана, вниз — ослабление до `span_db`.
pub fn esses_plot(screen: Rect, low: f64, high: f64, span_db: f64) -> FreqPlot {
    let zero = screen.top() + 24.0;
    let half = screen.bottom() - 20.0 - zero;
    FreqPlot {
        area: Rect::from_min_max(
            pos2(screen.left() + 14.0, zero - half),
            pos2(screen.right() - 14.0, zero + half),
        ),
        low,
        high,
        span: span_db,
    }
}

/// Где на экране де-эссера стоит его ручка: на его частоте, на глубине.
pub fn esses_handle(plot: &FreqPlot, freq: f64, range_db: f64) -> Pos2 {
    pos2(plot.x(freq), plot.y(-range_db))
}

/// Нарисовать экран де-эссера на месте `screen`; `response` — жест над экраном.
pub fn esses(ui: &Ui, screen: Rect, response: &Response, plot: &FreqPlot, e: &Esses) {
    if !ui.is_rect_visible(screen) {
        return;
    }
    let painter = ui.painter_at(screen);
    graph::screen(&painter, screen);
    let font = small();
    // где де-эссер слушает: лёгкая подсветка от его частоты слуха до правого края
    let listen_x = plot.x(e.listen_hz);
    if e.on {
        let zone = Rect::from_min_max(pos2(listen_x, screen.top()), screen.max);
        painter.rect_filled(zone, 0.0, theme::accent().gamma_multiply(0.07));
    }
    plot.freq_grid(&painter, screen);
    // уровни: нуль и вниз через 6 дБ
    let line = Stroke::new(1.0, theme::screen_grid());
    let mut db = 0.0;
    while db <= e.span_db + 0.01 {
        let y = plot.y(-db);
        if db == 0.0 {
            painter.hline(
                screen.x_range(),
                y,
                Stroke::new(1.0, theme::text_faint().gamma_multiply(0.55)),
            );
        } else {
            painter.hline(screen.x_range(), y, line);
        }
        if (db / 12.0).fract().abs() < 0.01 {
            painter.text(
                pos2(screen.left() + 5.0, y - 1.0),
                Align2::LEFT_BOTTOM,
                graph::signed(-db),
                font.clone(),
                theme::text_faint(),
            );
        }
        db += 6.0;
    }
    if e.on {
        // подпись у начала подсветки, а если справа ей тесно — у правого края экрана
        let words = painter.layout_no_wrap(
            "слушает отсюда и выше".to_string(),
            font.clone(),
            theme::text_faint(),
        );
        let left = (listen_x + 5.0).min(screen.right() - 6.0 - words.size().x);
        painter.galley(pos2(left, screen.top() + 5.0), words, theme::text_faint());
    }
    let freqs = plot.freqs();
    let zero = plot.y(0.0);
    // пунктир: глубже этого полоса не убавляется
    let deepest = plot.points(&freqs, |k| (e.response)(e.range_db, freqs[k]));
    let ink = if e.on {
        theme::text_dim()
    } else {
        theme::text_faint()
    };
    painter.extend(Shape::dashed_line(&deepest, Stroke::new(1.2, ink), 4.0, 3.0));
    // что убавляется сейчас
    let now = e.now_db.clamp(0.0, e.range_db);
    if e.on && now > 0.2 {
        let points = plot.points(&freqs, |k| (e.response)(now, freqs[k]));
        graph::fill(&painter, &points, zero, theme::warning(), 0.45, 0.12);
        painter.add(Shape::line(points, Stroke::new(2.0, theme::warning())));
    } else {
        painter.hline(
            plot.area.x_range(),
            zero,
            Stroke::new(2.0, if e.on { theme::text() } else { theme::text_faint() }),
        );
    }
    let handle = esses_handle(plot, e.freq, e.range_db);
    let hot = e.held
        || response
            .hover_pos()
            .is_some_and(|pos| pos.distance(handle) <= graph::HANDLE_GRAB);
    graph::handle(
        &painter,
        &Handle {
            center: handle,
            color: theme::accent(),
            mark: Mark::Text("S"),
            selected: e.held,
            hot,
            active: e.on,
        },
    );
}

// ---------------------------------------------------------------- шумоподавление

/// Экран шумоподавления: отпечаток шума и что с ним делают ручки.
pub struct Print<'a> {
    /// Мощность полос спектра отпечатка, дБ.
    pub bins: &'a [f32],
    /// Частота дискретизации, на которой отпечаток снят.
    pub rate: u32,
    /// Порог: на сколько линия шума выше отпечатка, дБ.
    pub threshold_db: f32,
    /// Глубина: насколько тише становится шум, дБ.
    pub reduction_db: f32,
    pub on: bool,
}

/// Сколько децибел по высоте помещается на экране шумоподавления.
const PRINT_SPAN_DB: f32 = 90.0;

pub fn print(ui: &mut Ui, size: Vec2, p: &Print) -> Response {
    let (screen, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Image, true, "Отпечаток шума"));
    let response = response.on_hover_text(
        "Красная линия — отпечаток шума: сколько его на каждой частоте. Пунктир — порог: всё, что \
         тише него, считается шумом. Зелёная линия — что останется от шума после вычитания.",
    );
    let n = p.bins.len();
    if n < 2 || !ui.is_rect_visible(screen) {
        return response;
    }
    let painter = ui.painter_at(screen);
    graph::screen(&painter, screen);
    let plot = FreqPlot::inside(screen, 20.0, 20_000.0, 1.0);
    plot.freq_grid(&painter, screen);
    let bin_hz = p.rate as f32 / (2 * (n - 1)) as f32;
    // полосы, которые выше частоты графика или ниже 20 Гц, не видны; по точке на пиксель
    let mut seen: Vec<(f32, f32)> = Vec::new();
    let mut last_x = f32::NEG_INFINITY;
    for (bin, db) in p.bins.iter().enumerate().skip(1) {
        let hz = bin as f32 * bin_hz;
        if !(20.0..=20_000.0).contains(&hz) {
            continue;
        }
        let x = plot.x(f64::from(hz));
        if x - last_x < 1.0 {
            continue;
        }
        last_x = x;
        seen.push((x, *db));
    }
    let loudest = seen.iter().map(|(_, db)| *db).fold(f32::NEG_INFINITY, f32::max);
    if !loudest.is_finite() {
        return response;
    }
    // шкала: сверху самая громкая полосу с порогом, вниз — 90 дБ
    let high = ((loudest + p.threshold_db.max(0.0)) / 10.0).ceil() * 10.0 + 6.0;
    let low = high - PRINT_SPAN_DB;
    let area = plot.area;
    let y_of = |db: f32| area.bottom() - ((db - low) / (high - low)).clamp(-0.2, 1.2) * area.height();
    let font = small();
    let grid = Stroke::new(1.0, theme::screen_grid());
    let mut mark = (high / 20.0).floor() * 20.0;
    while mark > low {
        let y = y_of(mark);
        painter.hline(screen.x_range(), y, grid);
        painter.text(
            pos2(screen.left() + 5.0, y - 1.0),
            Align2::LEFT_BOTTOM,
            graph::signed(f64::from(mark)),
            font.clone(),
            theme::text_faint(),
        );
        mark -= 20.0;
    }
    let line = |shift: f32| -> Vec<Pos2> { seen.iter().map(|(x, db)| pos2(*x, y_of(db + shift))).collect() };
    let (noise, after, threshold) = (line(0.0), line(-p.reduction_db), line(p.threshold_db));
    let (red, green) = if p.on {
        (theme::error(), theme::ok())
    } else {
        (theme::text_faint(), theme::text_faint())
    };
    if p.on {
        // что уйдёт: между отпечатком и тем, что останется
        let mut mesh = egui::Mesh::default();
        let tint = red.gamma_multiply(0.14);
        for (top, bottom) in noise.iter().zip(&after) {
            mesh.colored_vertex(*top, tint);
            mesh.colored_vertex(*bottom, tint);
        }
        for k in 0..noise.len().saturating_sub(1) as u32 {
            let i = 2 * k;
            mesh.add_triangle(i, i + 1, i + 2);
            mesh.add_triangle(i + 1, i + 3, i + 2);
        }
        painter.add(Shape::mesh(mesh));
    }
    painter.add(Shape::line(after, Stroke::new(1.5, green)));
    painter.extend(Shape::dashed_line(
        &threshold,
        Stroke::new(1.0, theme::text_dim()),
        4.0,
        3.0,
    ));
    painter.add(Shape::line(noise, Stroke::new(1.5, red)));
    // подписи линий в правом верхнем углу
    let mut at = pos2(screen.right() - 10.0, screen.top() + 6.0);
    for (text, color, dashed) in [
        ("после", green, false),
        ("шум", red, false),
        ("порог", theme::text_dim(), true),
    ] {
        let galley = painter.layout_no_wrap(text.to_string(), font.clone(), theme::text_dim());
        let width = galley.size().x;
        painter.galley(pos2(at.x - width, at.y), galley, theme::text_dim());
        let y = at.y + 6.0;
        let (from, to) = (at.x - width - 20.0, at.x - width - 5.0);
        if dashed {
            painter.extend(Shape::dashed_line(
                &[pos2(from, y), pos2(to, y)],
                Stroke::new(1.0, color),
                4.0,
                3.0,
            ));
        } else {
            painter.hline(from..=to, y, Stroke::new(2.0, color));
        }
        at.x -= width + 32.0;
    }
    response
}

// ---------------------------------------------------------------- ревербератор

/// Экран ревербератора: прямой звук и как гаснет отзвук.
pub struct Tail<'a> {
    pub label: &'a str,
    pub hint: &'a str,
    pub on: bool,
    /// Время затухания, с.
    pub decay: f32,
    /// Время затухания верха, с.
    pub top_decay: f32,
    /// Предзадержка, мс.
    pub predelay_ms: f32,
    /// Доля отзвука, от 0 до 1.
    pub mix: f32,
}

/// Низ шкалы экрана ревербератора, дБ.
const TAIL_LOW_DB: f32 = -72.0;

/// Длина оси времени экрана ревербератора, с: круглое число, в которое помещается отзвук.
pub fn tail_axis(decay: f32, predelay_ms: f32) -> f32 {
    let need = (decay + predelay_ms / 1000.0) * 1.12;
    const NICE: [f32; 12] = [0.5, 0.75, 1.0, 1.5, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 12.0];
    NICE.into_iter().find(|nice| *nice >= need).unwrap_or(12.0)
}

/// Громкость по доле: «20 %» — это −14 дБ.
fn share_db(share: f32) -> f32 {
    if share > 1e-4 {
        20.0 * share.log10()
    } else {
        f32::NEG_INFINITY
    }
}

pub fn tail(ui: &mut Ui, size: Vec2, t: &Tail) -> Response {
    let (screen, response) = ui.allocate_exact_size(size, Sense::hover());
    let name = t.label.to_string();
    response.widget_info(|| WidgetInfo::labeled(Role::Image, true, name.clone()));
    let response = response.on_hover_text(t.hint);
    if !ui.is_rect_visible(screen) {
        return response;
    }
    let painter = ui.painter_at(screen);
    graph::screen(&painter, screen);
    let area = Rect::from_min_max(
        pos2(screen.left() + 30.0, screen.top() + 12.0),
        pos2(screen.right() - 12.0, screen.bottom() - 18.0),
    );
    // ось времени растягивается плавно, когда крутят время
    let axis =
        ui.ctx()
            .animate_value_with_time(response.id.with("axis"), tail_axis(t.decay, t.predelay_ms), 0.15);
    let x_of = |secs: f32| area.left() + secs / axis * area.width();
    let y_of = |db: f32| area.top() + (db / TAIL_LOW_DB).clamp(0.0, 1.0) * area.height();
    let font = small();
    let grid = Stroke::new(1.0, theme::screen_grid());
    for db in [0.0f32, -24.0, -48.0, -72.0] {
        let y = y_of(db);
        painter.hline(area.x_range(), y, grid);
        painter.text(
            pos2(area.left() - 5.0, y),
            Align2::RIGHT_CENTER,
            graph::signed(f64::from(db)),
            font.clone(),
            theme::text_faint(),
        );
    }
    // время: линии через круглый шаг, подписи под ними
    let step = [0.1f32, 0.25, 0.5, 1.0, 2.0]
        .into_iter()
        .find(|step| axis / step <= 8.0)
        .unwrap_or(2.0);
    let mut secs = 0.0f32;
    while secs <= axis + 1e-3 {
        let x = x_of(secs);
        painter.vline(x, area.y_range(), grid);
        let text = if secs == 0.0 {
            "0".to_string()
        } else {
            let text = format!("{secs:.2}");
            let text = text.trim_end_matches('0').trim_end_matches('.');
            format!("{} с", text.replace('.', ","))
        };
        painter.text(
            pos2(x, area.bottom() + 3.0),
            Align2::CENTER_TOP,
            text,
            font.clone(),
            theme::text_faint(),
        );
        secs += step;
    }
    let inside = painter.with_clip_rect(area.expand(1.0).intersect(painter.clip_rect()));
    let (ink, wet_ink) = if t.on {
        (theme::text(), theme::accent())
    } else {
        (theme::text_faint(), theme::text_faint())
    };
    let start = t.predelay_ms / 1000.0;
    let wet = share_db(t.mix);
    if wet > TAIL_LOW_DB {
        // отзвук: от своей громкости вниз на 60 дБ за время затухания; верх гаснет быстрее
        let reach = |decay: f32| {
            let down = TAIL_LOW_DB - wet;
            start + decay.max(0.01) * down / -60.0
        };
        let (from, mid_end, top_end) = (
            pos2(x_of(start), y_of(wet)),
            pos2(x_of(reach(t.decay)), area.bottom()),
            pos2(x_of(reach(t.top_decay)), area.bottom()),
        );
        if t.on {
            graph::fill(&inside, &[from, mid_end], area.bottom(), wet_ink, 0.38, 0.05);
        }
        inside.extend(Shape::dashed_line(
            &[from, top_end],
            Stroke::new(1.2, wet_ink.gamma_multiply(0.85)),
            4.0,
            3.0,
        ));
        inside.add(Shape::line(vec![from, mid_end], Stroke::new(2.0, wet_ink)));
        // подписи линий: у середины каждой, если там есть место
        let half = |end: Pos2| from + (end - from) * 0.5;
        let (mid, top) = (half(mid_end), half(top_end));
        if mid.x - top.x > 46.0 {
            inside.text(
                mid + vec2(6.0, -3.0),
                Align2::LEFT_BOTTOM,
                "отзвук",
                font.clone(),
                theme::text_dim(),
            );
            inside.text(
                top + vec2(-5.0, 4.0),
                Align2::RIGHT_TOP,
                "верх",
                font.clone(),
                theme::text_faint(),
            );
        }
    }
    // прямой звук: столбик в самом начале
    let dry = share_db(1.0 - t.mix);
    if dry > TAIL_LOW_DB {
        let bar = Rect::from_min_max(
            pos2(area.left(), y_of(dry)),
            pos2(area.left() + 4.0, area.bottom()),
        );
        inside.rect_filled(bar, 1.0, ink);
        inside.text(
            pos2(area.left() + 8.0, (y_of(dry) + 2.0).max(area.top() + 2.0)),
            Align2::LEFT_TOP,
            "прямой звук",
            font.clone(),
            theme::text_dim(),
        );
    }
    // предзадержка: скобка между прямым звуком и началом отзвука
    let gap = x_of(start) - area.left();
    if gap >= 30.0 && wet > TAIL_LOW_DB {
        let y = (y_of(wet) + 14.0).min(area.bottom() - 6.0);
        let stroke = Stroke::new(1.0, theme::text_faint());
        inside.hline(area.left() + 6.0..=x_of(start) - 2.0, y, stroke);
        inside.vline(x_of(start) - 2.0, y - 3.0..=y + 3.0, stroke);
    }
    response
}

/// Полоса отзвука: какие частоты идут в ревербератор и как долго звучат.
pub struct Span<'a> {
    pub label: &'a str,
    pub hint: &'a str,
    pub on: bool,
    /// Срез низа, Гц.
    pub low_cut: f32,
    /// Частота затухания верхов, Гц.
    pub damping: f32,
    /// Во сколько раз верх звучит короче середины: от 0 до 1.
    pub top_share: f32,
}

/// Сколько отзвука на частоте `hz`, от 0 до 1: ниже среза низа его нет, выше частоты
/// затухания он короче.
pub fn span_share(hz: f32, low_cut: f32, damping: f32, top_share: f32) -> f32 {
    // срез низа: 12 дБ на октаву, на самой частоте среза — половина
    let ratio = (hz / low_cut.max(1.0)).powi(2);
    let low = ratio / (1.0 + ratio);
    // полка затухания: переход шириной около двух октав вокруг её частоты
    let octaves = (hz / damping.max(1.0)).log2();
    let step = 1.0 / (1.0 + (-2.5 * octaves).exp());
    low * (1.0 - step * (1.0 - top_share.clamp(0.0, 1.0)))
}

pub fn span(ui: &mut Ui, size: Vec2, s: &Span) -> Response {
    let (screen, response) = ui.allocate_exact_size(size, Sense::hover());
    let name = s.label.to_string();
    response.widget_info(|| WidgetInfo::labeled(Role::Image, true, name.clone()));
    let response = response.on_hover_text(s.hint);
    if !ui.is_rect_visible(screen) {
        return response;
    }
    let painter = ui.painter_at(screen);
    graph::screen(&painter, screen);
    let plot = FreqPlot::inside(screen, 20.0, 20_000.0, 1.0);
    plot.freq_grid(&painter, screen);
    let area = Rect::from_min_max(
        pos2(plot.area.left(), screen.top() + 8.0),
        pos2(plot.area.right(), screen.bottom() - 16.0),
    );
    let color = if s.on {
        theme::accent()
    } else {
        theme::text_faint()
    };
    let points: Vec<Pos2> = plot
        .freqs()
        .into_iter()
        .map(|hz| {
            let share = span_share(hz as f32, s.low_cut, s.damping, s.top_share);
            pos2(plot.x(hz), area.bottom() - share * area.height())
        })
        .collect();
    if s.on {
        graph::fill(&painter, &points, area.bottom(), color, 0.4, 0.12);
    }
    painter.add(Shape::line(points, Stroke::new(2.0, color)));
    let font = small();
    for (hz, text, align) in [
        (s.low_cut, "срез низа", Align2::RIGHT_TOP),
        (s.damping, "верх гаснет быстрее", Align2::LEFT_TOP),
    ] {
        let x = plot.x(f64::from(hz));
        painter.extend(Shape::dashed_line(
            &[pos2(x, area.top()), pos2(x, area.bottom())],
            Stroke::new(1.0, theme::text_dim().gamma_multiply(0.8)),
            3.0,
            3.0,
        ));
        let shift = if align == Align2::RIGHT_TOP { -4.0 } else { 4.0 };
        painter.text(
            pos2(x + shift, area.top()),
            align,
            text,
            font.clone(),
            theme::text_dim(),
        );
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_axis_of_the_reverb_is_a_round_number_that_holds_the_tail() {
        assert_eq!(tail_axis(0.2, 0.0), 0.5);
        assert_eq!(tail_axis(0.7, 5.0), 1.0);
        assert_eq!(tail_axis(2.2, 25.0), 3.0);
        assert_eq!(tail_axis(1.5, 0.0), 2.0);
        assert_eq!(tail_axis(10.0, 200.0), 12.0);
        // чуть не дотянул до круглого — берётся следующее: отзвуку нужно место до конца
        assert_eq!(tail_axis(0.9, 0.0), 1.5);
    }

    #[test]
    fn the_reverb_span_has_no_bottom_and_a_shorter_top() {
        let share = |hz: f32| span_share(hz, 120.0, 5000.0, 0.3);
        assert!(share(30.0) < 0.1, "{}", share(30.0));
        assert!((share(120.0) - 0.5).abs() < 0.02, "{}", share(120.0));
        assert!(share(800.0) > 0.9, "{}", share(800.0));
        assert!((share(18_000.0) - 0.3).abs() < 0.03, "{}", share(18_000.0));
        // верх не короче — полки нет
        assert!(span_share(18_000.0, 120.0, 5000.0, 1.0) > 0.99);
    }

    #[test]
    fn levels_are_written_with_a_true_minus() {
        assert_eq!(level_text(-17.6), "−18 дБ");
        assert_eq!(level_text(-0.2), "0 дБ");
        assert_eq!(level_text(3.0), "3 дБ");
    }

    #[test]
    fn shares_and_meter_numbers_read_as_they_should() {
        assert!((share_db(0.2) + 13.98).abs() < 0.01);
        assert_eq!(share_db(1.0), 0.0);
        assert_eq!(share_db(0.0), f32::NEG_INFINITY);
        assert_eq!(plain_db(6.04), "6,0 дБ");
        assert_eq!(plain_db(0.5), "0,5 дБ");
        assert_eq!(plain_db(12.3), "12 дБ");
        assert_eq!(plain_db(0.0), "0,0 дБ");
        assert_eq!(plain_db(-0.0), "0,0 дБ");
        assert_eq!(digit(0), "1");
        assert_eq!(digit(15), "16");
        assert_eq!(digit(16), "·");
    }

    #[test]
    fn the_deesser_screen_keeps_zero_at_the_top_and_the_handle_on_the_depth() {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(480.0, 190.0));
        let plot = esses_plot(screen, 20.0, 20_000.0, 24.0);
        assert_eq!(plot.y(0.0), 24.0);
        assert_eq!(plot.y(-24.0), 170.0);
        let handle = esses_handle(&plot, 6000.0, 12.0);
        assert!((handle.y - 97.0).abs() < 1e-3, "{handle:?}");
        assert!((plot.hz(handle.x) - 6000.0).abs() < 1.0);
        assert!((plot.db(handle.y) + 12.0).abs() < 1e-3);
    }
}
