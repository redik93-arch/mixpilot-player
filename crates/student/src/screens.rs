//! Экраны окна ученика: связь с программой, выбор режима, стартовый экран дома и стенда,
//! подсказки и транспорт урока, конец урока. Экраны ничего не меняют сами: что сделал человек,
//! они складывают в список действий, а выполняет его окно.

use crate::app::{Action, LessonList, StudentApp};
use crate::model::{CheckStatus, Session, Setting, Status};
use crate::prefs::StartState;
use crate::timeline::mmss;
use crate::{account, courses, journal, media, report, rf, stand, steps, tablet};
use egui::{
    vec2, Align, Button, Color32, Label, Layout, Rect, Response, RichText, Role, Sense, Stroke, StrokeKind,
    Ui, UiBuilder, WidgetInfo,
};
use mixpilot_ui::icons::{self, Icon};
use mixpilot_ui::theme;

/// Кнопка транспорта.
const TRANSPORT_BUTTON: egui::Vec2 = egui::Vec2::new(40.0, 32.0);

/// Режим на карточке первого экрана: курс, название, что это.
fn mode_card_text(mode: &str, editor_app: Option<&str>) -> (&'static str, &'static str, &'static str) {
    match (mode, editor_app) {
        ("stand", _) => (
            "Звукооператор",
            "Со стендом",
            "Пульт Ui24R по сети, записи идут в него с компьютера через USB.",
        ),
        ("home", _) => (
            "Звукооператор",
            "Дома, без пульта",
            "Пульт в окне MixPilot или на планшете, звук — в колонки или наушники компьютера.",
        ),
        ("editor", Some("native")) => (
            "Звукоредактор",
            "Монтаж, запись и сведение",
            "В MixPilot Studio: задание, проверки и подсказки прямо в окне редактора.",
        ),
        ("editor", _) => (
            "Звукоредактор",
            "Монтаж, запись и сведение в REAPER",
            "Работаешь в самом REAPER: MixPilot видит проект, проверяет результат и подсказывает.",
        ),
        _ => ("", "Другой режим", ""),
    }
}

/// Режим словами: «Сегодня: дома, без пульта».
fn mode_title(mode: &str) -> &str {
    match mode {
        "stand" => "со стендом Ui24R",
        "home" => "дома, без пульта",
        "editor" => "звукоредактор",
        "mock" => "пробный режим",
        other => other,
    }
}

/// Колонка посередине окна, с прокруткой, если не помещается по высоте.
pub(crate) fn centered(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui)) {
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let room = ui.available_width();
            let width = width.min(room - 32.0).max(200.0);
            let margin = ((room - width) / 2.0).max(16.0);
            ui.add_space(28.0);
            ui.horizontal(|ui| {
                ui.add_space(margin);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    add(ui);
                });
            });
            ui.add_space(28.0);
        });
}

pub(crate) fn title(ui: &mut Ui) {
    ui.label(RichText::new("MixPilot").font(theme::strong(32.0)));
    ui.add_space(2.0);
}

pub(crate) fn muted(ui: &mut Ui, text: impl Into<String>) -> Response {
    ui.label(RichText::new(text.into()).color(theme::text_dim()))
}

pub(crate) fn small(ui: &mut Ui, text: impl Into<String>) -> Response {
    let size = theme::body_size(ui.style()) - 1.5;
    ui.add(Label::new(RichText::new(text.into()).color(theme::text_faint()).size(size)).wrap())
}

/// Мелкий текст своего цвета: предупреждение, ошибка, «сдано».
pub(crate) fn tinted(ui: &mut Ui, text: impl Into<String>, color: Color32) -> Response {
    let size = theme::body_size(ui.style()) - 1.5;
    ui.add(Label::new(RichText::new(text.into()).color(color).size(size)).wrap())
}

/// Прокрутка внутри окна поверх экрана: не выше окна программы без `margin` точек. Высоту задаём
/// и снизу, иначе egui в первом кадре меряет её от середины экрана, и окно остаётся низким.
pub(crate) fn dialog_scroll(ctx: &egui::Context, margin: f32) -> egui::ScrollArea {
    let height = (ctx.content_rect().height() - margin).max(160.0);
    egui::ScrollArea::vertical()
        .max_height(height)
        .min_scrolled_height(height)
}

/// Слово при числе: 1 устройство, 2 устройства, 5 устройств.
pub(crate) fn plural<'a>(n: u32, one: &'a str, few: &'a str, many: &'a str) -> &'a str {
    let (a, b) = (n % 10, n % 100);
    if a == 1 && b != 11 {
        one
    } else if (2..=4).contains(&a) && !(12..=14).contains(&b) {
        few
    } else {
        many
    }
}

/// Главная кнопка экрана: залита акцентом, как главные кнопки MChat.
pub(crate) fn primary(text: impl Into<String>) -> Button<'static> {
    theme::primary_button(text.into())
}

/// Плашка с подсказкой или предупреждением. Цвет каймы говорит, о чём она: акцент — подсказка,
/// жёлтый — внимание, красный — ошибка; подложка той же краски, но мягкая.
pub(crate) fn notice(ui: &mut Ui, edge: Color32, add: impl FnOnce(&mut Ui)) {
    let (fill, line) = if edge == theme::error() {
        (theme::bad_fill(), theme::bad_edge())
    } else if edge == theme::warning() {
        (theme::warn_fill(), theme::warn_edge())
    } else if edge == theme::ok() {
        (theme::ok_fill(), theme::ok_edge())
    } else {
        (theme::info_fill(), theme::info_edge())
    };
    theme::notice_frame(fill, line).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
}

/// Связи с программой ещё нет или она только что появилась.
pub(crate) fn connecting(ui: &mut Ui, connected: bool, starting: bool) {
    centered(ui, 520.0, |ui| {
        title(ui);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(if connected {
                "Получаем состояние программы…"
            } else if starting {
                "Запускаю программу MixPilot…"
            } else {
                "Связываемся с программой MixPilot…"
            });
        });
        ui.add_space(6.0);
        if starting {
            muted(ui, "Обычно это несколько секунд: окно подключится само.");
        } else if !connected {
            muted(
                ui,
                "Если MixPilot не запущен, запусти его с ярлыка на рабочем столе: окно подключится само.",
            );
        }
    });
}

/// Цвет курса на карточке первого экрана: у курса «Звукоредактор» — зелёный, у радиосистем —
/// рыжий, у звукооператора — акцент. Им написан курс над названием и точка перед ним.
#[derive(Debug, Clone, Copy)]
enum Tint {
    Plain,
    Editor,
    Rf,
}

impl Tint {
    fn of(mode: &str) -> Tint {
        if mode == "editor" {
            Tint::Editor
        } else {
            Tint::Plain
        }
    }

    fn color(self) -> Color32 {
        match self {
            Tint::Plain => theme::accent(),
            Tint::Editor => theme::ok(),
            Tint::Rf => theme::warning(),
        }
    }
}

/// Выбор на первом экране: подпись, какая это настройка программы и два варианта — значение,
/// название, пояснение. Слова те же, что у выборов первого экрана страницы ученика
/// (`StandPlayerChoice`, `HomeSoundChoice`, `EditorAppChoice` программы MixPilot); где страница
/// говорит о браузере, а дело в окне, сказано про окно.
struct Choice {
    legend: &'static str,
    setting: Setting,
    options: [(&'static str, &'static str, &'static str); 2],
}

const STAND_PLAYER: Choice = Choice {
    legend: "На стенде записи играет",
    setting: Setting::StandPlayer,
    options: [
        (
            "native",
            "Свой плеер MixPilot, без REAPER",
            "записи идут прямо в USB пульта, REAPER не запускается. Проверочный срок: если что-то не \
             так, верни REAPER здесь же",
        ),
        ("reaper", "REAPER", "как раньше: MixPilot запускает REAPER сам"),
    ],
};

const HOME_SOUND: Choice = Choice {
    legend: "Дома звук считает",
    setting: Setting::HomeSound,
    options: [
        (
            "native",
            "Своя программа MixPilot",
            "стемы, пульт и эффекты считает та же программа, что играет записи на стенде; окно только \
             показывает урок. Проверочный срок: если звук не тот, верни браузер здесь же",
        ),
        ("browser", "Браузер", "как раньше: звук считает страница ученика"),
    ],
};

const EDITOR_APP: Choice = Choice {
    legend: "В курсе «Звукоредактор» работаем",
    setting: Setting::EditorApp,
    options: [
        (
            "native",
            "В MixPilot Studio",
            "свой редактор MixPilot: задание, проверки и подсказки прямо в его окне, REAPER не нужен. \
             Проверочный срок: если что-то не так, верни REAPER здесь же",
        ),
        (
            "reaper",
            "В REAPER",
            "как раньше: MixPilot запускает REAPER и следит за проектом",
        ),
    ],
};

/// Группа выборов с заголовком, как `<fieldset>` с `<legend>` на странице ученика: белая плитка,
/// заголовок полужирным сверху, под ним выборы.
pub(crate) fn fieldset(ui: &mut Ui, legend: &str, add: impl FnOnce(&mut Ui)) {
    let size = theme::body_size(ui.style());
    theme::tile_frame()
        .inner_margin(egui::Margin::symmetric(18, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(legend).font(theme::strong(size)));
            ui.add_space(4.0);
            add(ui);
        });
}

/// Выбор на первом экране: кружок с названием и пояснение под ним, как `<label class="radio">`
/// страницы; щелчок по пояснению тоже выбирает. Выбранное видно сразу, пока программа его
/// сохраняет.
fn choice(app: &StudentApp, ui: &mut Ui, choice: &Choice, actions: &mut Vec<Action>) {
    let shown = app.shown(choice.setting);
    let enabled = app.connected && !app.saving;
    let size = theme::body_size(ui.style());
    ui.label(RichText::new(choice.legend).font(theme::strong(size)));
    ui.add_space(2.0);
    {
        ui.add_enabled_ui(enabled, |ui| {
            let indent = (ui.spacing().icon_width + ui.spacing().icon_spacing).round() as i8;
            let size = theme::body_size(ui.style()) - 1.5;
            for (k, (value, name, text)) in choice.options.iter().enumerate() {
                if k > 0 {
                    ui.add_space(4.0);
                }
                let checked = shown == Some(*value);
                // пояснение — сразу под названием, как `<small>` в `<label>` страницы
                let spacing = ui.spacing().item_spacing.y;
                ui.spacing_mut().item_spacing.y = 1.0;
                let radio = theme::radio(ui, checked, *name);
                ui.spacing_mut().item_spacing.y = spacing;
                let note = egui::Frame::NONE
                    .inner_margin(egui::Margin {
                        left: indent,
                        right: 0,
                        top: 0,
                        bottom: 0,
                    })
                    .show(ui, |ui| {
                        ui.add(
                            Label::new(RichText::new(*text).color(theme::text_faint()).size(size))
                                .wrap()
                                .selectable(false)
                                .sense(Sense::click()),
                        )
                    })
                    .inner;
                if (radio.clicked() || note.clicked()) && !checked {
                    actions.push(Action::Setting(choice.setting, (*value).to_string()));
                }
            }
        });
    }
}

/// Маленький треугольник: вниз (раскрыть список) или вправо (раскрыть раздел). В шрифтах окна
/// таких знаков нет, поэтому он рисуется.
pub(crate) fn triangle(painter: &egui::Painter, center: egui::Pos2, down: bool, color: Color32) {
    let r = 3.6;
    let points = if down {
        vec![
            center + vec2(-r, -r * 0.55),
            center + vec2(r, -r * 0.55),
            center + vec2(0.0, r * 0.75),
        ]
    } else {
        vec![
            center + vec2(-r * 0.55, -r),
            center + vec2(-r * 0.55, r),
            center + vec2(r * 0.75, 0.0),
        ]
    };
    painter.add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
}

/// Шире этого содержимое экрана делится на две колонки (окно шире 1100 точек).
pub(crate) const TWO_COLUMNS: f32 = 1000.0;
/// Промежуток между колонками и плитками.
pub(crate) const GAP: f32 = 16.0;
/// Заголовок плитки.
pub(crate) const TILE_TITLE: f32 = 16.0;
/// Заголовок экрана.
pub(crate) const SCREEN_TITLE: f32 = 25.0;
/// Шире этого содержимое экрана не растягивается и стоит посередине.
const PAGE_MOST: f32 = 1400.0;

/// Экран во всю ширину окна: поля по краям, прокрутка по высоте.
pub(crate) fn page(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let room = ui.available_width();
            let margin = if room >= TWO_COLUMNS + 48.0 { 24.0 } else { 16.0 };
            let width = (room - 2.0 * margin).clamp(200.0, PAGE_MOST);
            let left = ((room - width) / 2.0).max(margin).floor();
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.add_space(left);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    add(ui);
                });
            });
            ui.add_space(20.0);
        });
}

/// Две колонки: левая занимает `share` ширины, правая — остальное. `add(ui, 0)` рисует левую,
/// `add(ui, 1)` — правую. В узком окне колонок нет: левая часть идёт над правой.
pub(crate) fn columns(ui: &mut Ui, share: f32, mut add: impl FnMut(&mut Ui, usize)) {
    let width = ui.available_width();
    if width < TWO_COLUMNS {
        // плитки сами отступают после себя: между частями лишнего места не нужно
        add(ui, 0);
        add(ui, 1);
        return;
    }
    let left = ((width - GAP) * share).floor();
    let right = width - GAP - left;
    ui.horizontal_top(|ui| {
        let spacing = ui.spacing().item_spacing.x;
        ui.spacing_mut().item_spacing.x = GAP;
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.x = spacing;
            ui.set_width(left);
            add(ui, 0);
        });
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.x = spacing;
            ui.set_width(right);
            add(ui, 1);
        });
    });
}

/// Плитка с заголовком: белая карточка на «земле», заголовок полужирным, под ним содержимое.
pub(crate) fn tile<R>(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let inner = theme::tile_frame()
        .inner_margin(egui::Margin::symmetric(18, 16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if !title.is_empty() {
                ui.label(RichText::new(title).font(theme::strong(TILE_TITLE)));
                ui.add_space(2.0);
            }
            add(ui)
        })
        .inner;
    ui.add_space(GAP - ui.spacing().item_spacing.y);
    inner
}

/// Плитка своего цвета: жёлтая «Записи уроков», красная ошибка.
pub(crate) fn tinted_tile<R>(ui: &mut Ui, edge: Color32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let (fill, line) = if edge == theme::error() {
        (theme::bad_fill(), theme::bad_edge())
    } else if edge == theme::warning() {
        (theme::warn_fill(), theme::warn_edge())
    } else if edge == theme::ok() {
        (theme::ok_fill(), theme::ok_edge())
    } else {
        (theme::info_fill(), theme::info_edge())
    };
    let inner = egui::Frame::NONE
        .fill(fill)
        .stroke(Stroke::new(1.0, line))
        .corner_radius(theme::RADIUS_CARD)
        .inner_margin(egui::Margin::symmetric(18, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner;
    ui.add_space(GAP - ui.spacing().item_spacing.y);
    inner
}

/// Заголовок экрана в одну строку: крупное название и пояснение рядом с ним.
pub(crate) fn screen_head(ui: &mut Ui, title: &str, note: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        ui.add(Label::new(RichText::new(title).font(theme::heavy(SCREEN_TITLE))).selectable(false));
        if !note.is_empty() {
            // пояснение — по нижнему краю заголовка
            ui.with_layout(Layout::left_to_right(Align::Max), |ui| {
                ui.add_space(0.0);
                ui.add(Label::new(RichText::new(note).color(theme::text_dim())).selectable(false));
            });
        }
    });
    ui.add_space(10.0);
}

/// Выбор из двух-трёх слов кнопками в одной рамке, как переключатели MChat: выбранное залито
/// акцентом. `true` — выбор поменялся.
pub(crate) fn segmented<T: PartialEq + Copy>(
    ui: &mut Ui,
    value: &mut T,
    options: &[(T, &str)],
    enabled: bool,
) -> bool {
    let mut changed = false;
    egui::Frame::NONE
        .fill(theme::field())
        .stroke(Stroke::new(1.0, theme::field_edge()))
        .corner_radius(theme::RADIUS)
        .inner_margin(egui::Margin::same(2))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            // высота переключателя своя, а не строки, в которой он стоит
            ui.spacing_mut().interact_size.y = 26.0;
            ui.horizontal(|ui| {
                for (option, text) in options {
                    let on = *value == *option;
                    let label = if on {
                        RichText::new(*text).color(theme::on_accent())
                    } else {
                        RichText::new(*text)
                    };
                    let button = Button::new(label)
                        .fill(if on { theme::accent() } else { Color32::TRANSPARENT })
                        .stroke(Stroke::NONE)
                        .corner_radius(theme::RADIUS - 2)
                        .min_size(vec2(64.0, 26.0));
                    let response = ui.add_enabled(enabled, button);
                    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, enabled, on, *text));
                    if response.clicked() && !on {
                        *value = *option;
                        changed = true;
                    }
                }
            });
        });
    changed
}

/// Значок режима на его карточке.
#[derive(Clone, Copy)]
enum ModeIcon {
    Console,
    House,
    Wave,
    Antenna,
}

/// Нарисовать значок режима в квадрате `rect` (рисунок задан в квадрате 70×70).
fn paint_mode_icon(painter: &egui::Painter, rect: Rect, icon: ModeIcon, color: Color32) {
    let k = rect.width() / 70.0;
    let p = |x: f32, y: f32| rect.min + vec2(x * k, y * k);
    let stroke = Stroke::new(3.0 * k, color);
    let line = |points: &[(f32, f32)]| {
        painter.add(egui::Shape::line(
            points.iter().map(|&(x, y)| p(x, y)).collect(),
            stroke,
        ));
    };
    let arc = |cx: f32, cy: f32, r: f32, from: f32, to: f32| {
        let points: Vec<egui::Pos2> = (0..=16)
            .map(|i| {
                let a = (from + (to - from) * i as f32 / 16.0).to_radians();
                p(cx + r * a.cos(), cy + r * a.sin())
            })
            .collect();
        painter.add(egui::Shape::line(points, stroke));
    };
    match icon {
        ModeIcon::Console => {
            painter.rect_stroke(
                Rect::from_min_max(p(6.0, 14.0), p(64.0, 56.0)),
                6.0 * k,
                stroke,
                StrokeKind::Middle,
            );
            for (x, knob) in [(18.0, 38.5), (30.0, 30.5), (42.0, 42.5), (54.0, 33.5)] {
                line(&[(x, 24.0), (x, 46.0)]);
                painter.rect_filled(
                    Rect::from_center_size(p(x, knob), vec2(9.0 * k, 5.5 * k)),
                    1.5 * k,
                    color,
                );
            }
        }
        ModeIcon::House => {
            line(&[(10.0, 32.0), (35.0, 12.0), (60.0, 32.0)]);
            line(&[(16.0, 28.0), (16.0, 56.0), (54.0, 56.0), (54.0, 28.0)]);
            line(&[(29.0, 56.0), (29.0, 42.0), (41.0, 42.0), (41.0, 56.0)]);
        }
        ModeIcon::Wave => {
            line(&[(8.0, 35.0), (12.0, 35.0)]);
            for (x, half) in [
                (16.0, 10.0),
                (22.0, 17.0),
                (28.0, 7.0),
                (34.0, 23.0),
                (40.0, 13.0),
                (46.0, 5.0),
                (52.0, 15.0),
                (58.0, 2.0),
            ] {
                line(&[(x, 35.0 - half), (x, 35.0 + half)]);
            }
        }
        ModeIcon::Antenna => {
            line(&[(35.0, 34.0), (35.0, 60.0)]);
            painter.circle_filled(p(35.0, 30.0), 4.0 * k, color);
            arc(35.0, 30.0, 15.0, 135.0, 225.0);
            arc(35.0, 30.0, 15.0, -45.0, 45.0);
            arc(35.0, 30.0, 26.0, 136.0, 224.0);
            arc(35.0, 30.0, 26.0, -44.0, 44.0);
        }
    }
}

/// Режим на первом экране: курс, название, пояснение, цвет и значок.
struct ModeCard {
    /// Что выбирает карточка: режим программы или тренажёр радиосистем (`None`).
    mode: Option<String>,
    course: &'static str,
    name: &'static str,
    text: &'static str,
    tint: Tint,
    icon: ModeIcon,
}

/// Карточка режима: курс мелкими заглавными, название, пояснение, «Выбрать →» внизу и значок
/// справа. Нажимается вся карточка. Режим прошлого раза обведён и подписан «в прошлый раз».
fn mode_card(ui: &mut Ui, card: &ModeCard, last: bool, enabled: bool, height: f32) -> bool {
    let wide = ui.available_width() >= 420.0;
    let icon_side = if wide { 112.0 } else { 72.0 };
    let margin = egui::Margin::symmetric(22, 18);
    let response = ui
        .add_enabled_ui(enabled, |ui| {
            ui.scope_builder(UiBuilder::new().sense(Sense::click()), |ui| {
                let hovered = ui.response().hovered() && enabled;
                let mut frame = theme::card_frame(hovered).inner_margin(margin);
                if last {
                    frame = frame.stroke(Stroke::new(2.0, theme::accent()));
                }
                frame.show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let inner_height = height - f32::from(margin.top + margin.bottom);
                    let text_width = ui.available_width() - icon_side - 20.0;
                    let top = ui.cursor().top();
                    ui.vertical(|ui| {
                        ui.set_width(text_width);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 7.0;
                            let (dot, _) = ui.allocate_exact_size(vec2(7.0, 7.0), Sense::hover());
                            ui.painter().circle_filled(dot.center(), 3.5, card.tint.color());
                            ui.add(
                                Label::new(
                                    RichText::new(card.course.to_uppercase())
                                        .color(card.tint.color())
                                        .size(11.5)
                                        .extra_letter_spacing(0.8),
                                )
                                .selectable(false),
                            );
                        });
                        ui.add_space(4.0);
                        ui.add(
                            Label::new(RichText::new(card.name).font(theme::strong(21.0)))
                                .wrap()
                                .selectable(false),
                        );
                        ui.add(
                            Label::new(RichText::new(card.text).color(theme::text_dim()).size(14.0))
                                .wrap()
                                .selectable(false),
                        );
                    });
                    // «Выбрать →» — у нижнего края карточки
                    let used = ui.cursor().top() - top;
                    ui.add_space((inner_height - used - 22.0).max(8.0));
                    ui.add(
                        Label::new(
                            RichText::new("Выбрать →")
                                .font(theme::strong(14.0))
                                .color(theme::accent()),
                        )
                        .selectable(false),
                    );
                });
            })
            .response
        })
        .inner;
    // значок — посередине правого края, подпись «в прошлый раз» — над ним
    let rect = response.rect;
    let painter = ui.painter();
    let icon = Rect::from_min_size(
        egui::pos2(
            rect.right() - f32::from(margin.right) - icon_side,
            rect.center().y - icon_side / 2.0 + if last { 8.0 } else { 0.0 },
        ),
        vec2(icon_side, icon_side),
    );
    painter.rect_filled(icon, icon_side * 0.2, theme::accent_tint());
    paint_mode_icon(painter, icon.shrink(icon_side * 0.2), card.icon, theme::accent());
    if last {
        let galley = painter.layout_no_wrap(
            "в прошлый раз".to_string(),
            egui::FontId::proportional(12.0),
            theme::accent(),
        );
        let chip = Rect::from_min_size(
            egui::pos2(rect.right() - 16.0 - galley.size().x - 20.0, rect.top() + 12.0),
            vec2(galley.size().x + 20.0, galley.size().y + 4.0),
        );
        painter.rect_filled(chip, 999.0, theme::accent_tint());
        painter.galley(chip.min + vec2(10.0, 2.0), galley, theme::accent());
    }
    let label = format!("{}: {}", card.course, card.name);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, &label));
    enabled && response.clicked()
}

/// Карточки режимов, какие поставлены, и тренажёр радиосистем.
fn mode_cards(status: &Status, editor_app: Option<&str>) -> Vec<ModeCard> {
    let modes = if status.modes.is_empty() {
        vec!["stand".to_string(), "home".to_string()]
    } else {
        status.modes.clone()
    };
    let mut cards: Vec<ModeCard> = modes
        .iter()
        .map(|mode| {
            let (course, name, text) = mode_card_text(mode, editor_app);
            let icon = match mode.as_str() {
                "stand" => ModeIcon::Console,
                "home" => ModeIcon::House,
                _ => ModeIcon::Wave,
            };
            ModeCard {
                mode: Some(mode.clone()),
                course,
                name,
                text,
                tint: Tint::of(mode),
                icon,
            }
        })
        .collect();
    // тренажёр радиосистем — свой экран окна
    cards.push(ModeCard {
        mode: None,
        course: "Радиосистемы",
        name: "Настройка радиомикрофонов",
        text: "Sennheiser ew 500 G3: базы, передатчики, антенны в зале и звук.",
        tint: Tint::Rf,
        icon: ModeIcon::Antenna,
    });
    cards
}

/// Режим занятий ещё не выбран: первый экран. Режимы и тренажёр радиосистем — карточками в два
/// столбца, под ними задания из курсов и свёрнутое «Дополнительно» с выборами проверочного срока.
pub(crate) fn mode_picker(app: &StudentApp, ui: &mut Ui, status: &Status, actions: &mut Vec<Action>) {
    page(ui, |ui| {
        journal::notice_box(app, ui, actions);
        ui.add(
            Label::new(RichText::new("Как занимаемся сегодня?").font(theme::heavy(SCREEN_TITLE + 1.0)))
                .selectable(false),
        );
        muted(
            ui,
            "Выбор запоминается. Сменить режим можно щелчком по нему в верхней строке.",
        );
        ui.add_space(12.0);
        let enabled = app.connected && !app.saving;
        let cards = mode_cards(status, app.shown(Setting::EditorApp));
        let width = ui.available_width();
        let two = width >= 760.0;
        // две строки карточек помещаются в окно 1280×720 вместе с «Дополнительно»
        let room = ui.ctx().content_rect().height();
        let height = if two {
            ((room - 330.0) / 2.0).clamp(150.0, 214.0)
        } else {
            140.0
        };
        let last = app.last_mode.as_deref();
        let mut picked: Option<&ModeCard> = None;
        for row in cards.chunks(if two { 2 } else { 1 }) {
            ui.horizontal_top(|ui| {
                let spacing = ui.spacing().item_spacing.x;
                ui.spacing_mut().item_spacing.x = GAP;
                let w = if two { (width - GAP) / 2.0 } else { width };
                for card in row {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.x = spacing;
                        ui.set_width(w);
                        let was_last = card.mode.is_some() && card.mode.as_deref() == last;
                        let open = if card.mode.is_some() {
                            enabled
                        } else {
                            app.connected
                        };
                        if mode_card(ui, card, was_last, open, height) {
                            picked = Some(card);
                        }
                    });
                }
            });
            ui.add_space(GAP - ui.spacing().item_spacing.y);
        }
        if let Some(card) = picked {
            match &card.mode {
                Some(mode) => actions.push(Action::PickMode(Some(mode.clone()))),
                None => actions.push(Action::Rf(rf::Call::Open)),
            }
        }
        courses::card(app, ui, None, actions);
        extras(app, ui, status, actions);
        journal::line(app, ui, actions, false);
    });
}

/// «Дополнительно: проверочный срок» под карточками режимов: свёрнутые выборы свой плеер или
/// REAPER на стенде, своя программа или браузер дома, MixPilot Studio или REAPER.
fn extras(app: &StudentApp, ui: &mut Ui, status: &Status, actions: &mut Vec<Action>) {
    let modes = if status.modes.is_empty() {
        vec!["stand".to_string(), "home".to_string()]
    } else {
        status.modes.clone()
    };
    let installed: Vec<&Choice> = [
        ("stand", &STAND_PLAYER),
        ("home", &HOME_SOUND),
        ("editor", &EDITOR_APP),
    ]
    .into_iter()
    .filter(|(mode, _)| modes.iter().any(|m| m == mode))
    .map(|(_, choice)| choice)
    .collect();
    if installed.is_empty() {
        return;
    }
    let id = ui.make_persistent_id("extras-open");
    let mut open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    theme::tile_frame()
        .inner_margin(egui::Margin::symmetric(18, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let response = ui.add(
                    Button::new(
                        RichText::new("     Дополнительно: проверочный срок")
                            .font(theme::strong(theme::body_size(ui.style()))),
                    )
                    .frame_when_inactive(false),
                );
                let at = egui::pos2(response.rect.left() + 13.0, response.rect.center().y);
                triangle(ui.painter(), at, open, theme::text_dim());
                response.widget_info(|| {
                    WidgetInfo::labeled(Role::Button, true, "Дополнительно: проверочный срок")
                });
                if response.clicked() {
                    open = !open;
                    ui.data_mut(|d| d.insert_temp(id, open));
                }
                small(
                    ui,
                    "— свой плеер на стенде, своя программа звука дома, MixPilot Studio вместо REAPER",
                );
            });
            if open {
                ui.add_space(6.0);
                let n = if ui.available_width() >= 900.0 {
                    installed.len()
                } else {
                    1
                };
                if n > 1 {
                    ui.columns(n, |columns| {
                        for (column, choice_set) in columns.iter_mut().zip(&installed) {
                            choice(app, column, choice_set, actions);
                        }
                    });
                } else {
                    for choice_set in &installed {
                        choice(app, ui, choice_set, actions);
                        ui.add_space(6.0);
                    }
                }
            }
        });
    ui.add_space(GAP - ui.spacing().item_spacing.y);
}

/// Урок ведёт страница ученика в браузере: курс «Звукоредактор», а стенд — если ученик попросил.
pub(crate) fn elsewhere(app: &StudentApp, ui: &mut Ui, status: &Status, actions: &mut Vec<Action>) {
    centered(ui, 560.0, |ui| {
        title(ui);
        let mode = status.mode.as_deref().unwrap_or("");
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            muted(ui, "Сегодня: ");
            ui.label(RichText::new(mode_title(mode)).font(theme::strong(14.0)));
        });
        ui.add_space(10.0);
        let why = if status.editor {
            "По твоей просьбе курс «Звукоредактор» на этот раз ведёт страница ученика в браузере: там всё как \
             раньше. В следующий запуск MixPilot снова откроет курс в своём окне."
        } else {
            "По твоей просьбе стенд на этот раз ведёт страница ученика в браузере: там всё как раньше. В \
             следующий запуск MixPilot снова откроет урок стенда в своём окне."
        };
        ui.add(Label::new(why).wrap());
        ui.add_space(10.0);
        let handoff = &app.handoff;
        if handoff.waiting() {
            // окно попросило программу открыть страницу и закроется, когда она подключится
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Открываю страницу ученика в браузере…");
            });
            muted(ui, "Это окно закроется само, когда страница откроется.");
        } else {
            if let Some(Err(why)) = &handoff.answer {
                tinted(ui, format!("Страница сама не открылась: {why}"), theme::warning());
                ui.add_space(6.0);
            } else if handoff.asked.is_some() {
                muted(ui, "Страница так и не открылась сама — открой её кнопкой.");
                ui.add_space(6.0);
            }
            if ui
                .add_enabled(app.connected, primary("Открыть страницу в браузере"))
                .clicked()
            {
                actions.push(Action::Open("/".into()));
            }
        }
        let lesson_on = app.session.as_ref().is_some_and(Session::running);
        if status.modes.len() > 1 && !lesson_on {
            ui.add_space(8.0);
            if ui
                .add_enabled(app.connected && !app.saving, egui::Link::new("Сменить режим"))
                .clicked()
            {
                actions.push(Action::PickMode(None));
            }
        }
    });
}

/// Стартовый экран дома и на стенде. Слева то, ради чего пришли: «Урок» и задания из курсов MChat.
/// Справа то, что настраивают один раз: ученик, звук или стенд, планшет, записи уроков, проверка.
/// В узком окне — одной колонкой в том же порядке.
pub(crate) fn start(app: &mut StudentApp, ui: &mut Ui, status: &Status, actions: &mut Vec<Action>) {
    let gate = status.sign_in().cloned();
    page(ui, |ui| {
        journal::notice_box(app, ui, actions);
        screen_head(
            ui,
            "MixPilot",
            "Тренажёр звукорежиссёра: урок идёт без остановок, разбор в конце",
        );
        columns(ui, 0.6, |ui, column| {
            if column == 0 {
                lesson_tile(app, ui, status, gate.is_some(), actions);
                spaced(ui, |ui| courses::card(app, ui, Some("operator"), actions));
            } else {
                match &gate {
                    Some(account) => spaced(ui, |ui| account::panel(app, ui, account, actions)),
                    None => tile(ui, "Ученик", |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut app.form.student)
                                .hint_text("Имя")
                                .desired_width(f32::INFINITY),
                        );
                    }),
                }
                if status.home {
                    sound_tile(app, ui, status, actions);
                    tile(ui, "Планшет", |ui| tablet::block(app, ui, status, actions));
                } else if status.mode.as_deref() == Some("stand") {
                    // строки стенда — только у настоящего стенда, не в пробном режиме
                    tile(ui, "Стенд", |ui| stand::lines(app, ui, status, actions));
                }
                media_tile(app, ui, actions);
                tools(app, ui, status, actions);
            }
        });
    });
}

/// Нарисовать часть экрана и, если она что-то нарисовала, отступить до следующей плитки.
fn spaced(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let before = ui.cursor().top();
    add(ui);
    if ui.cursor().top() > before + 1.0 {
        ui.add_space(GAP - ui.spacing().item_spacing.y);
    }
}

/// Плитка «Урок»: какой урок, с чего начинает пульт и крупная «Начать урок».
fn lesson_tile(app: &mut StudentApp, ui: &mut Ui, status: &Status, signed: bool, actions: &mut Vec<Action>) {
    let connected = app.connected;
    let busy = app.busy;
    let saving = app.saving;
    // дома урок идёт только со своей программой звука; на стенде записи играет плеер или REAPER
    let sound_ready = !status.home || app.shown(Setting::HomeSound) == Some("native");
    tile(ui, "Урок", |ui| {
        let list: Vec<_> = app
            .lessons
            .all()
            .iter()
            .filter(|l| l.for_operator())
            .cloned()
            .collect();
        let chosen = list.iter().find(|l| l.id == app.form.lesson).cloned();
        // поле выбора урока — крупное, во всю ширину плитки
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = 34.0;
            ui.spacing_mut().button_padding = vec2(12.0, 7.0);
            match &app.lessons {
                LessonList::Ready(_) if !list.is_empty() => {
                    egui::ComboBox::from_id_salt("lesson")
                        .width(ui.available_width())
                        .selected_text(chosen.as_ref().map(|l| l.title.as_str()).unwrap_or("выбери урок"))
                        .show_ui(ui, |ui| {
                            for lesson in list {
                                if lesson.error.is_some() {
                                    ui.add_enabled(
                                        false,
                                        egui::Button::selectable(
                                            false,
                                            format!("{} — ошибка в уроке", lesson.title),
                                        ),
                                    );
                                } else {
                                    ui.selectable_value(
                                        &mut app.form.lesson,
                                        lesson.id.clone(),
                                        &lesson.title,
                                    );
                                }
                            }
                        });
                }
                LessonList::Ready(_) => {
                    muted(ui, "В этой установке нет уроков звукооператора.");
                }
                LessonList::Loading => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        muted(ui, "Загружаю уроки…");
                    });
                }
                LessonList::Failed(why) => {
                    ui.add(Label::new(RichText::new(why).color(theme::error())).wrap());
                }
                LessonList::Unknown => {
                    muted(ui, "Уроки появятся, когда будет связь с программой.");
                }
            }
        });
        if let Some(error) = chosen.as_ref().and_then(|l| l.error.as_deref()) {
            ui.add(Label::new(RichText::new(error).color(theme::error()).monospace()).wrap());
        }
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            // строка высотой с переключатель: подписи стоят по его середине
            ui.spacing_mut().interact_size.y = 32.0;
            ui.label(RichText::new("Пульт при старте").font(theme::strong(theme::body_size(ui.style()))));
            segmented(
                ui,
                &mut app.form.start_state,
                &[(StartState::Preset, "С нуля"), (StartState::Keep, "Как есть")],
                true,
            );
            small(
                ui,
                match app.form.start_state {
                    StartState::Preset => "всё закрыто и на нуле, обработка выключена",
                    StartState::Keep => "продолжить с тем, что сейчас на пульте",
                },
            );
        });
        ui.add_space(10.0);
        let name = app.student_name();
        let ready = connected
            && !busy
            && !saving
            && sound_ready
            && !name.is_empty()
            && chosen.as_ref().is_some_and(|l| l.error.is_none());
        let text = if busy {
            "Открываем проект…"
        } else if signed && name.is_empty() {
            "Сначала войди через MChat"
        } else {
            "Начать урок"
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            let button = theme::primary_button(RichText::new(text).font(theme::strong(15.0)))
                .min_size(vec2(170.0, 40.0));
            if ui.add_enabled(ready, button).clicked() {
                actions.push(Action::Start);
            }
            small(ui, "Музыка не пойдёт сама: подготовь пульт и нажми ▶ или пробел.");
        });
    });
}

/// Плитка «Звук» дома: кто считает звук и на каком устройстве.
fn sound_tile(app: &StudentApp, ui: &mut Ui, status: &Status, actions: &mut Vec<Action>) {
    let native = app.shown(Setting::HomeSound) == Some("native");
    let enabled = app.connected && !app.saving;
    tile(ui, "Звук", |ui| {
        if !native {
            ui.add(
                Label::new(
                    RichText::new(
                        "Звук сейчас считает браузер. Окну нужна своя программа звука MixPilot — та же, что \
                         играет записи на стенде.",
                    )
                    .color(theme::warning()),
                )
                .wrap(),
            );
            ui.add_space(6.0);
            if ui
                .add_enabled(enabled, primary("Считать своей программой"))
                .clicked()
            {
                actions.push(Action::Setting(Setting::HomeSound, "native".into()));
            }
            return;
        }
        let audio = status.audio.as_ref();
        let device = audio
            .and_then(|a| a.device.clone())
            .map(|d| format!(" · {d}"))
            .unwrap_or_default();
        let problem = audio.and_then(|a| a.problem.clone());
        let color = if problem.is_some() || !status.player {
            theme::warning()
        } else {
            theme::ok()
        };
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let (dot, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 4.0, color);
            ui.label(format!("Своя программа MixPilot{device}"));
        });
        if let Some(problem) = problem {
            ui.add(Label::new(RichText::new(problem).color(theme::warning())).wrap());
        }
    });
}

/// Плитка «Записи уроков», когда их надо скачать: сколько не хватает и «Скачать».
fn media_tile(app: &StudentApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    let Some(media) = media::wanted(app) else {
        return;
    };
    let (line, button) = media::summary(media);
    let edge = if media.phase == "error" {
        theme::error()
    } else {
        theme::warning()
    };
    tinted_tile(ui, edge, |ui| {
        egui::containers::Sides::new().shrink_left().show(
            ui,
            |ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Записи уроков").font(theme::strong(TILE_TITLE - 1.0)));
                    small(ui, line);
                });
            },
            |ui| {
                if ui.add_enabled(app.connected, Button::new(button)).clicked() {
                    actions.push(Action::MediaDialog(true));
                }
            },
        );
    });
}

/// Под плитками справа: проверка компьютера или стенда, тренажёр радиосистем, строки о странице в
/// браузере и журнале работы.
fn tools(app: &StudentApp, ui: &mut Ui, status: &Status, actions: &mut Vec<Action>) {
    let (label, checks) = if status.home {
        (
            "Проверить компьютер",
            "пульт, своя программа звука, устройство вывода, уроки, видео — до 20 секунд",
        )
    } else if status.own_player() {
        (
            "Проверить стенд",
            "пульт, плеер, звуковая карта, уроки, видео — до 20 секунд",
        )
    } else {
        ("Проверить стенд", "пульт, Reaper, уроки, видео — до 15 секунд")
    };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        if ui
            .add_enabled(
                app.connected && !app.busy,
                Button::new(label).min_size(vec2(0.0, 30.0)),
            )
            .on_hover_text(checks)
            .clicked()
        {
            actions.push(Action::OpenCheck);
        }
        if ui
            .add_enabled(
                app.connected,
                egui::Link::new("Радиосистемы — тренажёр радиомикрофонов"),
            )
            .on_hover_text("тренажёр настройки радиомикрофонов Sennheiser ew 500 G3")
            .clicked()
        {
            actions.push(Action::Rf(rf::Call::Open));
        }
    });
    if status.mode.as_deref() == Some("stand") {
        ui.add_space(6.0);
        stand::browser_line(app, ui, actions);
    }
    ui.add_space(6.0);
    journal::line(app, ui, actions, false);
}

/// Подсказки над полосой урока: до первого старта и когда запись доиграла.
pub(crate) fn lesson_hints(app: &StudentApp, ui: &mut Ui, session: &Session, actions: &mut Vec<Action>) {
    if !session.ever_played && !app.playing() {
        notice(ui, theme::accent(), |ui| {
            let head = if session.start_applied {
                "Пульт в стартовом состоянии."
            } else {
                "Пульт оставлен как есть."
            };
            ui.label(RichText::new(head).font(theme::strong(14.0)));
            if !app.home() {
                // стенд: пульт — настоящий Ui24R, его готовят на нём самом
                ui.add(
                    Label::new(
                        "Подготовь его и нажми «Старт» или пробел. Проверки считаются только пока играет \
                         музыка.",
                    )
                    .wrap(),
                );
                ui.add_space(6.0);
                if ui.add(primary("Старт")).clicked() {
                    actions.push(Action::TogglePlay);
                }
                return;
            }
            let closed = if session.start_applied {
                "Все каналы закрыты — без звука. "
            } else {
                ""
            };
            let setup = app.mixer_setup();
            let how = if app.mirror.is_some() && setup.faders && setup.panel {
                "Открывай каналы прямо здесь внизу: сними MUTE, подними фейдер, а щелчок по имени канала \
                 откроет EQ, гейт, компрессор и посылы на эффекты (или на планшете — страница /mixer)"
            } else if app.mirror.is_some() && setup.faders {
                "Открывай каналы прямо здесь внизу (сними MUTE, подними фейдер) или на планшете (страница \
                 /mixer, там же EQ и компрессор)"
            } else {
                "Открывай каналы на пульте — страница /mixer на планшете или во втором окне (там же EQ и \
                 компрессор)"
            };
            ui.add(
                Label::new(format!(
                    "{closed}{how}, потом нажми «Старт» или пробел. Проверки считаются только пока играет \
                     музыка."
                ))
                .wrap(),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.add(primary("Старт")).clicked() {
                    actions.push(Action::TogglePlay);
                }
                if ui.button("Открыть пульт в браузере").clicked() {
                    actions.push(Action::Open("/mixer".into()));
                }
            });
        });
        ui.add_space(10.0);
    }
    if session.at_end {
        notice(ui, theme::marker(), |ui| {
            ui.label(RichText::new("Запись закончилась.").font(theme::strong(14.0)));
            ui.add(
                Label::new(
                    "«Закончить урок» — отчёт; или перемотай назад и пройди фрагмент ещё раз — шаг засчитается \
                     заново.",
                )
                .wrap(),
            );
        });
        ui.add_space(10.0);
    }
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
    painter.rect_filled(rect, 4.0, fill);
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
    response.on_hover_text(hint).clicked()
}

/// Под транспортом и пультом урока, когда урок уже пошёл: где остальной пульт. Дома EQ,
/// компрессор и эффекты — на странице пульта в браузере; на стенде всё, кроме гейна дорожек, —
/// на самом Ui24R.
pub(crate) fn mixer_hint(ui: &mut Ui, mirror: bool, home: bool, panel: bool, actions: &mut Vec<Action>) {
    if !home {
        if mirror {
            ui.add_space(10.0);
            ui.add(
                Label::new(
                    RichText::new(
                        "Пульт урока показывает Ui24R: фейдеры, MUTE, EQ и эффекты — на самом пульте, а здесь \
                         крутится только гейн дорожек записи.",
                    )
                    .color(theme::text_faint()),
                )
                .wrap(),
            );
        }
        return;
    }
    ui.add_space(if mirror { 10.0 } else { 18.0 });
    let text = if mirror && panel {
        "EQ, гейт, компрессор и посылы на эффекты — щелчок по имени канала · пульт на планшете — "
    } else if mirror {
        "EQ, компрессор и эффекты — на странице /mixer · "
    } else {
        "Пульт — страница /mixer на планшете или во втором окне · "
    };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.label(RichText::new(text).color(theme::text_faint()));
        if ui
            .link(RichText::new("открыть пульт в браузере").color(theme::accent()))
            .clicked()
        {
            actions.push(Action::Open("/mixer".into()));
        }
    });
}

/// Транспорт под полосой урока: соседние шаги, старт и стоп, часы, конец урока.
pub(crate) fn transport(app: &StudentApp, ui: &mut Ui, session: &Session, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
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
        ui.add_space(8.0);
        let clock = format!("{} / {}", mmss(app.clock.now()), mmss(session.duration));
        let (rect, _) = ui.allocate_exact_size(vec2(120.0, TRANSPORT_BUTTON.y), Sense::hover());
        ui.painter().rect_filled(rect, 4.0, theme::well());
        ui.painter().rect_stroke(
            rect,
            4.0,
            Stroke::new(1.0, theme::field_edge()),
            StrokeKind::Inside,
        );
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            clock,
            egui::FontId::monospace(14.0),
            theme::text(),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .button("Закончить урок")
                .on_hover_text("Урок закончится, отчёт — по пройденному")
                .clicked()
            {
                actions.push(Action::Finish);
            }
        });
    });
}

/// Урок закончен: итоги проверок, новый урок, что с итогом для MChat и отчёт — что разобрать,
/// проверки по шагам, уровни и пульт в конце урока ([`report`]).
pub(crate) fn finished(app: &StudentApp, ui: &mut Ui, session: &Session, actions: &mut Vec<Action>) {
    let count = |status: CheckStatus| session.checks.iter().filter(|c| c.status == status).count();
    // сводка — только этого отчёта: у прошлого урока она своя
    let summary = app
        .report
        .as_ref()
        .filter(|r| session.report_file.as_ref() == Some(&r.file));
    centered(ui, 720.0, |ui| {
        ui.label(RichText::new("Урок закончен").font(theme::strong(26.0)));
        ui.add_space(4.0);
        muted(ui, format!("{} · {}", session.student, session.lesson_title));
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for (status, word) in [
                (CheckStatus::Ok, "выполнено"),
                (CheckStatus::Fail, "не выполнено"),
                (CheckStatus::Warn, "с замечанием"),
            ] {
                let n = count(status);
                let response = ui
                    .horizontal(|ui| {
                        steps::mark(ui, status);
                        ui.label(
                            RichText::new(n.to_string())
                                .font(theme::strong(20.0))
                                .color(steps::tally_color(status)),
                        );
                    })
                    .response;
                response.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{word}: {n}")));
                ui.add_space(10.0);
            }
            let skipped = count(CheckStatus::Skipped);
            let mut rest = if skipped > 0 {
                format!("{skipped} пропущено, всего проверок {}", session.checks.len())
            } else {
                format!("всего проверок {}", session.checks.len())
            };
            if let Some(changes) = report::changes(summary) {
                rest.push_str(&format!(" · движений на пульте {changes}"));
            }
            muted(ui, rest);
        });
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            if ui.add(primary("Новый урок")).clicked() {
                actions.push(Action::Reset);
            }
            if session.report_file.is_some()
                && ui
                    .button("Отчёт в браузере")
                    .on_hover_text("Тот же отчёт страницей: распечатать или переслать")
                    .clicked()
            {
                actions.push(Action::Open("/api/report/latest".into()));
            }
        });
        if let Some(status) = &app.status {
            ui.add_space(8.0);
            account::result_line(ui, status.result.as_ref(), status.outbox.as_ref());
        }
        ui.add_space(20.0);
        if let Some(file) = report::show(ui, session, summary) {
            actions.push(Action::Theory(file));
        }
        if let Some(file) = &session.report_file {
            ui.add_space(18.0);
            small(ui, format!("Отчёт и лог сохранены: {file}"));
        }
    });
}
