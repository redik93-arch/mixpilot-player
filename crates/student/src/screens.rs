//! Экраны окна ученика: связь с программой, выбор режима, стартовый экран дома и стенда,
//! подсказки и транспорт урока, конец урока. Экраны ничего не меняют сами: что сделал человек,
//! они складывают в список действий, а выполняет его окно.

use crate::app::{Action, LessonList, StudentApp};
use crate::model::{CheckStatus, Session, Setting, Status};
use crate::prefs::StartState;
use crate::timeline::mmss;
use crate::{account, courses, issue, journal, media, report, rf, stand, steps, tablet, update};
use egui::{
    vec2, Align, Button, Color32, Label, Layout, Rect, Response, RichText, Role, Sense, Stroke, StrokeKind,
    Ui, UiBuilder, WidgetInfo,
};
use mixpilot_ui::icons::{self, Icon};
use mixpilot_ui::theme;

/// Кнопка транспорта.
const TRANSPORT_BUTTON: egui::Vec2 = egui::Vec2::new(40.0, 32.0);

/// Ширина первого экрана: как колонка первого экрана страницы ученика.
const MODE_PICKER_WIDTH: f32 = 460.0;

/// Карточки выбора режима: курс, название, что это — те же, что `MODE_CARDS` первого экрана
/// страницы ученика (`Start.tsx` программы MixPilot).
fn mode_card(mode: &str, editor_app: Option<&str>) -> (&'static str, &'static str, &'static str) {
    match (mode, editor_app) {
        ("stand", _) => (
            "Звукооператор",
            "Со стендом",
            "пульт Ui24R по сети, записи идут в него с компьютера через USB",
        ),
        ("home", _) => (
            "Звукооператор",
            "Дома, без пульта",
            "пульт — страница /mixer на планшете или во втором окне, звук идёт в колонки или наушники компьютера",
        ),
        ("editor", Some("native")) => (
            "Звукоредактор",
            "Монтаж, запись и сведение",
            "в MixPilot Studio, своём редакторе MixPilot: задание, проверки и подсказки прямо в его окне",
        ),
        ("editor", _) => (
            "Звукоредактор",
            "Монтаж, запись и сведение в REAPER",
            "работаешь в самом REAPER, приложение видит проект, проверяет результат и подсказывает",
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

/// Огонёк в строке состояния.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Light {
    Ok,
    Warn,
    Bad,
}

/// Огонёк с подписью. Для экранного диктора и тестов — подпись и состояние словами.
fn indicator(ui: &mut Ui, light: Light, text: &str, hint: &str) {
    let (color, word) = match light {
        Light::Ok => (theme::ok(), "в порядке"),
        Light::Warn => (theme::warning(), "внимание"),
        Light::Bad => (theme::error(), "нет"),
    };
    let response = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            let (dot, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 4.0, color);
            ui.label(RichText::new(text).color(theme::text_dim()));
        })
        .response;
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{text}: {word}")));
    response.on_hover_text(hint);
}

/// Строка состояния над экраном: связь, пульт, звук, кто занимается, ошибки, версия.
pub(crate) fn status_bar(app: &StudentApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    // кнопки справа ставятся первыми, а огоньки слева занимают, что осталось, и переносятся на
    // вторую строку, если места мало
    let mut left = Vec::new();
    egui::containers::Sides::new().shrink_left().show(
        ui,
        |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                lights(app, ui, &mut left);
            });
        },
        // справа налево: «Сообщить о проблеме», обновление, записи уроков, точка доступа, версия
        |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            theme_button(app, ui, actions);
            issue::button(ui, actions);
            if app.status.is_some() {
                update::badge(app, ui, actions);
                media::badge(app, ui, actions);
                tablet::badge(app, ui, actions);
            }
            // версия — только если огонькам слева остаётся место
            if let Some(version) = app.status.as_ref().and_then(|s| s.version.as_deref()) {
                if ui.available_width() > 560.0 {
                    ui.label(RichText::new(format!("MixPilot {version}")).color(theme::text_faint()));
                }
            }
        },
    );
    actions.extend(left);
}

/// Кнопка темы окна в строке состояния: значок (половина круга) и меню «Как в системе»,
/// «Светлая», «Тёмная», как «Оформление» в настройках MChat.
fn theme_button(app: &StudentApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    let size = vec2(28.0, ui.spacing().interact_size.y);
    let response = ui
        .add(Button::new("").min_size(size))
        .on_hover_text("Оформление: светлая или тёмная тема, как в MChat");
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Оформление"));
    let c = response.rect.center();
    let r = 6.5;
    let color = theme::text_dim();
    let painter = ui.painter();
    painter.circle_stroke(c, r, Stroke::new(1.4, color));
    // правая половина круга залита: «светлая и тёмная»
    let half: Vec<egui::Pos2> = (0..=16)
        .map(|i| {
            let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * i as f32 / 16.0;
            c + vec2(a.cos(), a.sin()) * r
        })
        .collect();
    painter.add(egui::Shape::convex_polygon(half, color, Stroke::NONE));
    egui::Popup::menu(&response).show(|ui| {
        ui.set_min_width(170.0);
        ui.label(RichText::new("Оформление").font(theme::strong(13.0)));
        let now = app.look.choice();
        for choice in theme::Choice::ALL {
            if ui
                .add(Button::selectable(now == choice, choice.title()))
                .clicked()
                && now != choice
            {
                actions.push(Action::Theme(choice));
            }
        }
        ui.add(
            egui::Label::new(
                RichText::new("общее для MixPilot и MixPilot Studio")
                    .size(11.5)
                    .color(theme::text_faint()),
            )
            .wrap(),
        );
    });
}

/// Левая часть строки состояния: связь, пульт, звук, кто занимается, ошибка.
fn lights(app: &StudentApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    if app.connected {
        indicator(ui, Light::Ok, "связь", "окно на связи с программой MixPilot");
    } else {
        indicator(
            ui,
            Light::Bad,
            "связь",
            "нет связи с программой MixPilot: она запускается или остановилась",
        );
    }
    if let Some(status) = &app.status {
        if status.mode.is_none() {
            muted(ui, "режим не выбран");
        } else {
            if !status.editor {
                let text = if status.mock {
                    "пульт (пробный)"
                } else if status.home {
                    "пульт (виртуальный)"
                } else {
                    "пульт"
                };
                let (light, hint) = if status.mixer {
                    (Light::Ok, "пульт на связи")
                } else {
                    (Light::Bad, "пульта нет на связи")
                };
                indicator(ui, light, text, hint);
            }
            if status.home {
                sound_indicator(ui, status);
            } else if status.stand() {
                player_indicator(ui, status);
            } else if status.editor {
                editor_indicators(ui, status);
            }
        }
        account::badge(ui, status, app.session.is_some());
    }
    if let Some(session) = &app.session {
        ui.label(format!("{} · {}", session.student, session.lesson_title));
        if let Some(editor) = &session.editor {
            crate::editor_lesson::status_line(ui, editor, actions);
        }
    }
    if let Some(error) = &app.error {
        let response = ui
            .add(
                Label::new(RichText::new(error).color(theme::error()))
                    .sense(Sense::click())
                    .truncate(),
            )
            .on_hover_text("Щёлкните, чтобы закрыть");
        if response.clicked() {
            actions.push(Action::DismissError);
        }
    }
}

fn sound_indicator(ui: &mut Ui, status: &Status) {
    if !status.native_sound() {
        indicator(
            ui,
            Light::Warn,
            "звук (браузер)",
            "звук считает страница ученика в браузере, а не окно",
        );
        return;
    }
    let audio = status.audio.as_ref();
    let hint = match audio {
        Some(audio) if audio.problem.is_some() => audio.problem.clone().unwrap_or_default(),
        Some(audio) => match &audio.device {
            Some(device) => format!("звук считает своя программа MixPilot · {device}"),
            None => "звук считает своя программа MixPilot".into(),
        },
        None => "своя программа звука ещё не запустилась".into(),
    };
    let light = if status.player { Light::Ok } else { Light::Bad };
    indicator(ui, light, "звук", &hint);
}

/// Стенд: чем играют записи — свой плеер MixPilot (огонёк «плеер», в подсказке звуковая карта
/// или почему она не открылась) или REAPER.
fn player_indicator(ui: &mut Ui, status: &Status) {
    let light = if status.player { Light::Ok } else { Light::Bad };
    match &status.audio {
        Some(audio) => {
            let hint = match (&audio.problem, &audio.device) {
                (Some(problem), _) => problem.clone(),
                (None, Some(device)) => format!("записи играет свой плеер MixPilot · {device}"),
                (None, None) => "записи играет свой плеер MixPilot".into(),
            };
            indicator(ui, light, "плеер", &hint);
        }
        None => {
            let (text, hint) = if status.mock {
                ("REAPER (пробный)", "пробный режим: REAPER ненастоящий")
            } else if status.player {
                ("REAPER", "записи играет REAPER")
            } else {
                (
                    "REAPER",
                    "REAPER не отвечает: он запускается, закрыт или в нём нет проекта урока",
                )
            };
            indicator(ui, light, text, hint);
        }
    }
}

/// Курс «Звукоредактор»: в MixPilot Studio — есть ли программа редактора, в REAPER — отвечает ли
/// он и пишет ли инспектор снимки проекта, как в строке состояния страницы ученика.
fn editor_indicators(ui: &mut Ui, status: &Status) {
    if status.own_editor() {
        let exe = status.editor_exe.clone().unwrap_or_default();
        let (light, text) = if exe.found {
            (Light::Ok, "свой редактор")
        } else {
            (Light::Bad, "свой редактор (нет программы)")
        };
        let hint = if exe.path.is_empty() {
            "MixPilot Studio, свой редактор MixPilot".to_string()
        } else {
            exe.path
        };
        indicator(ui, light, text, &hint);
        return;
    }
    let text = if status.mock {
        "REAPER (пробный)"
    } else {
        "REAPER"
    };
    let (light, hint) = if status.player {
        (Light::Ok, "REAPER отвечает по OSC")
    } else {
        (Light::Bad, "REAPER не отвечает по OSC: он запускается или закрыт")
    };
    indicator(ui, light, text, hint);
    let inspector = status.inspector.clone().unwrap_or_default();
    let text = if inspector.alive {
        "инспектор".to_string()
    } else if let Some(age) = inspector.age_seconds {
        format!("инспектор (молчит {} с)", age.round())
    } else {
        "инспектор (нет снимков)".to_string()
    };
    let hint = inspector
        .file
        .unwrap_or_else(|| "инспектор проекта в REAPER пишет снимки проекта для проверок".into());
    indicator(
        ui,
        if inspector.alive { Light::Ok } else { Light::Bad },
        &text,
        &hint,
    );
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

/// Карточка режима: курс мелкими заглавными, название, что это. Щелчок выбирает режим.
fn card(ui: &mut Ui, course: &str, name: &str, text: &str, tint: Tint, enabled: bool) -> bool {
    let response = ui
        .add_enabled_ui(enabled, |ui| {
            ui.scope_builder(UiBuilder::new().sense(Sense::click()), |ui| {
                let hovered = ui.response().hovered() && enabled;
                theme::card_frame(hovered)
                    .inner_margin(egui::Margin::symmetric(20, 16))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        // текст карточки не выделяется: щелчок по нему выбирает карточку
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let (dot, _) = ui.allocate_exact_size(vec2(6.0, 6.0), Sense::hover());
                            ui.painter().circle_filled(dot.center(), 3.0, tint.color());
                            ui.add(
                                Label::new(
                                    RichText::new(course.to_uppercase())
                                        .color(tint.color())
                                        .size(11.0)
                                        .extra_letter_spacing(0.7),
                                )
                                .selectable(false),
                            );
                        });
                        ui.add(Label::new(RichText::new(name).font(theme::strong(17.0))).selectable(false));
                        ui.add(
                            Label::new(RichText::new(text).color(theme::text_dim()).size(13.0))
                                .wrap()
                                .selectable(false),
                        );
                    });
            })
            .response
        })
        .inner;
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, format!("{course}: {name}")));
    enabled && response.clicked()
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
    fieldset(ui, choice.legend, |ui| {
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
    });
}

/// Режим занятий ещё не выбран: первый экран, как у страницы ученика — карточки режимов и
/// радиосистем, задания из курсов, выборы для поставленных режимов.
pub(crate) fn mode_picker(app: &StudentApp, ui: &mut Ui, status: &Status, actions: &mut Vec<Action>) {
    centered(ui, MODE_PICKER_WIDTH, |ui| {
        journal::notice_box(app, ui, actions);
        title(ui);
        ui.add_space(6.0);
        muted(ui, "Как занимаемся сегодня?");
        ui.add_space(20.0);
        let modes = if status.modes.is_empty() {
            vec!["stand".to_string(), "home".to_string()]
        } else {
            status.modes.clone()
        };
        let enabled = app.connected && !app.saving;
        let editor_app = app.shown(Setting::EditorApp);
        for mode in &modes {
            let (course, name, text) = mode_card(mode, editor_app);
            if card(ui, course, name, text, Tint::of(mode), enabled) {
                actions.push(Action::PickMode(Some(mode.clone())));
            }
            ui.add_space(8.0);
        }
        // тренажёр радиосистем — свой экран окна
        if card(
            ui,
            "Радиосистемы",
            "Настройка радиомикрофонов",
            "Sennheiser ew 500 G3: база, передатчик, антенны в зале и звук — без пульта и REAPER",
            Tint::Rf,
            app.connected,
        ) {
            actions.push(Action::Rf(rf::Call::Open));
        }
        ui.add_space(14.0);
        courses::card(app, ui, None, actions);
        let installed = |mode: &str| modes.iter().any(|m| m == mode);
        for (mode, setting) in [
            ("stand", &STAND_PLAYER),
            ("home", &HOME_SOUND),
            ("editor", &EDITOR_APP),
        ] {
            if installed(mode) {
                choice(app, ui, setting, actions);
                ui.add_space(10.0);
            }
        }
        small(
            ui,
            "Режим можно сменить на стартовом экране в любой момент, кроме урока.",
        );
        ui.add_space(6.0);
        journal::line(app, ui, actions, false);
    });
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

/// Стартовый экран дома и на стенде: имя ученика, урок, с чего начать. Дома — кто считает звук и
/// пульт на планшете, на стенде — адрес пульта и чем играть записи.
pub(crate) fn start(app: &mut StudentApp, ui: &mut Ui, status: &Status, actions: &mut Vec<Action>) {
    let connected = app.connected;
    let saving = app.saving;
    let busy = app.busy;
    let home = status.home;
    // дома урок идёт только со своей программой звука; на стенде записи играет плеер или REAPER
    let native = app.shown(Setting::HomeSound) == Some("native");
    let sound_ready = !home || native;
    // строки стенда — только у настоящего стенда, не в пробном режиме, как на странице
    let stand = status.mode.as_deref() == Some("stand");
    let mode = status.mode.clone().unwrap_or_default();
    let gate = status.sign_in().cloned();
    centered(ui, 560.0, |ui| {
        journal::notice_box(app, ui, actions);
        title(ui);
        muted(
            ui,
            "Тренажёр звукорежиссёра. Режим «Практика»: без остановок, разбор в конце.",
        );
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            muted(ui, "Сегодня: ");
            ui.label(RichText::new(mode_title(&mode)).font(theme::strong(14.0)));
            if status.modes.len() > 1 {
                muted(ui, " · ");
                if ui
                    .add_enabled(connected && !saving && !busy, egui::Link::new("сменить режим"))
                    .clicked()
                {
                    actions.push(Action::PickMode(None));
                }
            }
        });
        ui.add_space(6.0);
        if stand {
            stand::lines(app, ui, status, actions);
        } else if !home {
            // пробный режим со стендом: пульт и плеер ненастоящие, настраивать нечего
        } else if native {
            let device = status
                .audio
                .as_ref()
                .and_then(|a| a.device.clone())
                .map(|d| format!(" · {d}"))
                .unwrap_or_default();
            muted(ui, format!("Звук считает своя программа MixPilot{device}"));
            if let Some(problem) = status.audio.as_ref().and_then(|a| a.problem.as_deref()) {
                ui.add(Label::new(RichText::new(problem).color(theme::warning())).wrap());
            }
        } else {
            notice(ui, theme::warning(), |ui| {
                ui.add(
                    Label::new(
                        "Звук сейчас считает браузер. Окну нужна своя программа звука MixPilot — та же, \
                         что играет записи на стенде.",
                    )
                    .wrap(),
                );
                ui.add_space(6.0);
                if ui
                    .add_enabled(connected && !saving, primary("Считать своей программой"))
                    .clicked()
                {
                    actions.push(Action::Setting(Setting::HomeSound, "native".into()));
                }
            });
        }
        ui.add_space(12.0);

        // вход через MChat обязателен: ученик — тот, кто вошёл, имя с экрана не берётся (программа
        // его и не примет). Вход не нужен только в пробном режиме без адреса MChat
        match &gate {
            Some(account) => {
                account::panel(app, ui, account, actions);
                ui.add_space(10.0);
                courses::card(app, ui, Some("operator"), actions);
            }
            None => {
                ui.label("Ученик");
                ui.add(
                    egui::TextEdit::singleline(&mut app.form.student)
                        .hint_text("Имя")
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(8.0);
            }
        }

        ui.label("Урок");
        let list: Vec<_> = app
            .lessons
            .all()
            .iter()
            .filter(|l| l.for_operator())
            .cloned()
            .collect();
        let chosen = list.iter().find(|l| l.id == app.form.lesson).cloned();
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
                                ui.selectable_value(&mut app.form.lesson, lesson.id.clone(), &lesson.title);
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
        if let Some(error) = chosen.as_ref().and_then(|l| l.error.as_deref()) {
            ui.add(Label::new(RichText::new(error).color(theme::error()).monospace()).wrap());
        }
        ui.add_space(8.0);

        ui.label(RichText::new("Пульт при старте").font(theme::strong(14.0)));
        ui.radio_value(
            &mut app.form.start_state,
            StartState::Preset,
            "Стартовое состояние урока",
        );
        small(
            ui,
            "всё закрыто и на нуле, обработка выключена — ученик строит звук с нуля",
        );
        ui.radio_value(&mut app.form.start_state, StartState::Keep, "Оставить как есть");
        small(ui, "продолжить с тем, что сейчас на пульте");
        ui.add_space(12.0);

        let name = app.student_name();
        let ready = connected
            && !busy
            && !saving
            && sound_ready
            && !name.is_empty()
            && chosen.as_ref().is_some_and(|l| l.error.is_none());
        let text = if busy {
            "Открываем проект…"
        } else if gate.is_some() && name.is_empty() {
            "Сначала войди через MChat"
        } else {
            "Начать урок"
        };
        if ui
            .add_enabled(ready, primary(text).min_size(vec2(160.0, 32.0)))
            .clicked()
        {
            actions.push(Action::Start);
        }
        ui.add_space(6.0);
        small(
            ui,
            "Музыка не пойдёт сама: подготовь пульт и нажми «Старт» (или пробел).",
        );
        ui.add_space(12.0);
        if home {
            // где открыть пульт на планшете, QR-код адреса и «Прямое подключение» без роутера
            tablet::block(app, ui, status, actions);
            ui.add_space(12.0);
        }
        let checks = if home {
            "пульт, своя программа звука, устройство вывода, уроки, видео — до 20 секунд"
        } else if status.own_player() {
            "пульт, плеер, звуковая карта, уроки, видео — до 20 секунд"
        } else {
            "пульт, Reaper, уроки, видео — до 15 секунд"
        };
        if ui
            .add_enabled(connected && !busy, Button::new("Проверить стенд"))
            .on_hover_text(checks)
            .clicked()
        {
            actions.push(Action::OpenCheck);
        }
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            small(ui, "Ещё: ");
            if ui
                .add_enabled(
                    connected,
                    egui::Link::new("Радиосистемы — тренажёр настройки радиомикрофонов ew 500 G3"),
                )
                .clicked()
            {
                actions.push(Action::Rf(rf::Call::Open));
            }
        });
        if stand {
            ui.add_space(6.0);
            stand::browser_line(app, ui, actions);
        }
        ui.add_space(6.0);
        journal::line(app, ui, actions, false);
    });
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
