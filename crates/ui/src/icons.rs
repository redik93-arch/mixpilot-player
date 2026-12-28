//! Значки кнопок, нарисованные линиями: панель инструментов в углу над дорожками, транспорт,
//! масштаб у полосы прокрутки. Шрифт со значками редактору не нужен, а картинки чужих программ
//! брать нельзя: каждый значок здесь свой, начерчен на сетке 16 × 16 и растягивается на любой
//! размер кнопки.

use egui::{pos2, Color32, Painter, Pos2, Rect, Shape, Stroke};
use std::f32::consts::{FRAC_PI_2, PI};

/// Что нарисовано на кнопке.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Home,
    New,
    Open,
    Save,
    ProjectSettings,
    Undo,
    Redo,
    Import,
    Export,
    Snap,
    Crossfade,
    Split,
    Delete,
    DeleteTime,
    Marker,
    Region,
    Envelope,
    ToStart,
    Stop,
    Play,
    Pause,
    Record,
    Repeat,
    ToEnd,
    ZoomIn,
    ZoomOut,
    ZoomFit,
    TracksTaller,
    TracksLower,
    TracksFit,
    Delay,
}

/// Перо: переводит точки сетки 16 × 16 в точки экрана внутри `rect`.
struct Pen<'a> {
    painter: &'a Painter,
    rect: Rect,
    k: f32,
    color: Color32,
}

impl Pen<'_> {
    fn at(&self, x: f32, y: f32) -> Pos2 {
        pos2(self.rect.left() + x * self.k, self.rect.top() + y * self.k)
    }

    fn stroke(&self) -> Stroke {
        Stroke::new(1.4 * self.k, self.color)
    }

    /// Ломаная по точкам.
    fn line(&self, points: &[(f32, f32)]) {
        let points: Vec<Pos2> = points.iter().map(|&(x, y)| self.at(x, y)).collect();
        self.painter.add(Shape::line(points, self.stroke()));
    }

    /// Замкнутый контур.
    fn outline(&self, points: &[(f32, f32)]) {
        let points: Vec<Pos2> = points.iter().map(|&(x, y)| self.at(x, y)).collect();
        self.painter.add(Shape::closed_line(points, self.stroke()));
    }

    /// Залитый выпуклый многоугольник.
    fn fill(&self, points: &[(f32, f32)]) {
        let points: Vec<Pos2> = points.iter().map(|&(x, y)| self.at(x, y)).collect();
        self.painter
            .add(Shape::convex_polygon(points, self.color, Stroke::NONE));
    }

    /// Залитый прямоугольник: левый верхний угол, ширина, высота.
    fn block(&self, x: f32, y: f32, w: f32, h: f32) {
        self.painter.rect_filled(
            Rect::from_min_max(self.at(x, y), self.at(x + w, y + h)),
            0.5 * self.k,
            self.color,
        );
    }

    fn circle(&self, x: f32, y: f32, r: f32) {
        self.painter
            .circle_stroke(self.at(x, y), r * self.k, self.stroke());
    }

    /// Залитый круг.
    fn disc(&self, x: f32, y: f32, r: f32) {
        self.painter.circle_filled(self.at(x, y), r * self.k, self.color);
    }

    /// Точки дуги с центром `(x, y)` и радиусом `r` от угла `from` до угла `to` (радианы, ноль
    /// справа, плюс — по часовой стрелке, как на экране).
    fn arc(&self, x: f32, y: f32, r: f32, from: f32, to: f32) -> Vec<(f32, f32)> {
        let steps = 20;
        (0..=steps)
            .map(|k| {
                let angle = from + (to - from) * k as f32 / steps as f32;
                (x + r * angle.cos(), y + r * angle.sin())
            })
            .collect()
    }

    /// Пунктир по вертикали: черточки `on`, промежутки `off`.
    fn dashed_down(&self, x: f32, from: f32, to: f32, on: f32, off: f32) {
        let mut y = from;
        while y < to {
            self.line(&[(x, y), (x, (y + on).min(to))]);
            y += on + off;
        }
    }
}

/// Нарисовать значок `icon` цветом `color` в квадрате `rect`.
pub fn paint(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let pen = Pen {
        painter,
        rect,
        k: rect.width().min(rect.height()) / 16.0,
        color,
    };
    match icon {
        Icon::Home => {
            // домик: крыша со свесами, стены, дверь
            pen.line(&[(1.5, 8.0), (8.0, 2.0), (14.5, 8.0)]);
            pen.line(&[(3.5, 6.5), (3.5, 13.5), (12.5, 13.5), (12.5, 6.5)]);
            pen.line(&[(6.5, 13.5), (6.5, 9.5), (9.5, 9.5), (9.5, 13.5)]);
        }
        Icon::New => {
            // лист с загнутым углом и плюсом
            pen.outline(&[(4.0, 1.5), (9.0, 1.5), (12.0, 4.5), (12.0, 14.5), (4.0, 14.5)]);
            pen.line(&[(9.0, 1.5), (9.0, 4.5), (12.0, 4.5)]);
            pen.line(&[(8.0, 7.5), (8.0, 11.5)]);
            pen.line(&[(6.0, 9.5), (10.0, 9.5)]);
        }
        Icon::Open => {
            // папка
            pen.outline(&[
                (1.5, 3.5),
                (6.0, 3.5),
                (7.5, 5.0),
                (14.5, 5.0),
                (14.5, 13.0),
                (1.5, 13.0),
            ]);
            pen.line(&[(1.5, 7.0), (14.5, 7.0)]);
        }
        Icon::Save => {
            // дискета
            pen.outline(&[(2.5, 2.5), (11.5, 2.5), (13.5, 4.5), (13.5, 13.5), (2.5, 13.5)]);
            pen.line(&[(5.0, 2.5), (5.0, 5.5), (10.0, 5.5), (10.0, 2.5)]);
            pen.line(&[(5.0, 13.5), (5.0, 9.5), (11.0, 9.5), (11.0, 13.5)]);
        }
        Icon::ProjectSettings => {
            // три движка
            for (y, knob) in [(4.0, 6.5), (8.0, 10.0), (12.0, 4.5)] {
                pen.line(&[(2.0, y), (knob - 1.5, y)]);
                pen.line(&[(knob + 1.5, y), (14.0, y)]);
                pen.circle(knob, y, 1.5);
            }
        }
        Icon::Undo => {
            // стрелка назад с полукругом справа
            let mut path = vec![(4.5, 5.5)];
            path.extend(pen.arc(10.0, 9.0, 3.5, -FRAC_PI_2, FRAC_PI_2));
            path.push((6.0, 12.5));
            pen.line(&path);
            pen.line(&[(7.0, 3.0), (4.5, 5.5), (7.0, 8.0)]);
        }
        Icon::Redo => {
            let mut path = vec![(11.5, 5.5)];
            path.extend(pen.arc(6.0, 9.0, 3.5, -FRAC_PI_2, -FRAC_PI_2 - PI));
            path.push((10.0, 12.5));
            pen.line(&path);
            pen.line(&[(9.0, 3.0), (11.5, 5.5), (9.0, 8.0)]);
        }
        Icon::Import => {
            // стрелка вниз, в лоток
            pen.line(&[(8.0, 2.0), (8.0, 10.0)]);
            pen.line(&[(5.0, 7.0), (8.0, 10.0), (11.0, 7.0)]);
            pen.line(&[(2.5, 11.0), (2.5, 13.5), (13.5, 13.5), (13.5, 11.0)]);
        }
        Icon::Export => {
            // стрелка вверх, из лотка
            pen.line(&[(8.0, 10.0), (8.0, 2.0)]);
            pen.line(&[(5.0, 5.0), (8.0, 2.0), (11.0, 5.0)]);
            pen.line(&[(2.5, 11.0), (2.5, 13.5), (13.5, 13.5), (13.5, 11.0)]);
        }
        Icon::Snap => {
            // подкова магнита
            let mut path = vec![(3.5, 2.5), (3.5, 8.5)];
            path.extend(pen.arc(8.0, 8.5, 4.5, PI, 0.0));
            path.extend([(12.5, 2.5), (9.5, 2.5), (9.5, 8.5)]);
            path.extend(pen.arc(8.0, 8.5, 1.5, 0.0, PI));
            path.extend([(6.5, 2.5), (3.5, 2.5)]);
            pen.line(&path);
            pen.line(&[(3.5, 5.0), (6.5, 5.0)]);
            pen.line(&[(9.5, 5.0), (12.5, 5.0)]);
        }
        Icon::Crossfade => {
            // два фейда навстречу друг другу
            let curve = |up: bool| -> Vec<(f32, f32)> {
                (0..=20)
                    .map(|k| {
                        let t = k as f32 / 20.0;
                        // плавная S-кривая между низом и верхом
                        let s = t * t * (3.0 - 2.0 * t);
                        let y = if up { 12.5 - 9.0 * s } else { 3.5 + 9.0 * s };
                        (1.5 + 13.0 * t, y)
                    })
                    .collect()
            };
            pen.line(&curve(true));
            pen.line(&curve(false));
        }
        Icon::Split => {
            // элемент и пунктир разреза поперёк
            pen.outline(&[(1.5, 4.5), (14.5, 4.5), (14.5, 11.5), (1.5, 11.5)]);
            pen.dashed_down(8.0, 1.5, 14.5, 2.0, 1.5);
        }
        Icon::Delete => {
            // корзина
            pen.line(&[(2.5, 4.0), (13.5, 4.0)]);
            pen.line(&[(6.0, 4.0), (6.0, 2.5), (10.0, 2.5), (10.0, 4.0)]);
            pen.line(&[(3.5, 4.0), (4.5, 14.0), (11.5, 14.0), (12.5, 4.0)]);
        }
        Icon::DeleteTime => {
            // края выделения и минус между ними
            pen.line(&[(2.5, 3.0), (2.5, 13.0)]);
            pen.line(&[(13.5, 3.0), (13.5, 13.0)]);
            pen.line(&[(5.5, 8.0), (10.5, 8.0)]);
        }
        Icon::Marker => {
            // флажок на древке
            pen.line(&[(3.5, 14.5), (3.5, 2.0)]);
            pen.line(&[(3.5, 2.5), (11.5, 2.5), (9.5, 5.0), (11.5, 7.5), (3.5, 7.5)]);
        }
        Icon::Region => {
            // полоса региона и его края вниз
            pen.outline(&[(2.0, 3.5), (14.0, 3.5), (14.0, 7.5), (2.0, 7.5)]);
            pen.line(&[(2.0, 7.5), (2.0, 14.0)]);
            pen.line(&[(14.0, 7.5), (14.0, 14.0)]);
        }
        Icon::Envelope => {
            // линия огибающей с двумя точками
            pen.line(&[(1.5, 11.5), (5.5, 6.5), (9.5, 9.5), (14.5, 3.5)]);
            pen.circle(5.5, 6.5, 1.3);
            pen.circle(9.5, 9.5, 1.3);
        }
        Icon::ToStart => {
            pen.block(2.0, 3.0, 2.0, 10.0);
            pen.fill(&[(14.0, 3.0), (14.0, 13.0), (5.0, 8.0)]);
        }
        Icon::Stop => pen.block(3.0, 3.0, 10.0, 10.0),
        Icon::Play => pen.fill(&[(4.0, 2.5), (14.0, 8.0), (4.0, 13.5)]),
        Icon::Pause => {
            pen.block(3.5, 3.0, 3.0, 10.0);
            pen.block(9.5, 3.0, 3.0, 10.0);
        }
        Icon::Record => pen.disc(8.0, 8.0, 5.5),
        Icon::Repeat => {
            // стрелка по кругу
            let from = 170f32.to_radians();
            let to = from - 303f32.to_radians();
            pen.line(&pen.arc(7.93, 8.14, 5.0, from, to));
            pen.line(&[(3.0, 2.5), (3.0, 5.5), (6.0, 5.5)]);
        }
        Icon::ToEnd => {
            pen.fill(&[(2.0, 3.0), (11.0, 8.0), (2.0, 13.0)]);
            pen.block(12.0, 3.0, 2.0, 10.0);
        }
        Icon::ZoomIn => {
            pen.line(&[(3.0, 8.0), (13.0, 8.0)]);
            pen.line(&[(8.0, 3.0), (8.0, 13.0)]);
        }
        Icon::ZoomOut => pen.line(&[(3.0, 8.0), (13.0, 8.0)]),
        Icon::ZoomFit => {
            // четыре угла: показать всё
            pen.line(&[(2.0, 6.0), (2.0, 2.0), (6.0, 2.0)]);
            pen.line(&[(10.0, 2.0), (14.0, 2.0), (14.0, 6.0)]);
            pen.line(&[(14.0, 10.0), (14.0, 14.0), (10.0, 14.0)]);
            pen.line(&[(6.0, 14.0), (2.0, 14.0), (2.0, 10.0)]);
        }
        Icon::TracksTaller => {
            // две высокие дорожки
            pen.outline(&[(2.0, 1.7), (14.0, 1.7), (14.0, 7.2), (2.0, 7.2)]);
            pen.outline(&[(2.0, 8.8), (14.0, 8.8), (14.0, 14.3), (2.0, 14.3)]);
        }
        Icon::TracksLower => {
            // те же дорожки, только низкие, и их больше
            for y in [2.6, 6.2, 9.8, 13.4] {
                pen.line(&[(2.0, y), (14.0, y)]);
            }
        }
        Icon::TracksFit => {
            // стрелка между краями окна: дорожки занимают его целиком
            pen.line(&[(2.0, 1.7), (14.0, 1.7)]);
            pen.line(&[(2.0, 14.3), (14.0, 14.3)]);
            pen.line(&[(8.0, 4.2), (8.0, 11.8)]);
            pen.line(&[(5.6, 6.4), (8.0, 4.0), (10.4, 6.4)]);
            pen.line(&[(5.6, 9.6), (8.0, 12.0), (10.4, 9.6)]);
        }
        Icon::Delay => {
            // часы
            pen.circle(8.0, 8.0, 5.7);
            pen.line(&[(8.0, 4.8), (8.0, 8.3), (10.6, 8.3)]);
        }
    }
}
