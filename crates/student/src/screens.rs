//! Экраны окна ученика: связь с программой, выбор режима, стартовый экран дома, подсказки и
//! транспорт урока, конец урока. Экраны ничего не меняют сами: что сделал человек, они
//! складывают в список действий, а выполняет его окно.

use crate::app::{Action, LessonList, StudentApp};
use crate::model::{CheckStatus, Session, Status};
use crate::prefs::StartState;
use crate::timeline::mmss;
use crate::{account, courses, issue, journal, media, steps, tablet, update};
use egui::{
    vec2, Align, Button, Color32, Label, Layout, Rect, Response, RichText, Role, Sense, Stroke, StrokeKind,
    Ui, UiBuilder, WidgetInfo,
};
use mixpilot_ui::icons::{self, Icon};
use mixpilot_ui::theme;

/// Кнопка транспорта.
const TRANSPORT_BUTTON: egui::Vec2 = egui::Vec2::new(40.0, 32.0);

/// Карточки выбора режима: курс, название, что это.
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
            "в своём редакторе MixPilot: задание, проверки и подсказки прямо в его окне",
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
    ui.label(RichText::new("MixPilot").font(theme::strong(28.0)));
    ui.add_space(2.0);
}

pub(crate) fn muted(ui: &mut Ui, text: impl Into<String>) -> Response {
    ui.label(RichText::new(text.into()).color(theme::TEXT_DIM))
}

pub(crate) fn small(ui: &mut Ui, text: impl Into<String>) -> Response {
    let size = theme::body_size(ui.style()) - 1.5;
    ui.add(Label::new(RichText::new(text.into()).color(theme::TEXT_FAINT).size(size)).wrap())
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

/// Главная кнопка экрана: синяя.
pub(crate) fn primary(text: impl Into<String>) -> Button<'static> {
    Button::new(RichText::new(text.into()).color(Color32::WHITE)).fill(theme::ACCENT.gamma_multiply(0.75))
}

/// Рамка с подсказкой или предупреждением.
pub(crate) fn notice(ui: &mut Ui, edge: Color32, add: impl FnOnce(&mut Ui)) {
    egui::Frame::NONE
        .fill(theme::TRACK_PANEL)
        .stroke(Stroke::new(1.0, edge))
        .corner_radius(6.0)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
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
        Light::Ok => (theme::OK, "в порядке"),
        Light::Warn => (theme::WARNING, "внимание"),
        Light::Bad => (theme::ERROR, "нет"),
    };
    let response = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            let (dot, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 4.0, color);
            ui.label(RichText::new(text).color(theme::TEXT_DIM));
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
            issue::button(ui, actions);
            if app.status.is_some() {
                update::badge(app, ui, actions);
                media::badge(app, ui, actions);
                tablet::badge(app, ui, actions);
            }
            // версия — только если огонькам слева остаётся место
            if let Some(version) = app.status.as_ref().and_then(|s| s.version.as_deref()) {
                if ui.available_width() > 560.0 {
                    ui.label(RichText::new(format!("MixPilot {version}")).color(theme::TEXT_FAINT));
                }
            }
        },
    );
    actions.extend(left);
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
            }
        }
        account::badge(ui, status, app.session.is_some());
    }
    if let Some(session) = app.session.as_ref().filter(|s| !s.for_editor()) {
        ui.label(format!("{} · {}", session.student, session.lesson_title));
    }
    if let Some(error) = &app.error {
        let response = ui
            .add(
                Label::new(RichText::new(error).color(theme::ERROR))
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

/// Карточка режима: щелчок выбирает его.
fn card(ui: &mut Ui, course: &str, name: &str, text: &str, enabled: bool) -> bool {
    let response = ui
        .add_enabled_ui(enabled, |ui| {
            ui.scope_builder(UiBuilder::new().sense(Sense::click()), |ui| {
                let hovered = ui.response().hovered();
                egui::Frame::NONE
                    .fill(if hovered && enabled {
                        theme::BUTTON_HOVER
                    } else {
                        theme::TRACK_PANEL
                    })
                    .corner_radius(6.0)
                    .inner_margin(egui::Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(course).color(theme::TEXT_FAINT).size(11.5));
                        ui.label(RichText::new(name).font(theme::strong(16.0)));
                        ui.add(Label::new(RichText::new(text).color(theme::TEXT_DIM)).wrap());
                    });
            })
            .response
        })
        .inner;
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, format!("{course}: {name}")));
    enabled && response.clicked()
}

/// Режим занятий ещё не выбран: карточки режимов.
pub(crate) fn mode_picker(app: &StudentApp, ui: &mut Ui, status: &Status, actions: &mut Vec<Action>) {
    centered(ui, 620.0, |ui| {
        journal::notice_box(app, ui, actions);
        title(ui);
        muted(ui, "Как занимаемся сегодня?");
        ui.add_space(10.0);
        let modes = if status.modes.is_empty() {
            vec!["stand".to_string(), "home".to_string()]
        } else {
            status.modes.clone()
        };
        let enabled = app.connected && !app.saving;
        for mode in &modes {
            let (course, name, text) = mode_card(mode, status.editor_app.as_deref());
            if card(ui, course, name, text, enabled) {
                actions.push(Action::PickMode(Some(mode.clone())));
            }
            ui.add_space(4.0);
        }
        if card(
            ui,
            "Радиосистемы",
            "Настройка радиомикрофонов",
            "Sennheiser ew 500 G3: база, передатчик, антенны в зале и звук. Откроется в браузере",
            app.connected,
        ) {
            actions.push(Action::Open("/rf".into()));
        }
        ui.add_space(10.0);
        courses::card(app, ui, None, actions);
        if modes.iter().any(|m| m == "home") {
            sound_choice(app, ui, actions);
        }
        ui.add_space(10.0);
        small(
            ui,
            "Режим можно сменить на стартовом экране в любой момент, кроме урока.",
        );
        ui.add_space(6.0);
        journal::line(app, ui, actions, false);
    });
}

/// Кто считает звук дома: выбор на первом экране.
fn sound_choice(app: &StudentApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    ui.label(RichText::new("Дома звук считает").font(theme::strong(14.0)));
    let shown = app.sound_shown();
    let native = shown.as_deref() == Some("native");
    let enabled = app.connected && !app.saving;
    ui.add_enabled_ui(enabled, |ui| {
        if ui.radio(native, "Своя программа MixPilot").clicked() && !native {
            actions.push(Action::Sound("native".into()));
        }
        small(
            ui,
            "стемы, пульт и эффекты считает та же программа, что играет записи на стенде; так работает и это окно",
        );
        if ui.radio(!native, "Браузер").clicked() && native {
            actions.push(Action::Sound("browser".into()));
        }
        small(ui, "как раньше: звук считает страница ученика в браузере, а это окно молчит");
    });
}

/// Режим не тот, что ведёт окно: урок идёт в браузере.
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
        ui.add(
            Label::new(
                "Окно MixPilot пока ведёт уроки только дома, без пульта. Этот режим — на странице ученика \
                 в браузере: там всё как раньше.",
            )
            .wrap(),
        );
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
                tinted(ui, format!("Страница сама не открылась: {why}"), theme::WARNING);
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

/// Стартовый экран дома: имя ученика, урок, с чего начать.
pub(crate) fn start(app: &mut StudentApp, ui: &mut Ui, status: &Status, actions: &mut Vec<Action>) {
    let connected = app.connected;
    let saving = app.saving;
    let busy = app.busy;
    let shown_sound = app.sound_shown();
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
            ui.label(RichText::new(mode_title("home")).font(theme::strong(14.0)));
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
        let native = shown_sound.as_deref() == Some("native");
        if native {
            let device = status
                .audio
                .as_ref()
                .and_then(|a| a.device.clone())
                .map(|d| format!(" · {d}"))
                .unwrap_or_default();
            muted(ui, format!("Звук считает своя программа MixPilot{device}"));
            if let Some(problem) = status.audio.as_ref().and_then(|a| a.problem.as_deref()) {
                ui.add(Label::new(RichText::new(problem).color(theme::WARNING)).wrap());
            }
        } else {
            notice(ui, theme::WARNING, |ui| {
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
                    actions.push(Action::Sound("native".into()));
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
                ui.add(Label::new(RichText::new(why).color(theme::ERROR)).wrap());
            }
            LessonList::Unknown => {
                muted(ui, "Уроки появятся, когда будет связь с программой.");
            }
        }
        if let Some(error) = chosen.as_ref().and_then(|l| l.error.as_deref()) {
            ui.add(Label::new(RichText::new(error).color(theme::ERROR).monospace()).wrap());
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
            && native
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
        // где открыть пульт на планшете, QR-код адреса и «Прямое подключение» без роутера
        tablet::block(app, ui, status, actions);
        ui.add_space(12.0);
        if ui
            .add_enabled(connected && !busy, Button::new("Проверить стенд"))
            .on_hover_text("пульт, своя программа звука, устройство вывода, уроки, видео — до 20 секунд")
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
                actions.push(Action::Open("/rf".into()));
            }
        });
        ui.add_space(6.0);
        journal::line(app, ui, actions, false);
    });
}

/// Подсказки над полосой урока: до первого старта и когда запись доиграла.
pub(crate) fn lesson_hints(app: &StudentApp, ui: &mut Ui, session: &Session, actions: &mut Vec<Action>) {
    if !session.ever_played && !app.playing() {
        notice(ui, theme::ACCENT, |ui| {
            let head = if session.start_applied {
                "Пульт в стартовом состоянии."
            } else {
                "Пульт оставлен как есть."
            };
            ui.label(RichText::new(head).font(theme::strong(14.0)));
            let closed = if session.start_applied {
                "Все каналы закрыты — без звука. "
            } else {
                ""
            };
            let how = if app.mirror.is_some() && app.mixer_setup().faders {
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
        notice(ui, theme::MARKER, |ui| {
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
        theme::BUTTON_DOWN
    } else if response.hovered() {
        theme::BUTTON_HOVER
    } else {
        theme::BUTTON
    };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, fill);
    let color = if icon == Icon::Play {
        theme::PLAYHEAD
    } else {
        theme::TEXT
    };
    icons::paint(
        &painter,
        Rect::from_center_size(rect.center(), vec2(16.0, 16.0)),
        icon,
        color,
    );
    response.on_hover_text(hint).clicked()
}

/// Под транспортом и пультом урока, когда урок уже пошёл: где остальной пульт. EQ, компрессор
/// и эффекты — на странице пульта в браузере.
pub(crate) fn mixer_hint(ui: &mut Ui, mirror: bool, actions: &mut Vec<Action>) {
    ui.add_space(if mirror { 10.0 } else { 18.0 });
    let text = if mirror {
        "EQ, компрессор и эффекты — на странице /mixer · "
    } else {
        "Пульт — страница /mixer на планшете или во втором окне · "
    };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.label(RichText::new(text).color(theme::TEXT_FAINT));
        if ui
            .link(RichText::new("открыть пульт в браузере").color(theme::ACCENT))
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
        ui.painter().rect_filled(rect, 4.0, theme::WELL);
        ui.painter()
            .rect_stroke(rect, 4.0, Stroke::new(1.0, theme::FIELD_EDGE), StrokeKind::Inside);
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            clock,
            egui::FontId::monospace(14.0),
            theme::TEXT,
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

/// Урок закончен: итоги проверок, отчёт, новый урок, что с итогом для MChat.
pub(crate) fn finished(app: &StudentApp, ui: &mut Ui, session: &Session, actions: &mut Vec<Action>) {
    let count = |status: CheckStatus| session.checks.iter().filter(|c| c.status == status).count();
    centered(ui, 560.0, |ui| {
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
            let rest = if skipped > 0 {
                format!("{skipped} пропущено, всего проверок {}", session.checks.len())
            } else {
                format!("всего проверок {}", session.checks.len())
            };
            muted(ui, rest);
        });
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            if ui.add(primary("Открыть отчёт")).clicked() {
                actions.push(Action::Open("/api/report/latest".into()));
            }
            if ui.button("Новый урок").clicked() {
                actions.push(Action::Reset);
            }
        });
        if let Some(status) = &app.status {
            ui.add_space(8.0);
            account::result_line(ui, status.result.as_ref(), status.outbox.as_ref());
        }
        if let Some(file) = &session.report_file {
            ui.add_space(8.0);
            small(ui, format!("Отчёт и лог сохранены: {file}"));
        }
    });
}
