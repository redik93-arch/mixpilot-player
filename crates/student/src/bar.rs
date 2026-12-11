//! Верхняя строка окна. Она всегда в одну строку: слева путь «MixPilot · режим › ученик › урок»,
//! справа одно уведомление (новая версия важнее записей уроков), значок Wi-Fi планшета, точки
//! состояния, «Сообщить о проблеме» и оформление. Что не помещается, обрезается многоточием, а
//! полный текст виден по наведению. Слова у точек появляются, только когда что-то не так.

use crate::app::{Action, StudentApp};
use crate::model::Status;
use crate::{account, editor_lesson, issue, media, tablet, update};
use egui::{vec2, Button, Color32, Label, Pos2, Rect, RichText, Role, Sense, Stroke, Ui, WidgetInfo};
use mixpilot_ui::theme;

/// Огонёк строки состояния.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Light {
    Ok,
    Warn,
    Bad,
}

impl Light {
    fn color(self) -> Color32 {
        match self {
            Light::Ok => theme::ok(),
            Light::Warn => theme::warning(),
            Light::Bad => theme::error(),
        }
    }

    /// Состояние словами — для экранного диктора и тестов.
    fn word(self) -> &'static str {
        match self {
            Light::Ok => "в порядке",
            Light::Warn => "внимание",
            Light::Bad => "нет",
        }
    }
}

/// Точка в верхней строке.
struct Lamp {
    light: Light,
    /// Что это: «связь», «пульт (виртуальный)», «звук». Экранный диктор слышит его вместе с
    /// состоянием: «связь: в порядке».
    name: String,
    /// Строка во всплывающем окошке над точками.
    hint: String,
    /// Слово рядом с точками, когда точка жёлтая или красная: «нет связи», «нет звука».
    problem: String,
}

impl Lamp {
    fn new(light: Light, name: &str, hint: impl Into<String>, problem: &str) -> Lamp {
        Lamp {
            light,
            name: name.to_string(),
            hint: hint.into(),
            problem: problem.to_string(),
        }
    }
}

/// Нарисовать верхнюю строку.
pub(crate) fn show(app: &StudentApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    // правая часть ставится первой, путь слева занимает, что осталось, и обрезается
    let mut left = Vec::new();
    egui::containers::Sides::new().shrink_left().truncate().show(
        ui,
        |ui| path(app, ui, &mut left),
        // справа налево: оформление, «Сообщить о проблеме», точки, MChat, Wi-Fi, уведомление
        |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            theme_button(app, ui, actions);
            issue::button(ui, actions);
            lights(app, ui);
            if let Some(status) = &app.status {
                account::waiting(ui, status);
                tablet::badge(app, ui, actions);
                // уведомление одно: новая версия важнее записей уроков, их можно скачать и
                // со стартового экрана
                if update::offered(app).is_some() {
                    update::badge(app, ui, actions);
                } else {
                    media::badge(app, ui, actions);
                }
            }
        },
    );
    actions.extend(left);
}

/// Режим в пути; `short` — короче, для узкого окна.
fn mode_name(mode: &str, short: bool) -> &str {
    match (mode, short) {
        ("stand", false) => "Со стендом",
        ("stand", true) => "Стенд",
        ("home", false) => "Дома, без пульта",
        ("home", true) => "Дома",
        ("editor", _) => "Звукоредактор",
        ("mock", false) => "Пробный режим",
        ("mock", true) => "Пробный",
        (other, _) => other,
    }
}

/// Знак между частями пути.
fn chevron(ui: &mut Ui) {
    ui.add(Label::new(RichText::new("›").color(theme::text_faint())).selectable(false));
}

/// Путь слева: «MixPilot · Дома, без пульта ▾ › Аня Смирнова › Пробный урок». Щелчок по режиму
/// открывает выбор режима, кроме времени урока.
fn path(app: &StudentApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    let size = theme::body_size(ui.style());
    let narrow = ui.available_width() < 560.0;
    ui.spacing_mut().item_spacing.x = 6.0;
    let brand =
        ui.add(Label::new(RichText::new("MixPilot").font(theme::heavy(size + 0.5))).selectable(false));
    if let Some(version) = app.status.as_ref().and_then(|s| s.version.as_deref()) {
        brand.on_hover_text(format!("MixPilot {version} · окно {}", env!("CARGO_PKG_VERSION")));
    }
    let Some(status) = &app.status else {
        return;
    };
    ui.add(Label::new(RichText::new("·").color(theme::text_faint())).selectable(false));
    if app.rf.is_some() {
        ui.add(
            Label::new(
                RichText::new("Радиосистемы")
                    .font(theme::strong(size))
                    .color(theme::accent()),
            )
            .selectable(false),
        );
        return;
    }
    match status.mode.as_deref() {
        None => {
            ui.add(Label::new(RichText::new("режим не выбран").color(theme::text_dim())).selectable(false));
            return;
        }
        Some(mode) => mode_button(app, ui, status, mode_name(mode, narrow), actions),
    }
    let session = app.session.as_ref();
    // кто занимается: в уроке — ученик урока, до урока — кто вошёл через MChat
    let student = match session {
        Some(session) => Some((session.student.clone(), None)),
        None => status.signed_in().map(|who| {
            let hint = match &who.username {
                Some(username) => format!("ученик вошёл через MChat · @{username}"),
                None => "ученик вошёл через MChat".into(),
            };
            (who.display_name.clone(), Some(hint))
        }),
    };
    if let Some((name, hint)) = student.filter(|(name, _)| !name.is_empty()) {
        chevron(ui);
        let response = ui.add(Label::new(RichText::new(name).font(theme::strong(size))).selectable(false));
        if let Some(hint) = hint {
            response.on_hover_text(hint);
        }
    }
    if let Some(session) = session {
        chevron(ui);
        ui.add(Label::new(
            RichText::new(&session.lesson_title).color(theme::text_dim()),
        ))
        .on_hover_text(&session.lesson_title);
        if let Some(editor) = &session.editor {
            editor_lesson::status_line(ui, editor, actions);
        }
    } else if app.check.open {
        chevron(ui);
        let title = if status.home {
            "Проверка компьютера"
        } else {
            "Проверка стенда"
        };
        ui.add(Label::new(RichText::new(title).color(theme::text_dim())).selectable(false));
    }
}

/// Режим в пути. Сменить его можно, когда режимов больше одного и урока нет: тогда это кнопка со
/// стрелкой, а для экранного диктора — «сменить режим».
fn mode_button(app: &StudentApp, ui: &mut Ui, status: &Status, name: &str, actions: &mut Vec<Action>) {
    let size = theme::body_size(ui.style());
    let lesson_on = app.session.is_some();
    let free = status.modes.len() > 1 && !lesson_on;
    if !free {
        let response = ui.add(
            Label::new(
                RichText::new(name)
                    .font(theme::strong(size))
                    .color(theme::accent()),
            )
            .selectable(false),
        );
        // для экранного диктора и тестов: «режим: Со стендом»
        response.widget_info(|| {
            let mut info = WidgetInfo::labeled(Role::Label, true, "режим");
            info.current_text_value = Some(name.to_string());
            info
        });
        if lesson_on {
            response.on_hover_text("режим меняется после урока");
        }
        return;
    }
    // пока открыто окно MixPilot Studio с уроком, режим не меняется
    let enabled = app.connected && !app.saving && !app.busy && !status.editor_open();
    // место справа — под треугольник «раскрыть»: в шрифтах окна такого знака нет
    let text = RichText::new(format!("{name}    "))
        .font(theme::strong(size))
        .color(theme::accent());
    let response = ui
        .add_enabled(enabled, Button::new(text).frame_when_inactive(false))
        .on_hover_text("сменить режим занятий");
    let color = if enabled {
        theme::accent()
    } else {
        theme::text_faint()
    };
    let at = egui::pos2(response.rect.right() - 13.0, response.rect.center().y + 0.5);
    crate::screens::triangle(ui.painter(), at, true, color);
    response.widget_info(|| {
        let mut info = WidgetInfo::labeled(Role::Button, enabled, "сменить режим");
        info.current_text_value = Some(name.to_string());
        info
    });
    if response.clicked() {
        actions.push(Action::PickMode(None));
    }
}

/// Кнопка темы окна: значок (половина круга) и меню «Как в системе», «Светлая», «Тёмная», как
/// «Оформление» в настройках MChat.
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
    let half: Vec<Pos2> = (0..=16)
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

/// Точки состояния: связь, пульт, звук (на стенде — плеер, в курсе «Звукоредактор» — редактор).
/// Слово стоит рядом, только если точка жёлтая или красная; по наведению видны все строки и
/// версия программы.
fn lights(app: &StudentApp, ui: &mut Ui) {
    let lamps = lamps(app);
    const DOT: f32 = 9.0;
    const GAP: f32 = 6.0;
    let pad = vec2(8.0, 0.0);
    let height = ui.spacing().interact_size.y;
    let width = lamps.len() as f32 * DOT + (lamps.len().saturating_sub(1)) as f32 * GAP + pad.x * 2.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    if response.hovered() {
        ui.painter()
            .rect_filled(rect.shrink2(vec2(0.0, 2.0)), 999.0, theme::accent_tint());
    }
    for (k, lamp) in lamps.iter().enumerate() {
        let x = rect.left() + pad.x + k as f32 * (DOT + GAP);
        let dot = Rect::from_min_size(Pos2::new(x, rect.center().y - DOT / 2.0), vec2(DOT, DOT));
        ui.painter()
            .circle_filled(dot.center(), DOT / 2.0, lamp.light.color());
        // у каждой точки своё имя для экранного диктора: «связь: в порядке»
        let one = ui.interact(dot, ui.make_persistent_id(("lamp", k)), Sense::hover());
        one.widget_info(|| {
            WidgetInfo::labeled(Role::Label, true, format!("{}: {}", lamp.name, lamp.light.word()))
        });
    }
    let version = app.status.as_ref().and_then(|s| s.version.clone());
    response.on_hover_ui(|ui| {
        ui.set_min_width(280.0);
        for lamp in &lamps {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let (dot, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                ui.painter().circle_filled(dot.center(), 4.0, lamp.light.color());
                ui.add(Label::new(format!("{} — {}", lamp.name, lamp.hint)).wrap());
            });
        }
        ui.separator();
        let window = env!("CARGO_PKG_VERSION");
        let text = match &version {
            Some(version) => format!("MixPilot {version} · окно {window}"),
            None => format!("окно MixPilot {window}"),
        };
        ui.label(RichText::new(text).size(12.0).color(theme::text_faint()));
    });
    // слово у точек — о первой беде: красное важнее жёлтого
    let worst = lamps
        .iter()
        .find(|l| l.light == Light::Bad)
        .or_else(|| lamps.iter().find(|l| l.light == Light::Warn));
    if let Some(lamp) = worst {
        ui.add(
            Label::new(
                RichText::new(&lamp.problem)
                    .font(theme::strong(theme::body_size(ui.style())))
                    .color(lamp.light.color()),
            )
            .selectable(false),
        )
        .on_hover_text(&lamp.hint);
    }
}

/// Какие точки сейчас в строке и что они говорят.
fn lamps(app: &StudentApp) -> Vec<Lamp> {
    let mut lamps = vec![if app.connected {
        Lamp::new(Light::Ok, "связь", "окно на связи с программой MixPilot", "")
    } else {
        Lamp::new(
            Light::Bad,
            "связь",
            "нет связи с программой MixPilot: она запускается или остановилась",
            "нет связи",
        )
    }];
    let Some(status) = &app.status else {
        return lamps;
    };
    if status.mode.is_none() {
        return lamps;
    }
    if !status.editor {
        let name = if status.mock {
            "пульт (пробный)"
        } else if status.home {
            "пульт (виртуальный)"
        } else {
            "пульт"
        };
        lamps.push(if status.mixer {
            let hint = if status.home {
                "пульт урока на связи"
            } else {
                "пульт Ui24R на связи"
            };
            Lamp::new(Light::Ok, name, hint, "")
        } else {
            Lamp::new(Light::Bad, name, "пульта нет на связи", "пульт не отвечает")
        });
    }
    if status.home {
        lamps.push(sound(status));
    } else if status.stand() {
        lamps.push(player(status));
    } else if status.editor {
        lamps.extend(editor(status));
    }
    lamps
}

/// Дома: кто считает звук.
fn sound(status: &Status) -> Lamp {
    if !status.native_sound() {
        return Lamp::new(
            Light::Warn,
            "звук (браузер)",
            "звук считает страница ученика в браузере, а не окно",
            "звук в браузере",
        );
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
    if status.player {
        Lamp::new(Light::Ok, "звук", hint, "")
    } else {
        Lamp::new(Light::Bad, "звук", hint, "нет звука")
    }
}

/// Стенд: чем играют записи — свой плеер MixPilot (в подсказке звуковая карта или почему она не
/// открылась) или REAPER.
fn player(status: &Status) -> Lamp {
    let light = if status.player { Light::Ok } else { Light::Bad };
    match &status.audio {
        Some(audio) => {
            let hint = match (&audio.problem, &audio.device) {
                (Some(problem), _) => problem.clone(),
                (None, Some(device)) => format!("записи играет свой плеер MixPilot · {device}"),
                (None, None) => "записи играет свой плеер MixPilot".into(),
            };
            Lamp::new(light, "плеер", hint, "плеер не готов")
        }
        None => {
            let (name, hint) = if status.mock {
                ("REAPER (пробный)", "пробный режим: REAPER ненастоящий")
            } else if status.player {
                ("REAPER", "записи играет REAPER")
            } else {
                (
                    "REAPER",
                    "REAPER не отвечает: он запускается, закрыт или в нём нет проекта урока",
                )
            };
            Lamp::new(light, name, hint, "REAPER не отвечает")
        }
    }
}

/// Курс «Звукоредактор»: в MixPilot Studio — есть ли программа редактора, в REAPER — отвечает ли
/// он и пишет ли инспектор снимки проекта.
fn editor(status: &Status) -> Vec<Lamp> {
    if status.own_editor() {
        let exe = status.editor_exe.clone().unwrap_or_default();
        let hint = if exe.path.is_empty() {
            "MixPilot Studio, свой редактор MixPilot".to_string()
        } else {
            exe.path
        };
        return vec![if exe.found {
            Lamp::new(Light::Ok, "свой редактор", hint, "")
        } else {
            Lamp::new(
                Light::Bad,
                "свой редактор (нет программы)",
                hint,
                "нет MixPilot Studio",
            )
        }];
    }
    let name = if status.mock {
        "REAPER (пробный)"
    } else {
        "REAPER"
    };
    let reaper = if status.player {
        Lamp::new(Light::Ok, name, "REAPER отвечает по OSC", "")
    } else {
        Lamp::new(
            Light::Bad,
            name,
            "REAPER не отвечает по OSC: он запускается или закрыт",
            "REAPER не отвечает",
        )
    };
    let inspector = status.inspector.clone().unwrap_or_default();
    let name = if inspector.alive {
        "инспектор".to_string()
    } else if let Some(age) = inspector.age_seconds {
        format!("инспектор (молчит {} с)", age.round())
    } else {
        "инспектор (нет снимков)".to_string()
    };
    let hint = inspector
        .file
        .unwrap_or_else(|| "инспектор проекта в REAPER пишет снимки проекта для проверок".into());
    let inspector = Lamp::new(
        if inspector.alive { Light::Ok } else { Light::Bad },
        &name,
        hint,
        "инспектор молчит",
    );
    vec![reaper, inspector]
}

/// Значок в верхней строке: рисунок, короткая надпись его цветом и полное имя для экранного
/// диктора и подсказки. Рамка — только под мышью.
pub(crate) fn icon_button(
    ui: &mut Ui,
    draw: impl FnOnce(&egui::Painter, Rect, Color32),
    text: &str,
    color: Color32,
    name: &str,
) -> egui::Response {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, color);
    let icon = vec2(15.0, 13.0);
    let pad = 7.0;
    let gap = if text.is_empty() { 0.0 } else { 5.0 };
    let size = vec2(
        pad * 2.0 + icon.x + gap + galley.size().x,
        ui.spacing().interact_size.y,
    );
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, theme::RADIUS, theme::accent_tint());
    }
    let icon_rect = Rect::from_min_size(Pos2::new(rect.left() + pad, rect.center().y - icon.y / 2.0), icon);
    draw(ui.painter(), icon_rect, color);
    ui.painter().galley(
        Pos2::new(icon_rect.right() + gap, rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    response
}

/// Значок Wi-Fi: три дуги и точка.
pub(crate) fn wifi(painter: &egui::Painter, rect: Rect, color: Color32) {
    let base = Pos2::new(rect.center().x, rect.bottom() - 1.5);
    painter.circle_filled(base, 1.6, color);
    let stroke = Stroke::new(1.5, color);
    for r in [5.0_f32, 8.5, 12.0] {
        let points: Vec<Pos2> = (0..=12)
            .map(|i| {
                // дуга от −135° до −45°: вверх от точки
                let a = (-135.0 + 90.0 * i as f32 / 12.0).to_radians();
                base + vec2(a.cos(), a.sin()) * r
            })
            .collect();
        painter.add(egui::Shape::line(points, stroke));
    }
}

/// Ошибка от программы: полоса под верхней строкой, пока её не закроют.
pub(crate) fn error_strip(ui: &mut Ui, error: &str, actions: &mut Vec<Action>) {
    let mut close = false;
    theme::notice_frame(theme::bad_fill(), theme::bad_edge())
        .inner_margin(egui::Margin::symmetric(14, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::containers::Sides::new().shrink_left().show(
                ui,
                |ui| {
                    // щелчок по самому сообщению тоже закрывает его
                    let text = ui
                        .add(
                            Label::new(RichText::new(error).color(theme::error()))
                                .wrap()
                                .sense(Sense::click()),
                        )
                        .on_hover_text("Щёлкните, чтобы закрыть");
                    if text.clicked() {
                        close = true;
                    }
                },
                |ui| {
                    if ui.add(Button::new("Закрыть").small()).clicked() {
                        actions.push(Action::DismissError);
                    }
                },
            );
        });
    if close {
        actions.push(Action::DismissError);
    }
}

/// Что за строка в пути и у точек сейчас: для тестов модуля.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_mode_names_for_a_narrow_window() {
        assert_eq!(mode_name("home", false), "Дома, без пульта");
        assert_eq!(mode_name("home", true), "Дома");
        assert_eq!(mode_name("stand", true), "Стенд");
        assert_eq!(mode_name("editor", true), "Звукоредактор");
    }
}
