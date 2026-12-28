//! Запись на дорожку в окне: красная кнопка на дорожке, полоса входа под ней и волна, которая
//! рисуется, пока звук пишется.

use super::height::{ItemPlace, Room};
use super::{panel_fill, pick_track, screen_x, truncated, Timeline, HEADER_WIDTH, NUMBER_STRIP, ROW};
use crate::delay;
use crate::editor::{Editor, InputChannels, InputChoice, InputState};
use crate::meters::{self, peak_number, PeakOf};
use crate::theme;
use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, FontId, Mesh, Painter, Popup, Pos2, Rangef, Rect, Response,
    RichText, Role, ScrollArea, Sense, Shape, Stroke, StrokeKind, TextWrapMode, Ui, UiBuilder, WidgetInfo,
};
use mixpilot_editor_core::{Track, TrackId};
use mixpilot_editor_lesson::fmt::count;
use mixpilot_ui::os;

/// Высота полосы входа под дорожкой, которая готова к записи.
pub(super) const INPUT_HEIGHT: f32 = 34.0;
/// Где красная кнопка стоит в панели дорожки: на сколько её середина ниже верха.
pub(super) const ARM_DOWN: f32 = 55.0;
/// Место, на котором красную кнопку берёт указатель.
const ARM: egui::Vec2 = vec2(20.0, 22.0);
/// Выбор канала входа.
const CHANNELS_WIDTH: f32 = 104.0;
/// Полоска уровня входа: не короче и не длиннее этого.
const LEVEL_WIDTH: Rangef = Rangef {
    min: 64.0,
    max: 240.0,
};
/// Цифра пика рядом с полоской.
const PEAK_WIDTH: f32 = 36.0;
/// Уже этого словам об уровне места нет: они остаются в подсказке у полоски.
const WORDS_FROM: f32 = 70.0;
/// Список, который открывается под полем выбора, не выше этого: дальше он листается.
const LIST_HEIGHT: f32 = 320.0;

/// Чем убавляют и прибавляют уровень входа: сама программа его не меняет.
const LEVEL_HINT: &str = "Уровень входа. Его меняют ручкой Gain на звуковой карте или пульте, а у микрофона \
                          компьютера — в настройках звука системы";

/// Красная кнопка дорожки: готовит её к записи и тогда горит. `center` — середина кнопки, `name`
/// — имя для экранного диктора и тестов.
pub(crate) fn arm_button(
    ui: &mut Ui,
    editor: &mut Editor,
    track: TrackId,
    center: Pos2,
    name: String,
) -> Response {
    let armed = editor.armed(track).is_some();
    let hint = match (armed, editor.recording()) {
        (true, true) => "Идёт запись на эту дорожку",
        (true, false) => "Дорожка готова к записи. Нажмите, чтобы убрать её из записи",
        (false, _) => "Подготовить дорожку к записи: откроется вход, и под дорожкой будет виден его уровень",
    };
    let response = ui
        .interact(
            Rect::from_center_size(center, ARM),
            ui.scope_id().with(("arm", name.as_str())),
            Sense::click(),
        )
        .on_hover_text(hint);
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, armed, name.clone()));
    let painter = ui.painter_at(response.rect);
    let edge = if response.hovered() {
        theme::text()
    } else if armed {
        theme::record()
    } else {
        theme::knob_edge()
    };
    let (fill, dot) = if armed {
        (theme::record(), Color32::WHITE)
    } else {
        (theme::button(), theme::record())
    };
    painter.circle(center, 7.5, fill, Stroke::new(1.0, edge));
    painter.circle_filled(center, 3.5, dot);
    if response.clicked() {
        editor.toggle_arm(track);
    }
    response
}

/// Строки выбора входа: тот, который выбран в системе, и все подключённые. Вход один на всю
/// программу. Закрывает меню или список, когда вход выбрали.
pub(crate) fn input_choices(ui: &mut Ui, editor: &mut Editor) {
    let choice = editor.input_choice().cloned();
    let devices = editor.input_devices().to_vec();
    let mut picked = None;
    let system = match devices.iter().find(|device| device.default) {
        Some(device) => format!("Выбранный в системе: {}", device.name),
        None => "Выбранный в системе".into(),
    };
    if ui.selectable_label(choice.is_none(), system).clicked() {
        picked = Some(None);
    }
    for device in &devices {
        let chosen = choice.as_ref().is_some_and(|choice| choice.id == device.id);
        let channels = count(device.channels.into(), "канал", "канала", "каналов");
        if ui
            .selectable_label(chosen, device.name.as_str())
            .on_hover_text(channels)
            .clicked()
        {
            picked = Some(Some(InputChoice {
                id: device.id.clone(),
                name: device.name.clone(),
            }));
        }
    }
    match &choice {
        // выбранный вход вынули: он остаётся выбранным и ждёт, пока его вставят
        Some(choice) if devices.iter().all(|device| device.id != choice.id) => {
            let _ = ui.selectable_label(true, format!("{} (не подключён)", choice.name));
        }
        _ if devices.is_empty() => {
            ui.label(
                RichText::new("Входов не нашлось: подключите микрофон или звуковую карту")
                    .color(theme::text_dim()),
            );
        }
        _ => {}
    }
    if let Some(choice) = picked {
        editor.choose_input(choice);
        ui.close();
    }
}

/// Строка меню, которая открывает окно «Задержка записи». Когда для этих выхода и входа задержка
/// применена, строка её называет.
pub(crate) fn delay_item(ui: &mut Ui, editor: &mut Editor) {
    let applied = editor.expected_correction();
    let (text, hint) = match applied {
        Some(applied) => (
            format!("{}: {}…", delay::TITLE, delay::ms_text(applied.ms)),
            format!(
                "Применена для {} и действует во всех проектах. Измерьте заново, если сменили вход, выход \
                 или размер буфера карты либо подключили другое аудиоустройство",
                delay::owner(&applied.route)
            ),
        ),
        None => (
            format!("{}…", delay::TITLE),
            "Записанное отстаёт от музыки? Измерьте задержку, и программа будет её учитывать".into(),
        ),
    };
    let item = ui
        .add_enabled(!editor.recording(), egui::Button::new(text))
        .on_hover_text(hint);
    if item.clicked() {
        editor.open_delay();
        ui.close();
    }
}

/// Поле, в котором выбирают из списка: `text` — что выбрано, `rows` рисует строки, когда список
/// открыт. Пока `enabled` ложно, список не открыть. Обычный список egui остаётся того роста, с каким
/// открылся, а входы приходят, когда он уже открыт: этот растёт вместе с ними.
fn drop_down(
    ui: &mut Ui,
    rect: Rect,
    enabled: bool,
    (name, text, hint): (String, String, &str),
    rows: impl FnOnce(&mut Ui),
) -> Response {
    let mut ui = ui.new_child(UiBuilder::new().id_salt(name.as_str()).max_rect(rect));
    if !enabled {
        ui.disable();
    }
    let response = ui.interact(rect, ui.scope_id().with("list"), Sense::click());
    response.widget_info(|| {
        let mut info = WidgetInfo::labeled(Role::ComboBox, enabled, name.clone());
        info.current_text_value = Some(text.clone());
        info
    });
    let look = *ui.style().interact(&response);
    let painter = ui.painter_at(rect.expand(1.0));
    let (fill, edge, corners) = (look.weak_bg_fill, look.bg_stroke, look.corner_radius);
    painter.rect(rect, corners, fill, edge, StrokeKind::Inside);
    let font = FontId::proportional(12.5);
    let galley = truncated(&painter, &text, font, look.text_color(), rect.width() - 28.0);
    let left = pos2(rect.left() + 8.0, rect.center().y - galley.size().y / 2.0);
    painter.galley(left, galley, look.text_color());
    // треугольник справа: здесь выбирают из списка
    let tip = pos2(rect.right() - 11.0, rect.center().y + 2.5);
    let corners = vec![tip, tip + vec2(-4.0, -5.0), tip + vec2(4.0, -5.0)];
    painter.add(Shape::convex_polygon(corners, look.text_color(), Stroke::NONE));
    Popup::menu(&response).width(rect.width()).show(|ui| {
        // список не уже поля, а длинное имя входа раздвигает его, а не переносится
        ui.set_min_width(ui.available_width());
        ui.style_mut().wrap_mode = Some(TextWrapMode::Extend);
        ScrollArea::vertical()
            .max_height(LIST_HEIGHT)
            .min_scrolled_height(LIST_HEIGHT)
            .show(ui, rows);
    });
    response.on_hover_text(hint).on_disabled_hover_text(hint)
}

/// Слова о входе рядом с его уровнем и их цвет.
struct Words {
    text: String,
    color: Color32,
}

/// Хорош ли уровень: `peak` — самый громкий сэмпл с момента сброса.
fn about_level(peak: f32) -> Words {
    let (text, color) = if peak >= 1.0 {
        (
            "Перегруз: убавьте уровень, иначе запись исказится",
            theme::error(),
        )
    } else if peak > 0.708 {
        ("Почти перегруз: убавьте уровень", theme::warning())
    } else if peak >= 0.063 {
        (
            "Уровень хороший. Запись — красная кнопка внизу или Ctrl+R",
            theme::ok(),
        )
    } else if peak >= 0.001 {
        (
            "Тихо: прибавьте уровень, громкие места должны доходить до −12 дБ",
            theme::warning(),
        )
    } else {
        (
            "Скажите что-нибудь или сыграйте: полоска покажет уровень",
            theme::text_dim(),
        )
    };
    Words {
        text: os::keys(text).into_owned(),
        color,
    }
}

/// Что сказать о входе дорожки, у которого с момента сброса был пик `peak`.
fn about_input(editor: &Editor, peak: f32) -> Words {
    let dim = |text: &str| Words {
        text: text.into(),
        color: theme::text_dim(),
    };
    match editor.input_state() {
        InputState::Closed => dim(""),
        InputState::Opening => dim("Открываю вход…"),
        InputState::Asking => Words {
            text: "macOS спрашивает, можно ли программе слушать микрофон: разрешите".into(),
            color: theme::warning(),
        },
        InputState::Failed(why) => Words {
            text: editor.input_trouble(&why),
            color: theme::error(),
        },
        InputState::Open { .. } if editor.recording() && peak >= 1.0 => Words {
            text: "Идёт запись. Перегруз: убавьте уровень".into(),
            color: theme::error(),
        },
        InputState::Open { .. } if editor.recording() => Words {
            text: "Идёт запись".into(),
            color: theme::record(),
        },
        InputState::Open { .. } => about_level(peak),
    }
}

impl Timeline {
    /// Полоса входа под дорожкой, которая готова к записи: какой вход и какие его каналы пишутся,
    /// их уровень и хорош ли он.
    pub(super) fn input_row(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        index: usize,
        track: &Track,
        rect: Rect,
    ) {
        let selected = editor.selected_track() == Some(track.id);
        let header = Rect::from_min_max(rect.min, pos2(rect.left() + HEADER_WIDTH, rect.bottom()));
        let lane = Rect::from_min_max(pos2(header.right(), rect.top()), rect.max);
        let row = ui.interact(
            rect,
            ui.scope_id().with(("input-row", track.id.0)),
            Sense::click(),
        );
        row.widget_info(|| {
            WidgetInfo::labeled(Role::Group, true, format!("Полоса входа дорожки {}", index + 1))
        });
        if row.clicked() {
            pick_track(ui, editor, track.id);
        }
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, panel_fill(editor, track.id));
        // полоска с номером тянется и вдоль входа: видно, чья это полоса
        let strip = Rect::from_min_size(rect.min, vec2(NUMBER_STRIP, rect.height()));
        painter.rect_filled(
            strip,
            0.0,
            if selected { theme::accent() } else { theme::strip() },
        );
        painter.hline(
            rect.x_range(),
            rect.bottom() - 0.5,
            Stroke::new(1.0, theme::panel_edge()),
        );
        if Room::of(editor.heights().of(track.id)) < Room::Middle {
            // в панели низкой дорожки красной кнопке места нет: она стоит здесь
            let name = format!("Запись на дорожку {}", index + 1);
            arm_button(ui, editor, track.id, strip.center() - vec2(0.0, 0.5), name);
        }

        let field = |left: f32, right: f32| {
            let center = pos2((left + right) / 2.0, rect.center().y - 0.5);
            Rect::from_center_size(center, vec2(right - left, ROW))
        };
        let device = field(header.left() + NUMBER_STRIP + 7.0, header.right() - 8.0);
        device_choice(ui, editor, index, device);
        let inside = lane.shrink2(vec2(8.0, 0.0));
        let channels = field(inside.left(), inside.left() + CHANNELS_WIDTH);
        channel_choice(ui, editor, index, track.id, channels);

        // полоска уровня, цифра пика и слова о них
        let rest = Rect::from_min_max(pos2(channels.right() + 10.0, inside.top()), inside.max);
        let level = editor.input_level(track.id);
        let peak = level.map_or(0.0, |level| level[0].peak.max(level[1].peak));
        let words = about_input(editor, peak);
        let mut left = rest.left();
        if let Some(level) = level {
            let room = rest.width() - PEAK_WIDTH - 4.0;
            let width = (room * 0.38).clamp(LEVEL_WIDTH.min, LEVEL_WIDTH.max).min(room);
            if width > 8.0 {
                let bar = Rect::from_center_size(
                    pos2(rest.left() + width / 2.0, rest.center().y),
                    vec2(width, 11.0),
                );
                meters::draw(&painter, bar, level, false);
                let hint = format!("{}\n{LEVEL_HINT}", words.text);
                ui.interact(
                    bar.expand2(vec2(0.0, 6.0)),
                    ui.scope_id().with(("input-level", track.id.0)),
                    Sense::hover(),
                )
                .on_hover_text(hint);
                let number = Rect::from_min_size(
                    pos2(bar.right() + 4.0, rest.center().y - 8.0),
                    vec2(PEAK_WIDTH, 16.0),
                );
                peak_number(
                    ui,
                    editor,
                    number,
                    &level,
                    PeakOf::Input(track.id),
                    format!("Пик входа дорожки {}", index + 1),
                    Align2::LEFT_CENTER,
                );
                left = number.right() + 6.0;
            }
        }
        let place = Rect::from_min_max(pos2(left, rest.top()), rest.max);
        self.input_words(ui, &painter, index, track.id, words, place);
    }

    /// Слова о входе: строка обрезается по месту, а целиком она в подсказке.
    fn input_words(
        &self,
        ui: &mut Ui,
        painter: &Painter,
        index: usize,
        track: TrackId,
        words: Words,
        place: Rect,
    ) {
        if words.text.is_empty() {
            return;
        }
        let shown = place.width() >= WORDS_FROM;
        let galley = truncated(
            painter,
            &words.text,
            FontId::proportional(12.0),
            words.color,
            place.width().max(1.0),
        );
        let size = if shown {
            galley.size()
        } else {
            vec2(1.0, galley.size().y)
        };
        let rect = Rect::from_min_size(pos2(place.left(), place.center().y - size.y / 2.0), size);
        let response = ui.interact(rect, ui.scope_id().with(("input-words", track.0)), Sense::hover());
        response.widget_info(|| {
            let text = format!("Вход дорожки {}: {}", index + 1, words.text);
            WidgetInfo::labeled(Role::Label, true, text)
        });
        if shown {
            painter.galley(rect.min, galley, words.color);
            response.on_hover_text(words.text);
        }
    }

    /// Запись, которая идёт на дорожку сейчас: плашка растёт вправо, и на ней сразу видно волну.
    pub(super) fn live_take(&self, painter: &Painter, editor: &Editor, track: TrackId, lane: Rect) {
        let Some(take) = editor.live_take(track) else {
            return;
        };
        let view = editor.view;
        let (from, to) = (
            screen_x(lane, &view, take.pos),
            screen_x(lane, &view, take.pos + take.len),
        );
        let seen = lane.x_range().expand(8.0);
        if to < seen.min || from > seen.max {
            return;
        }
        let place = ItemPlace::on(lane.y_range());
        let left = from.max(seen.min);
        let rect = Rect::from_x_y_ranges(left..=to.min(seen.max).max(left + 1.0), place.frame);
        painter.rect_filled(rect, 4.0, theme::bad_fill());
        let title = Rect::from_x_y_ranges(rect.x_range(), place.title);
        let corners = CornerRadius {
            nw: 4,
            ne: 4,
            sw: 0,
            se: 0,
        };
        // на низкой дорожке вся плашка отдана волне: о том, что идёт запись, говорит полоса входа
        if !place.low {
            painter.rect_filled(title, corners, theme::bad_edge());
        }
        if !place.low && rect.width() > 20.0 {
            painter.with_clip_rect(title.shrink2(vec2(4.0, 0.0))).text(
                pos2(title.left().max(lane.left()) + 6.0, title.center().y),
                Align2::LEFT_CENTER,
                "Идёт запись",
                FontId::proportional(11.0),
                theme::text(),
            );
        }
        if let Some(wave) = take.wave() {
            let area = Rect::from_x_y_ranges(rect.x_range(), place.wave).intersect(lane);
            let step = 1.0 / painter.pixels_per_point();
            let rate = f64::from(take.rate);
            let origin = f64::from(lane.left()) + view.x_of(take.pos);
            let skipped = take.offset.as_secs_f64();
            // кадр файла под точкой экрана
            let frame_at = |x: f32| ((f64::from(x) - origin) / view.px_per_sec + skipped) * rate;
            let rows = wave.channels().max(1);
            let height = area.height() / rows as f32;
            let half = (height / 2.0 - 1.0).max(1.0);
            let columns = (area.width() / step).ceil().max(0.0) as usize;
            let mut mesh = Mesh::default();
            mesh.reserve_vertices(columns * rows * 4);
            mesh.reserve_triangles(columns * rows * 2);
            for row in 0..rows {
                let middle = area.top() + height * (row as f32 + 0.5);
                for column in 0..columns {
                    let x = area.left() + column as f32 * step;
                    let first = (frame_at(x).floor().max(0.0) as u64).saturating_sub(1);
                    let last = (frame_at(x + step).ceil().max(0.0) as u64).max(first + 1);
                    let range = wave.range(row, first, last);
                    if range.is_empty() {
                        continue;
                    }
                    let mut top = middle - range.max.clamp(-1.0, 1.0) * half;
                    let mut bottom = middle - range.min.clamp(-1.0, 1.0) * half;
                    if bottom - top < step {
                        // тишина тоже видна: линия в одну точку экрана
                        let mid = (top + bottom) / 2.0;
                        (top, bottom) = (mid - step / 2.0, mid + step / 2.0);
                    }
                    mesh.add_colored_rect(
                        Rect::from_min_max(pos2(x, top), pos2(x + step, bottom)),
                        theme::record(),
                    );
                }
            }
            painter.add(Shape::mesh(mesh));
        }
        painter.rect_stroke(rect, 4.0, Stroke::new(1.0, theme::record()), StrokeKind::Inside);
    }
}

/// Название входа в поле, где его выбирают.
fn input_name(editor: &Editor) -> String {
    match (editor.input_state(), editor.input_choice()) {
        (InputState::Open { name, .. }, _) => name,
        (_, Some(choice)) => choice.name.clone(),
        (_, None) => "Выбранный в системе".into(),
    }
}

/// Поле выбора входа в окне «Задержка записи». `name` — имя для экранного диктора и тестов.
pub(crate) fn input_field(ui: &mut Ui, editor: &mut Editor, place: Rect, name: String, free: bool) {
    let hint = "Вход, в который включён микрофон. Он один на всю программу";
    let list = drop_down(ui, place, free, (name, input_name(editor), hint), |ui| {
        input_choices(ui, editor)
    });
    if list.clicked() {
        editor.refresh_inputs();
    }
}

/// Выбор входа. Он один на всю программу: у каждой готовой дорожки показан один и тот же.
fn device_choice(ui: &mut Ui, editor: &mut Editor, index: usize, place: Rect) {
    let text = input_name(editor);
    let free = !editor.recording();
    let hint = if free {
        "Вход для записи: микрофон или звуковая карта. Он один на всю программу, а каналы у каждой \
         дорожки свои"
    } else {
        "Идёт запись: другой вход выбирают после неё"
    };
    let name = format!("Вход записи дорожки {}", index + 1);
    let list = drop_down(ui, place, free, (name, text, hint), |ui| {
        input_choices(ui, editor);
        ui.separator();
        delay_item(ui, editor);
    });
    if list.clicked() {
        // карту могли вставить, когда программа уже работала
        editor.refresh_inputs();
    }
}

/// Выбор каналов входа для дорожки: любой канал отдельно или пара.
fn channel_choice(ui: &mut Ui, editor: &mut Editor, index: usize, track: TrackId, place: Rect) {
    let Some(mut channels) = editor.armed(track) else {
        return;
    };
    let before = channels;
    let count = match editor.input_state() {
        InputState::Open { channels, .. } => channels,
        _ => 0,
    };
    let free = !editor.recording();
    let hint = if free {
        "Канал входа, с которого пишется эта дорожка. Пара каналов пишется в стерео"
    } else {
        "Идёт запись: другой канал выбирают после неё"
    };
    let name = format!("Канал входа дорожки {}", index + 1);
    drop_down(ui, place, free, (name, before.text(), hint), |ui| {
        for choice in InputChannels::choices(count) {
            ui.selectable_value(&mut channels, choice, choice.text());
        }
        if count == 0 {
            ui.label(RichText::new("Каналы видны, когда вход открыт").color(theme::text_dim()));
        }
    });
    if channels != before {
        editor.set_input_channels(track, channels);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_follow_the_level() {
        let starts = |db: f32, start: &str| {
            let text = about_level(10f32.powf(db / 20.0)).text;
            assert!(text.starts_with(start), "{db} дБ: {text}");
        };
        starts(-200.0, "Скажите");
        starts(-61.0, "Скажите");
        starts(-50.0, "Тихо");
        starts(-25.0, "Тихо");
        starts(-23.0, "Уровень хороший");
        starts(-12.0, "Уровень хороший");
        starts(-4.0, "Уровень хороший");
        starts(-2.0, "Почти перегруз");
        starts(0.0, "Перегруз");
        starts(3.0, "Перегруз");
    }
}
