//! Графики обработки звука, как на экране цифрового пульта: экран с сеткой, кривая эквалайзера с
//! цветными полосами и ручками на ней, график «вход и выход» компрессора и гейта, метр сжатия.
//!
//! Здесь только рисунок и пересчёт «частота и уровень ↔ точка экрана». Что именно рисовать (какие
//! полосы, какая кривая) и что делать, когда ручку на графике потянули, решает окно.

use crate::theme;
use egui::{pos2, vec2, Align2, Color32, FontId, Mesh, Painter, Pos2, Rect, Shape, Stroke, StrokeKind};

/// Радиус ручки полосы на кривой эквалайзера.
pub const HANDLE_RADIUS: f32 = 10.0;
/// На каком расстоянии от центра ручки указатель её берёт.
pub const HANDLE_GRAB: f32 = 15.0;

/// Линии сетки по частоте и подписи под ними.
const FREQ_GRID: [(f64, &str); 9] = [
    (50.0, "50"),
    (100.0, "100"),
    (200.0, "200"),
    (500.0, "500"),
    (1000.0, "1к"),
    (2000.0, "2к"),
    (5000.0, "5к"),
    (10_000.0, "10к"),
    (20_000.0, "20к"),
];

fn label_font() -> FontId {
    FontId::proportional(10.0)
}

/// Экран графика: утопленная плашка с тонкой рамкой.
pub fn screen(painter: &Painter, rect: Rect) {
    painter.rect_filled(rect, theme::RADIUS, theme::screen());
    painter.rect_stroke(
        rect,
        theme::RADIUS,
        Stroke::new(1.0, theme::border()),
        StrokeKind::Inside,
    );
}

/// Число с настоящим минусом и плюсом у положительных: «+12», «0», «−6».
pub fn signed(db: f64) -> String {
    let rounded = db.round();
    if rounded > 0.0 {
        format!("+{rounded:.0}")
    } else if rounded < 0.0 {
        format!("−{:.0}", -rounded)
    } else {
        "0".into()
    }
}

/// Поле кривой эквалайзера: по ширине — частота (логарифмически), по высоте — усиление, нуль
/// посередине.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FreqPlot {
    /// Само поле: левый край — частота `low`, правый — `high`, верх — `+span` дБ, низ — `−span`.
    pub area: Rect,
    pub low: f64,
    pub high: f64,
    pub span: f64,
}

impl FreqPlot {
    /// Поле внутри экрана `screen`: у краёв остаётся место, чтобы ручка на краю хода была видна
    /// целиком, а снизу — под подписи частот.
    pub fn inside(screen: Rect, low: f64, high: f64, span: f64) -> FreqPlot {
        let top = (screen.height() * 0.07).clamp(5.0, 12.0);
        let bottom = if screen.height() < 100.0 { 13.0 } else { 18.0 };
        FreqPlot {
            area: Rect::from_min_max(
                pos2(screen.left() + 14.0, screen.top() + top),
                pos2(screen.right() - 14.0, screen.bottom() - bottom),
            ),
            low,
            high,
            span,
        }
    }

    /// Доля ширины поля, на которой стоит частота: 0 — левый край, 1 — правый.
    pub fn share(&self, hz: f64) -> f64 {
        ((hz.max(self.low) / self.low).ln() / (self.high / self.low).ln()).clamp(0.0, 1.0)
    }

    /// Частота на доле ширины поля.
    pub fn hz_at(&self, share: f64) -> f64 {
        self.low * (self.high / self.low).powf(share.clamp(0.0, 1.0))
    }

    pub fn x(&self, hz: f64) -> f32 {
        self.area.left() + self.share(hz) as f32 * self.area.width()
    }

    pub fn hz(&self, x: f32) -> f64 {
        self.hz_at(f64::from((x - self.area.left()) / self.area.width()))
    }

    /// Высота для усиления `db`; дальше края поля не уходит.
    pub fn y(&self, db: f64) -> f32 {
        let share = (db / self.span).clamp(-1.0, 1.0) as f32;
        self.area.center().y - share * self.area.height() / 2.0
    }

    pub fn db(&self, y: f32) -> f64 {
        let share = f64::from((self.area.center().y - y) / (self.area.height() / 2.0));
        share.clamp(-1.0, 1.0) * self.span
    }

    /// Частоты, по которым рисуется кривая: по одной на каждые две точки ширины.
    pub fn freqs(&self) -> Vec<f64> {
        let n = ((self.area.width() / 2.0) as usize).max(2);
        (0..n).map(|k| self.hz_at(k as f64 / (n - 1) as f64)).collect()
    }

    /// Сетка: частоты и уровни, подписи частот снизу и уровней слева.
    pub fn grid(&self, painter: &Painter, screen: Rect) {
        self.freq_grid(painter, screen);
        self.gain_grid(painter, screen);
    }

    /// Только линии частот с подписями снизу: для экранов, где по высоте не усиление (спектр
    /// шума, полоса отзвука).
    pub fn freq_grid(&self, painter: &Painter, screen: Rect) {
        let painter = painter.with_clip_rect(screen.intersect(painter.clip_rect()));
        let line = Stroke::new(1.0, theme::screen_grid());
        let font = label_font();
        for (hz, label) in FREQ_GRID {
            if hz <= self.low || hz >= self.high {
                continue;
            }
            let x = self.x(hz);
            painter.vline(x, screen.y_range(), line);
            // «20к» у самого края не подписываем: её место занято ручкой LPF
            if x < self.area.right() - 20.0 {
                painter.text(
                    pos2(x, screen.bottom() - 3.0),
                    Align2::CENTER_BOTTOM,
                    label,
                    font.clone(),
                    theme::text_faint(),
                );
            }
        }
    }

    /// Линии усиления с подписями слева; нуль выделен.
    fn gain_grid(&self, painter: &Painter, screen: Rect) {
        let painter = painter.with_clip_rect(screen.intersect(painter.clip_rect()));
        let line = Stroke::new(1.0, theme::screen_grid());
        let font = label_font();
        // линии через 6 дБ, а в низком экране — через 12
        let px_per_db = self.area.height() / (2.0 * self.span as f32);
        let step = if px_per_db * 6.0 >= 11.0 { 6.0 } else { 12.0 };
        let mut db = -(self.span / step).floor() * step;
        while db <= self.span + 0.01 {
            let y = self.y(db);
            if db.abs() < 0.01 {
                painter.hline(
                    screen.x_range(),
                    y,
                    Stroke::new(1.0, theme::text_faint().gamma_multiply(0.55)),
                );
            } else {
                painter.hline(screen.x_range(), y, line);
            }
            let labelled = (db / 12.0).fract().abs() < 0.01 && px_per_db * 12.0 >= 22.0;
            if labelled && y - 11.0 > screen.top() {
                painter.text(
                    pos2(screen.left() + 5.0, y - 1.0),
                    Align2::LEFT_BOTTOM,
                    signed(db),
                    font.clone(),
                    theme::text_faint(),
                );
            }
            db += step;
        }
    }

    /// Точки кривой по её уровням в частотах [`FreqPlot::freqs`].
    pub fn points(&self, freqs: &[f64], db: impl Fn(usize) -> f64) -> Vec<Pos2> {
        freqs
            .iter()
            .enumerate()
            .map(|(k, hz)| pos2(self.x(*hz), self.y_free(db(k))))
            .collect()
    }

    /// Высота для усиления `db` без упора в край поля: кривая фильтра уходит под экран, а не
    /// ложится на его край.
    fn y_free(&self, db: f64) -> f32 {
        let share = (db / self.span).clamp(-4.0, 4.0) as f32;
        self.area.center().y - share * self.area.height() / 2.0
    }
}

/// Заливка между кривой `top` и уровнем `base_y`: у кривой плотнее (`near`, доля цвета), к
/// уровню — прозрачнее (`far`).
pub fn fill(painter: &Painter, top: &[Pos2], base_y: f32, color: Color32, near: f32, far: f32) {
    if top.len() < 2 {
        return;
    }
    let mut mesh = Mesh::default();
    mesh.reserve_vertices(top.len() * 2);
    mesh.reserve_triangles((top.len() - 1) * 2);
    let (near, far) = (color.gamma_multiply(near), color.gamma_multiply(far));
    for p in top {
        mesh.colored_vertex(*p, near);
        mesh.colored_vertex(pos2(p.x, base_y), far);
    }
    for k in 0..top.len() as u32 - 1 {
        let i = 2 * k;
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i + 1, i + 3, i + 2);
    }
    painter.add(Shape::mesh(mesh));
}

/// Что нарисовано на ручке полосы.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mark<'a> {
    /// Номер полосы.
    Text(&'a str),
    /// Значок фильтра верхних частот: срезает низ.
    HighPass,
    /// Значок фильтра нижних частот: срезает верх.
    LowPass,
}

/// Ручка полосы на кривой.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Handle<'a> {
    pub center: Pos2,
    pub color: Color32,
    pub mark: Mark<'a>,
    /// Выбрана: вокруг ручки кольцо.
    pub selected: bool,
    /// Под указателем или в руке: ручка чуть крупнее.
    pub hot: bool,
    /// Полоса работает. Нет (фильтр выключен, эквалайзер в обходе) — ручка пустая, одним контуром.
    pub active: bool,
}

/// Нарисовать ручку полосы.
pub fn handle(painter: &Painter, handle: &Handle) {
    let radius = HANDLE_RADIUS + if handle.hot { 1.0 } else { 0.0 };
    let at = handle.center;
    // кольцо цвета экрана отделяет ручку от кривой и от соседней ручки
    painter.circle_filled(at, radius + 2.0, theme::screen());
    let ink = if handle.active {
        painter.circle_filled(at, radius, handle.color);
        theme::on_band()
    } else {
        painter.circle(
            at,
            radius - 0.75,
            theme::screen(),
            Stroke::new(1.5, handle.color.gamma_multiply(0.8)),
        );
        handle.color
    };
    if handle.selected {
        painter.circle_stroke(at, radius + 3.0, Stroke::new(1.5, theme::text()));
    }
    match handle.mark {
        Mark::Text(text) => {
            painter.text(
                at + vec2(0.0, -0.5),
                Align2::CENTER_CENTER,
                text,
                theme::strong(12.0),
                ink,
            );
        }
        Mark::HighPass | Mark::LowPass => {
            // излом АЧХ фильтра: склон и полка
            let flip = if handle.mark == Mark::LowPass { -1.0 } else { 1.0 };
            let points = vec![
                at + vec2(-5.0 * flip, 4.0),
                at + vec2(-1.5 * flip, -2.5),
                at + vec2(5.0 * flip, -2.5),
            ];
            painter.add(Shape::line(points, Stroke::new(1.6, ink)));
        }
    }
}

/// Подпись у ручки, которую держат или на которую навели: «1.25 кГц · +4.5 дБ · Q 1.41». Встаёт
/// над ручкой, а у верхнего края экрана — под ней; за экран `within` не выходит.
pub fn bubble(painter: &Painter, anchor: Pos2, text: &str, within: Rect) {
    let galley = painter.layout_no_wrap(text.to_string(), theme::strong(11.5), theme::text());
    let size = galley.size() + vec2(14.0, 8.0);
    let gap = HANDLE_RADIUS + 8.0;
    let mut top = anchor.y - gap - size.y;
    if top < within.top() + 3.0 {
        top = anchor.y + gap;
    }
    let most = (within.right() - 3.0 - size.x).max(within.left() + 3.0);
    let left = (anchor.x - size.x / 2.0).clamp(within.left() + 3.0, most);
    let rect = Rect::from_min_size(pos2(left, top), size);
    painter.rect_filled(rect, 7.0, theme::tile());
    painter.rect_stroke(rect, 7.0, Stroke::new(1.0, theme::border()), StrokeKind::Inside);
    painter.galley(rect.min + vec2(7.0, 4.0), galley, theme::text());
}

/// Поле графика «вход и выход» компрессора или гейта: по ширине — уровень на входе, по высоте —
/// на выходе, оба в дБFS.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LevelPlot {
    pub area: Rect,
    /// Левый и нижний край поля, дБ.
    pub low: f64,
    /// Правый и верхний край поля, дБ.
    pub high: f64,
}

impl LevelPlot {
    /// Поле внутри экрана `screen`: слева и снизу — место под подписи уровней.
    pub fn inside(screen: Rect, low: f64, high: f64) -> LevelPlot {
        LevelPlot {
            area: Rect::from_min_max(
                pos2(screen.left() + 26.0, screen.top() + 8.0),
                pos2(screen.right() - 8.0, screen.bottom() - 18.0),
            ),
            low,
            high,
        }
    }

    fn share(&self, db: f64) -> f32 {
        ((db - self.low) / (self.high - self.low)) as f32
    }

    /// Место уровня на входе.
    pub fn x(&self, db: f64) -> f32 {
        self.area.left() + self.share(db) * self.area.width()
    }

    /// Место уровня на выходе.
    pub fn y(&self, db: f64) -> f32 {
        self.area.bottom() - self.share(db) * self.area.height()
    }

    /// Уровень на входе в точке `x`.
    pub fn db_at_x(&self, x: f32) -> f64 {
        let share = f64::from((x - self.area.left()) / self.area.width());
        self.low + share.clamp(0.0, 1.0) * (self.high - self.low)
    }

    /// Уровень на выходе в точке `y`.
    pub fn db_at_y(&self, y: f32) -> f64 {
        let share = f64::from((self.area.bottom() - y) / self.area.height());
        self.low + share.clamp(0.0, 1.0) * (self.high - self.low)
    }

    /// Точка «на входе `input`, на выходе `output`».
    pub fn at(&self, input: f64, output: f64) -> Pos2 {
        pos2(self.x(input), self.y(output))
    }

    /// Сетка через 12 дБ, подписи уровней, пунктир «выход равен входу». Нуль (полная шкала)
    /// выделен: правее и выше него — перегруз.
    pub fn grid(&self, painter: &Painter, screen: Rect) {
        let painter = painter.with_clip_rect(screen.intersect(painter.clip_rect()));
        let area = self.area;
        let line = Stroke::new(1.0, theme::screen_grid());
        let font = label_font();
        // подписи — через 12 дБ, а в маленьком поле — через 24
        let sparse = area.width() / (self.high - self.low) as f32 * 12.0 < 24.0;
        let mut db = (self.low / 12.0).ceil() * 12.0;
        while db <= self.high + 0.01 {
            let stroke = if db.abs() < 0.01 {
                Stroke::new(1.0, theme::text_faint().gamma_multiply(0.55))
            } else {
                line
            };
            let (x, y) = (self.x(db), self.y(db));
            painter.vline(x, area.y_range(), stroke);
            painter.hline(area.x_range(), y, stroke);
            let labelled = !sparse || (db / 24.0).fract().abs() < 0.01;
            if labelled && db > self.low + 1.0 {
                painter.text(
                    pos2(x, area.bottom() + 3.0),
                    Align2::CENTER_TOP,
                    signed(db),
                    font.clone(),
                    theme::text_faint(),
                );
                painter.text(
                    pos2(area.left() - 4.0, y),
                    Align2::RIGHT_CENTER,
                    signed(db),
                    font.clone(),
                    theme::text_faint(),
                );
            }
            db += 12.0;
        }
        painter.rect_stroke(area, 0.0, line, StrokeKind::Inside);
        painter.extend(Shape::dashed_line(
            &[self.at(self.low, self.low), self.at(self.high, self.high)],
            Stroke::new(1.0, theme::text_faint().gamma_multiply(0.7)),
            4.0,
            4.0,
        ));
    }

    /// Точки кривой «выход от входа»: `law` даёт уровень на выходе по уровню на входе.
    pub fn curve(&self, law: impl Fn(f64) -> f64) -> Vec<Pos2> {
        let n = (self.area.width() as usize).max(2);
        (0..n)
            .map(|k| {
                let input = self.low + (self.high - self.low) * k as f64 / (n - 1) as f64;
                self.at(input, law(input))
            })
            .collect()
    }
}

/// Точка «уровень сейчас» на кривой графика «вход и выход».
pub fn ball(painter: &Painter, at: Pos2, color: Color32) {
    painter.circle_filled(at, 7.0, theme::screen());
    painter.circle_filled(at, 5.0, color);
}

/// Метр сжатия: столбик растёт сверху вниз, чем сильнее сжимает компрессор. `db` — сжатие
/// сейчас (≥ 0), `most` — низ шкалы.
pub fn reduction(painter: &Painter, rect: Rect, db: f32, most: f32) {
    let bar = Rect::from_min_max(
        pos2(rect.left(), rect.top()),
        pos2(rect.left() + 10.0, rect.bottom()),
    );
    painter.rect_filled(bar, 3.0, theme::screen_grid());
    let share = (db / most).clamp(0.0, 1.0);
    if share > 0.0 {
        let fill = Rect::from_min_max(bar.min, pos2(bar.right(), bar.top() + share * bar.height()));
        painter.rect_filled(fill, 3.0, theme::warning());
    }
    let font = label_font();
    // деления через 5 дБ, а в низком метре — через 10: крайние числа сдвинуты внутрь
    let step = if bar.height() * 5.0 / most < 17.0 {
        10.0
    } else {
        5.0
    };
    let mut mark = 0.0;
    while mark <= most + 0.01 {
        let y = bar.top() + mark / most * bar.height();
        painter.hline(
            bar.right() + 2.0..=bar.right() + 5.0,
            y,
            Stroke::new(1.0, theme::text_faint()),
        );
        let align = if mark == 0.0 {
            Align2::LEFT_TOP
        } else if mark >= most {
            Align2::LEFT_BOTTOM
        } else {
            Align2::LEFT_CENTER
        };
        painter.text(
            pos2(bar.right() + 8.0, y),
            align,
            format!("{mark:.0}"),
            font.clone(),
            theme::text_faint(),
        );
        mark += step;
    }
}

/// Огонёк состояния: горит цветом `color` или погашен.
pub fn led(painter: &Painter, center: Pos2, on: bool, color: Color32) {
    if on {
        painter.circle_filled(center, 5.5, color.gamma_multiply(0.25));
        painter.circle_filled(center, 3.5, color);
    } else {
        painter.circle(center, 3.5, theme::well(), Stroke::new(1.0, theme::knob_edge()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plot() -> FreqPlot {
        FreqPlot {
            area: Rect::from_min_max(pos2(100.0, 50.0), pos2(500.0, 250.0)),
            low: 20.0,
            high: 22_050.0,
            span: 20.0,
        }
    }

    #[test]
    fn frequency_runs_along_the_width_by_octaves() {
        let plot = plot();
        assert_eq!(plot.x(20.0), 100.0);
        assert!((plot.x(22_050.0) - 500.0).abs() < 1e-3);
        assert_eq!(plot.x(5.0), 100.0, "ниже края — на краю");
        // октава занимает одну и ту же ширину где угодно
        let octave = plot.x(200.0) - plot.x(100.0);
        assert!((plot.x(8000.0) - plot.x(4000.0) - octave).abs() < 1e-3);
        for hz in [20.0, 80.0, 1000.0, 12_500.0, 22_050.0] {
            assert!((plot.hz(plot.x(hz)) - hz).abs() / hz < 1e-4, "{hz}");
        }
        assert!((plot.hz_at(0.5) - (20.0f64 * 22_050.0).sqrt()).abs() < 1e-6);
    }

    #[test]
    fn gain_runs_along_the_height_with_zero_in_the_middle() {
        let plot = plot();
        assert_eq!(plot.y(0.0), 150.0);
        assert_eq!(plot.y(20.0), 50.0);
        assert_eq!(plot.y(-20.0), 250.0);
        assert_eq!(plot.y(60.0), 50.0, "выше поля — на краю");
        assert!((plot.db(plot.y(-7.5)) + 7.5).abs() < 1e-4);
        assert_eq!(plot.db(0.0), 20.0);
        assert!(plot.freqs().len() == 200 && plot.freqs()[0] == 20.0);
    }

    #[test]
    fn the_curve_of_a_filter_leaves_the_field_instead_of_lying_on_its_edge() {
        let plot = plot();
        let points = plot.points(&[20.0, 22_050.0], |k| if k == 0 { -60.0 } else { 3.0 });
        assert!(points[0].y > plot.area.bottom() + 100.0, "{points:?}");
        assert!((points[1].y - plot.y(3.0)).abs() < 1e-3);
    }

    #[test]
    fn levels_in_and_out_share_one_scale() {
        let plot = LevelPlot {
            area: Rect::from_min_max(pos2(0.0, 0.0), pos2(66.0, 66.0)),
            low: -60.0,
            high: 6.0,
        };
        assert_eq!(plot.at(-60.0, -60.0), pos2(0.0, 66.0));
        assert_eq!(plot.at(6.0, 6.0), pos2(66.0, 0.0));
        assert!((plot.x(0.0) - 60.0).abs() < 1e-4);
        assert!((plot.db_at_x(30.0) + 30.0).abs() < 1e-4);
        assert!((plot.db_at_y(30.0) + 24.0).abs() < 1e-4);
        let line = plot.curve(|input| input);
        assert_eq!(line.len(), 66);
        assert!(line.iter().all(|p| (p.x + p.y - 66.0).abs() < 1e-3));
    }

    #[test]
    fn numbers_on_the_grid_carry_their_sign() {
        assert_eq!(signed(12.0), "+12");
        assert_eq!(signed(0.0), "0");
        assert_eq!(signed(-0.2), "0");
        assert_eq!(signed(-48.0), "−48");
    }
}
