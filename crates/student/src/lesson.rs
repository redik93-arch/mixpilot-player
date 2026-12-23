//! Экран урока. Сверху видео урока и шаг (или панель канала на его месте), под ними одной
//! строкой транспорт, часы, полоса урока и «Закончить урок», внизу во всю ширину пульт урока, как
//! у настоящего пульта. До первого старта и когда запись доиграла, над пультом — плашка в одну
//! строку.
//!
//! Высоты рядов считаются от окна ([`split`]): пульту — удобные столбики, ряду видео и шага —
//! остальное. В низком окне видео само сворачивается в полоску «Видео», а шаг и пульт остаются на
//! своих местах; развернуть и свернуть видео можно и самому.

use crate::app::{Action, StudentApp};
use crate::mirror;
use crate::model::Session;
use crate::timeline::{self, mmss};
use egui::{
    pos2, vec2, Button, Color32, FontId, Label, Painter, Rect, RichText, Role, Sense, Stroke, StrokeKind, Ui,
    WidgetInfo,
};
use mixpilot_ui::icons::{self, Icon};
use mixpilot_ui::{os, theme};

/// Промежуток между рядами экрана урока.
pub(crate) const GAP: f32 = 12.0;
/// Высота ряда транспорта: кнопки, часы, полоса урока, «Закончить урок».
pub(crate) const TRANSPORT_ROW: f32 = 34.0;
/// Кнопка транспорта.
const TRANSPORT_BUTTON: egui::Vec2 = egui::Vec2::new(40.0, TRANSPORT_ROW);
/// Ряд видео и шага, который пульт оставляет себе, пока сам не дошёл до удобных столбиков.
const ROW_COMFORT: f32 = 320.0;
/// В большом окне ряд видео и шага растёт до этого, а остальное уходит столбикам пульта.
const ROW_ROOMY: f32 = 480.0;
/// Удобные столбики пульта: у фейдера около 150 точек хода.
const BARS_COMFORT: f32 = 150.0;
/// Ряд видео и шага не ниже этого: строка шага и первая проверка.
const ROW_LEAST: f32 = 110.0;
/// Шагу урока рядом с видео — не уже этого.
const STEP_LEAST: f32 = 360.0;
/// Видео ниже этого рядом с шагом не разглядеть: оно сворачивается само.
const VIDEO_LEAST: f32 = 180.0;
/// Видео занимает не больше этой доли ширины ряда.
const VIDEO_SHARE: f32 = 0.6;
/// Ширина свёрнутого видео — полоски «Видео».
pub(crate) const VIDEO_TAB: f32 = 40.0;
/// Шаг урока в две колонки (что делать слева, проверки справа), когда плитка шага шире этого.
pub(crate) const STEP_TWO_COLUMNS: f32 = 640.0;

/// Высоты ряда видео и шага и столбиков пульта, если им вместе с рамкой пульта (`frame`, без
/// столбиков) дали `space` точек. Без пульта весь ряд — видео и шагу.
pub(crate) fn split(space: f32, frame: Option<f32>) -> (f32, f32) {
    let Some(frame) = frame else {
        return (space.max(ROW_LEAST), 0.0);
    };
    let rest = space - frame;
    let bars = if rest - BARS_COMFORT >= ROW_COMFORT {
        (rest - ROW_ROOMY).clamp(BARS_COMFORT, mirror::BARS_MOST)
    } else {
        (rest - ROW_COMFORT).clamp(mirror::BARS_LEAST, BARS_COMFORT)
    };
    ((rest - bars).max(ROW_LEAST), bars)
}

/// Место под видео в ряду шириной `width` и высотой `row` (кадр с пропорциями `aspect` встаёт в
/// него целиком). `None` — рядом с шагом видео не помещается и сворачивается.
pub(crate) fn video_size(width: f32, row: f32, aspect: f32) -> Option<egui::Vec2> {
    let most = (width - GAP - STEP_LEAST).min(width * VIDEO_SHARE);
    let w = (row * aspect).min(most);
    (w / aspect >= VIDEO_LEAST).then_some(vec2(w, row))
}

/// Свёрнутое видео: полоска во всю высоту ряда с надписью «Видео». Щелчок разворачивает видео.
pub(crate) fn video_tab(ui: &mut Ui, height: f32) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(VIDEO_TAB, height), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Показать видео"));
    let response = response.on_hover_text("Показать видео урока");
    let painter = ui.painter();
    let fill = if response.hovered() {
        theme::accent_tint()
    } else {
        theme::tile()
    };
    painter.rect_filled(rect, theme::RADIUS_CARD, fill);
    painter.rect_stroke(
        rect,
        theme::RADIUS_CARD,
        Stroke::new(1.0, theme::border()),
        StrokeKind::Inside,
    );
    // значок «кадр с треугольником» и надпись снизу вверх
    let icon = Rect::from_center_size(pos2(rect.center().x, rect.top() + 22.0), vec2(20.0, 15.0));
    video_icon(painter, icon, theme::accent());
    if rect.height() > 90.0 {
        upright_text(ui, rect, 40.0, "Видео");
    }
    response.clicked()
}

/// Значок видео: кадр с треугольником.
pub(crate) fn video_icon(painter: &Painter, rect: Rect, color: Color32) {
    painter.rect_stroke(rect, 3.0, Stroke::new(1.4, color), StrokeKind::Inside);
    let c = rect.center();
    painter.add(egui::Shape::convex_polygon(
        vec![
            pos2(c.x - 2.5, c.y - 4.0),
            pos2(c.x + 4.0, c.y),
            pos2(c.x - 2.5, c.y + 4.0),
        ],
        color,
        Stroke::NONE,
    ));
}

/// Надпись снизу вверх посреди узкой полоски `rect`; верхние `icon` точек заняты значком.
pub(crate) fn upright_text(ui: &Ui, rect: Rect, icon: f32, text: &str) {
    let painter = ui.painter();
    let font = theme::strong(theme::body_size(ui.style()));
    let galley = painter.layout_no_wrap(text.into(), font, theme::accent());
    let size = galley.size();
    // повёрнутая надпись: её левый верхний угол — внизу слева
    let at = pos2(
        rect.center().x - size.y / 2.0,
        (rect.top() + icon + size.x).max(rect.center().y + size.x / 2.0),
    );
    painter.add(
        egui::epaint::TextShape::new(at, galley, theme::accent()).with_angle(-std::f32::consts::FRAC_PI_2),
    );
}

/// Кнопка транспорта со значком, как в редакторе. `name` — имя для экранного диктора и тестов.
fn transport_button(ui: &mut Ui, name: &str, hint: &str, icon: Icon) -> bool {
    let (rect, response) = ui.allocate_exact_size(TRANSPORT_BUTTON, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    let fill = if response.is_pointer_button_down_on() {
        theme::button_down()
    } else if response.hovered() {
        theme::button_hover()
    } else {
        theme::button()
    };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, theme::RADIUS, fill);
    if theme::is_light() {
        painter.rect_stroke(
            rect,
            theme::RADIUS,
            Stroke::new(1.0, theme::field_edge()),
            StrokeKind::Inside,
        );
    }
    let color = if icon == Icon::Play {
        theme::playhead()
    } else {
        theme::text()
    };
    icons::paint(
        &painter,
        Rect::from_center_size(rect.center(), vec2(16.0, 16.0)),
        icon,
        color,
    );
    response.on_hover_text(os::keys(hint)).clicked()
}

/// Ряд транспорта: соседние шаги, старт и стоп, часы, полоса урока и «Закончить урок» — одной
/// строкой.
pub(crate) fn transport(app: &StudentApp, ui: &mut Ui, session: &Session, actions: &mut Vec<Action>) {
    song_row(app, ui, session, actions, finish_button);
}

/// «Закончить урок».
pub(crate) fn finish_button(ui: &mut Ui, actions: &mut Vec<Action>) {
    if ui
        .add(Button::new("Закончить урок").min_size(vec2(0.0, TRANSPORT_ROW)))
        .on_hover_text("Урок закончится, отчёт — по пройденному")
        .clicked()
    {
        actions.push(Action::Finish);
    }
}

/// Соседние шаги, старт и стоп, часы и полоса урока, а справа — что нарисует `right` (справа
/// налево).
pub(crate) fn song_row(
    app: &StudentApp,
    ui: &mut Ui,
    session: &Session,
    actions: &mut Vec<Action>,
    right: impl FnOnce(&mut Ui, &mut Vec<Action>),
) {
    let mut from_right = Vec::new();
    egui::containers::Sides::new()
        .shrink_left()
        .height(TRANSPORT_ROW)
        .spacing(10.0)
        .show(
            ui,
            |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if transport_button(
                    ui,
                    "Предыдущий шаг",
                    "К началу шага, а от самого начала — к предыдущему (PageUp)",
                    Icon::ToStart,
                ) {
                    actions.push(Action::Step(-1));
                }
                let (name, icon) = if app.playing() {
                    ("Стоп", Icon::Stop)
                } else {
                    ("Старт", Icon::Play)
                };
                if transport_button(ui, name, "Пробел", icon) {
                    actions.push(Action::TogglePlay);
                }
                if transport_button(
                    ui,
                    "Следующий шаг",
                    "К началу следующего шага (PageDown)",
                    Icon::ToEnd,
                ) {
                    actions.push(Action::Step(1));
                }
                ui.add_space(4.0);
                clock(ui, app.clock.now(), session.duration);
                ui.add_space(4.0);
                let size = vec2(ui.available_width(), TRANSPORT_ROW);
                if let Some(pos) = timeline::show(ui, app.lesson.as_ref(), session, app.clock.now(), size) {
                    actions.push(Action::Seek(pos));
                }
            },
            |ui| right(ui, &mut from_right),
        );
    actions.append(&mut from_right);
}

/// Часы урока: «1:22 / 3:45».
fn clock(ui: &mut Ui, now: f64, duration: f64) {
    let text = format!("{} / {}", mmss(now), mmss(duration));
    let font = FontId::monospace(14.0);
    let galley = ui.painter().layout_no_wrap(text.clone(), font, theme::text());
    let (rect, response) =
        ui.allocate_exact_size(vec2(galley.size().x + 24.0, TRANSPORT_ROW), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, text.clone()));
    let painter = ui.painter();
    painter.rect_filled(rect, theme::RADIUS, theme::well());
    painter.galley(rect.center() - galley.size() / 2.0, galley, theme::text());
}

/// Плашка над пультом в одну строку: до первого старта — что сделать с пультом, когда запись
/// доиграла — что дальше. Ничего не показано — ничего не занимает.
pub(crate) fn notice(app: &StudentApp, ui: &mut Ui, session: &Session) {
    if !session.ever_played && !app.playing() {
        let head = if session.start_applied {
            "Пульт в стартовом состоянии."
        } else {
            "Пульт оставлен как есть."
        };
        let setup = app.mixer_setup();
        let here = app.mirror.is_some() && setup.faders;
        let what = if !app.home() {
            // стенд: пульт — настоящий Ui24R, его готовят на нём самом
            "Подготовь его на Ui24R и нажми ▶ или пробел."
        } else if here && session.start_applied {
            "Каналы закрыты: сними MUTE, подними фейдер и нажми ▶ или пробел."
        } else if here {
            "Проверь каналы и нажми ▶ или пробел."
        } else if session.start_applied {
            "Каналы закрыты: открой их на пульте — страница /mixer на планшете или в браузере — и нажми ▶ \
             или пробел."
        } else {
            "Открой пульт — страница /mixer на планшете или в браузере — и нажми ▶ или пробел."
        };
        line(
            ui,
            (theme::info_fill(), theme::info_edge()),
            head,
            what,
            "Проверки идут, только пока играет музыка.",
        );
    }
    if session.at_end {
        line(
            ui,
            (theme::warn_fill(), theme::warn_edge()),
            "Запись закончилась.",
            "«Закончить урок» — отчёт; или перемотай назад и пройди фрагмент ещё раз — шаг засчитается \
             заново.",
            "Отчёт — по пройденным шагам",
        );
    }
}

/// Плашка в одну строку: жирное начало и что делать. В узком окне переносится.
fn line(ui: &mut Ui, (fill, edge): (Color32, Color32), head: &str, what: &str, hint: &str) {
    theme::notice_frame(fill, edge)
        .inner_margin(egui::Margin::symmetric(14, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(RichText::new(head).font(theme::strong(theme::body_size(ui.style()))));
                ui.add(Label::new(what).wrap()).on_hover_text(hint);
            });
        });
    ui.add_space(GAP - ui.spacing().item_spacing.y);
}

/// Пульта урока нет (дома, у программы постарше): пульт — страница /mixer на планшете или во
/// втором окне браузера.
pub(crate) fn no_mixer(app: &StudentApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    if !app.home() {
        return;
    }
    theme::tile_frame()
        .inner_margin(egui::Margin::symmetric(18, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::containers::Sides::new().shrink_left().height(36.0).show(
                ui,
                |ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("Пульт урока — на странице /mixer")
                                .font(theme::strong(theme::body_size(ui.style()))),
                        );
                        ui.add(
                            Label::new(
                                RichText::new(
                                    "на планшете в той же Wi-Fi-сети или во втором окне браузера: фейдеры, \
                                     MUTE, EQ и эффекты",
                                )
                                .color(theme::text_dim()),
                            )
                            .truncate(),
                        );
                    });
                },
                |ui| {
                    if ui
                        .add(theme::primary_button("Открыть пульт в браузере"))
                        .clicked()
                    {
                        actions.push(Action::Open("/mixer".into()));
                    }
                },
            );
        });
}

/// Строка под пультом урока, где пульт урока — не весь пульт: на стенде он только показывает
/// Ui24R, а у программы постарше EQ и эффекты — на странице /mixer. Дома у новой программы весь
/// пульт здесь, и строки нет: имя канала — кнопка со стрелкой.
pub(crate) fn foot(app: &StudentApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    if app.mirror.is_none() {
        return;
    }
    let setup = app.mixer_setup();
    let size = theme::body_size(ui.style()) - 1.0;
    let faint = |text: &str| RichText::new(text).color(theme::text_faint()).size(size);
    if !app.home() {
        ui.add_space(8.0);
        ui.add(
            Label::new(faint(
                "Пульт урока показывает Ui24R: фейдеры, MUTE, EQ и эффекты — на самом пульте или по кнопке \
                 «Интерфейс Ui24R», а здесь крутится только гейн дорожек записи.",
            ))
            .wrap(),
        );
        return;
    }
    let text = match (setup.faders, setup.panel) {
        (true, true) => return,
        (true, false) => "EQ, компрессор и эффекты — на странице /mixer · ",
        (false, _) => "Фейдеры, EQ и эффекты — на странице /mixer · ",
    };
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.label(faint(text));
        let link = faint("открыть пульт в браузере").color(theme::accent());
        if ui.link(link).clicked() {
            actions.push(Action::Open("/mixer".into()));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Пульт урока — рамка без столбиков: подписи, гейн, кнопки.
    const FRAME: f32 = 176.0;

    #[test]
    fn the_mixer_gets_comfortable_bars_and_the_rest_goes_to_the_video_and_the_step() {
        // 1280×800: под верхней строкой, полями и транспортом остаётся 664 точки
        let (row, bars) = split(664.0, Some(FRAME));
        assert_eq!(bars, BARS_COMFORT);
        assert_eq!(row, 664.0 - FRAME - BARS_COMFORT);
        // 1280×720 (1920×1080 при 150 %): ряду видео — 320, столбики короче
        let (row, bars) = split(584.0, Some(FRAME));
        assert_eq!(row, ROW_COMFORT);
        assert!((mirror::BARS_LEAST..BARS_COMFORT).contains(&bars));
        // 853×533 (1280×800 при 150 %): столбики самые короткие, остальное — шагу
        let (row, bars) = split(397.0, Some(FRAME));
        assert_eq!(bars, mirror::BARS_LEAST);
        assert_eq!(row, 397.0 - FRAME - mirror::BARS_LEAST);
        // большое окно: ряд видео до 480, остальное — столбикам, но не длиннее самых длинных
        let (row, bars) = split(948.0, Some(FRAME));
        assert_eq!(bars, mirror::BARS_MOST);
        assert!(row > ROW_ROOMY);
        // без пульта весь ряд — видео и шагу
        assert_eq!(split(500.0, None), (500.0, 0.0));
    }

    #[test]
    fn the_video_folds_when_it_would_be_too_small_beside_the_step() {
        let wide = 16.0 / 9.0;
        // 1280×800: видео во всю высоту ряда
        let size = video_size(1248.0, 338.0, wide).unwrap();
        assert!((size.x - 338.0 * wide).abs() < 0.01 && size.y == 338.0);
        // широкому ряду видео не шире 60 % — шагу остаётся место
        let size = video_size(1248.0, 600.0, wide).unwrap();
        assert!((size.x - 1248.0 * VIDEO_SHARE).abs() < 0.01);
        // низкий ряд — видео сворачивается
        assert!(video_size(821.0, 141.0, wide).is_none());
        // узкий ряд: шагу не меньше 360 точек, видео столько не помещается
        assert!(video_size(600.0, 300.0, wide).is_none());
    }
}
