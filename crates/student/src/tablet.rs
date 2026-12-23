//! Пульт на планшете дома: адрес пульта с QR-кодом и «Прямое подключение» — компьютер сам включает
//! точку доступа Windows, и планшет подключается к нему без роутера. Как у страницы ученика
//! (`DirectConnect.tsx` программы MixPilot): точку доступа включает и выключает программа, окно
//! только просит и показывает, что делать. Планшет подключился, а адреса не получил (169.254.…) —
//! сначала «выключи VPN» (чаще всего дело в нём), потом «Починить раздачу адресов» и как задать
//! адрес на планшете вручную.

use crate::app::{Action, StudentApp};
use crate::full_mixer;
use crate::link::Call;
use crate::model::{Hotspot, Status};
use crate::qr;
use crate::screens::{muted, plural, primary, small, tinted, Part};
use egui::{Button, Color32, Label, RichText, Ui};
use mixpilot_ui::theme;

/// Какое окно о планшете открыто.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dialog {
    /// QR-код адреса пульта; `host` — какой из адресов компьютера показан.
    Address { host: usize },
    /// Прямое подключение.
    Direct,
}

/// Что окно знает о планшете сверх того, что говорит программа.
#[derive(Debug, Default)]
pub(crate) struct Board {
    pub(crate) dialog: Option<Dialog>,
    /// Кнопка точки доступа ждёт ответа программы.
    pub(crate) busy: bool,
    /// Кнопка не сработала.
    pub(crate) error: Option<String>,
}

/// Адрес пульта для планшета: интерфейс Ui24R (порт 3001), если его копия на месте, иначе свой
/// пульт /mixer.
pub(crate) fn mixer_url(status: &Status, host: &str) -> String {
    match status.ui24 {
        Some(ui24) if ui24.ready => format!("http://{host}:{}/", ui24.port),
        _ => format!("http://{host}:{}/mixer", status.port.unwrap_or(3000)),
    }
}

/// «192.168.137.» — начало адресов в сети точки доступа.
fn prefix(host: &str) -> &str {
    host.rfind('.').map_or(host, |dot| &host[..=dot])
}

/// Включённые VPN через запятую, если они есть: с ними планшет чаще всего остаётся без адреса.
fn vpn(hotspot: &Hotspot) -> Option<String> {
    (!hotspot.vpn.is_empty()).then(|| hotspot.vpn.join(", "))
}

/// «3 устройства».
fn devices(n: u32) -> String {
    format!("{n} {}", plural(n, "устройство", "устройства", "устройств"))
}

/// Адрес моноширинным шрифтом, который можно выделить и скопировать.
fn code(ui: &mut Ui, text: &str, size: f32) {
    ui.add(Label::new(RichText::new(text).monospace().size(size).color(theme::text())).selectable(true));
}

/// Строка списка с точкой.
fn bullet(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.horizontal_top(|ui| {
        ui.label(RichText::new("•").color(theme::text_dim()));
        ui.vertical(|ui| add(ui));
    });
}

/// Текст и вставки в одну строку с переносом: мелкие пояснения со ссылками и кнопками.
fn flow(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        add(ui);
    });
}

/// Мелкий текст для [`flow`].
fn part(ui: &mut Ui, text: impl Into<String>, color: Color32) {
    let size = theme::body_size(ui.style()) - 1.5;
    ui.label(RichText::new(text.into()).color(color).size(size));
}

/// Плитка «Планшет» стартового экрана дома: QR-код адреса пульта (щелчок — крупно), адрес и
/// «Прямое подключение» без роутера.
pub(crate) fn block(app: &StudentApp, ui: &mut Ui, status: &Status, actions: &mut Vec<Action>) {
    let hotspot = status.hotspot.as_ref();
    let on = hotspot.is_some_and(|h| h.phase == "on");
    let ui24 = status.ui24.filter(|u| u.ready);
    let enabled = app.connected;
    let first = status.hosts.first().map(|host| mixer_url(status, host));
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        if let Some(url) = &first {
            let response = qr::button(ui, url, 76.0, "QR-код адреса")
                .on_hover_text("показать QR-код крупно: наведи на него камеру планшета");
            if response.clicked() && enabled {
                actions.push(Action::Tablet(Some(Dialog::Address { host: 0 })));
            }
        }
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let lead = if on {
                "Пульт — на планшете, подключённом к Wi-Fi этого компьютера:"
            } else if ui24.is_some() {
                "Пульт — на планшете в этой же Wi-Fi-сети:"
            } else {
                "Пульт:"
            };
            small(ui, lead);
            if status.hosts.is_empty() {
                small(
                    ui,
                    "компьютер пока не подключён ни к одной сети, планшету не к чему подключиться",
                );
            }
            for host in &status.hosts {
                code(ui, &mixer_url(status, host), theme::body_size(ui.style()));
            }
            if ui24.is_none() {
                small(
                    ui,
                    "интерфейс Ui24R появится после node tools\\ui-assets.mjs, см. «Проверить компьютер»",
                );
            }
            let direct = hotspot.filter(|h| h.supported);
            let tablets = Some(app.tablets()).filter(|n| *n > 0);
            if direct.is_some() || tablets.is_some() {
                ui.add_space(2.0);
                ui.horizontal_wrapped(|ui| {
                    if let Some(hotspot) = direct {
                        let (text, color) = direct_button(hotspot);
                        if ui
                            .add_enabled(enabled, Button::new(RichText::new(text).color(color)).small())
                            .on_hover_text(
                                "компьютер сам включит точку доступа Wi-Fi, планшет подключится к нему без роутера",
                            )
                            .clicked()
                        {
                            actions.push(Action::DirectConnect);
                        }
                    }
                    if let Some(tablets) = tablets {
                        ui.label(
                            RichText::new(format!("подключено: {tablets}"))
                                .color(theme::ok())
                                .size(theme::body_size(ui.style()) - 1.5),
                        );
                    }
                });
            }
            // планшета под рукой может не быть: весь пульт есть и в самом уроке
            if let Some(mixer) = full_mixer::Target::of(status).filter(|_| tablets.is_none()) {
                ui.add_space(2.0);
                let text = format!(
                    "Нет планшета — в уроке нажми «{}»: весь пульт откроется в этом окне.",
                    mixer.name()
                );
                small(ui, text);
            }
        });
    });
}

/// Надпись и цвет кнопки «Прямое подключение».
fn direct_button(hotspot: &Hotspot) -> (String, Color32) {
    if hotspot.phase != "on" {
        return ("Прямое подключение — без роутера".into(), theme::text());
    }
    let vpn = !hotspot.vpn.is_empty();
    if hotspot.dhcp.as_deref() == Some("broken") {
        let text = if vpn {
            "Прямое подключение: планшет не получит адрес — выключи VPN"
        } else {
            "Прямое подключение: планшет не получит адрес"
        };
        (text.into(), theme::warning())
    } else if hotspot.clients > 0 {
        (
            format!("Прямое подключение включено · {}", devices(hotspot.clients)),
            theme::ok(),
        )
    } else if vpn {
        (
            "Прямое подключение включено · выключи VPN".into(),
            theme::warning(),
        )
    } else {
        ("Прямое подключение включено".into(), theme::ok())
    }
}

/// Значок в строке состояния, пока точка доступа включена: по щелчку — окно прямого подключения.
pub(crate) fn badge(app: &StudentApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    let Some(hotspot) = app.status.as_ref().and_then(|s| s.hotspot.as_ref()) else {
        return;
    };
    let shown = hotspot.supported
        && (hotspot.phase == "on"
            || hotspot.phase == "starting"
            || (hotspot.wanted && hotspot.phase == "error"));
    if !shown {
        return;
    }
    let vpn = !hotspot.vpn.is_empty();
    // на виду — значок и число планшетов, полные слова — для экранного диктора и по наведению
    let (short, name, color) = match hotspot.phase.as_str() {
        "on" if hotspot.dhcp.as_deref() == Some("broken") => (
            "нет адресов".to_string(),
            if vpn {
                "Wi-Fi для планшета: нет адресов, выключи VPN".to_string()
            } else {
                "Wi-Fi для планшета: нет адресов".to_string()
            },
            theme::warning(),
        ),
        "on" if hotspot.clients == 0 && vpn => (
            "0 · VPN".to_string(),
            "Wi-Fi для планшета · 0 · VPN".to_string(),
            theme::warning(),
        ),
        "on" => (
            hotspot.clients.to_string(),
            format!("Wi-Fi для планшета · {}", hotspot.clients),
            theme::ok(),
        ),
        "starting" => (
            "…".to_string(),
            "Wi-Fi для планшета…".to_string(),
            theme::text_dim(),
        ),
        _ => (
            "ошибка".to_string(),
            "Wi-Fi для планшета: ошибка".to_string(),
            theme::error(),
        ),
    };
    let hint = format!("{name}\nпрямое подключение: точка доступа Wi-Fi этого компьютера для планшета");
    if crate::bar::icon_button(ui, crate::bar::wifi, &short, color, &name)
        .on_hover_text(hint)
        .clicked()
    {
        actions.push(Action::Tablet(Some(Dialog::Direct)));
    }
}

/// Открытое окно о планшете.
pub(crate) fn dialog(app: &StudentApp, ctx: &egui::Context, actions: &mut Vec<Action>) {
    let (Some(dialog), Some(status)) = (app.tablet.dialog, app.status.as_ref()) else {
        return;
    };
    let default = Hotspot::default();
    let hotspot = status.hotspot.as_ref().unwrap_or(&default);
    let (width, title) = match dialog {
        Dialog::Address { .. } => (560.0, "Пульт на планшете"),
        Dialog::Direct => (820.0, "Прямое подключение планшета"),
    };
    // внизу слева — пока точка доступа включена: сколько она проработает
    let note = match dialog {
        Dialog::Direct if hotspot.phase == "on" && hotspot.owned => {
            "Точка доступа работает, пока открыт MixPilot: закроешь программу — она выключится сама."
        }
        Dialog::Direct if hotspot.phase == "on" => {
            "Точку доступа включили не из MixPilot, поэтому сама она не выключится."
        }
        _ => "",
    };
    let modal = crate::screens::dialog(ctx, "tablet", width, title, note, |ui, part| {
        match (dialog, part) {
            (Dialog::Address { host }, Part::Body) => address(ui, status, host, actions),
            (Dialog::Address { .. }, Part::Foot) => {
                if ui.add(primary("Закрыть")).clicked() {
                    actions.push(Action::Tablet(None));
                }
            }
            (Dialog::Direct, Part::Body) => direct(app, ui, status, actions),
            (Dialog::Direct, Part::Foot) => {
                let busy = app.tablet.busy || !app.connected;
                if hotspot.phase == "on" {
                    if ui.add(primary("Готово")).clicked() {
                        actions.push(Action::Tablet(None));
                    }
                    if ui
                        .add_enabled(!busy, Button::new("Выключить точку доступа"))
                        .clicked()
                    {
                        actions.push(Action::Call(Call::HotspotStop));
                    }
                } else if ui.button("Закрыть").clicked() {
                    actions.push(Action::Tablet(None));
                }
            }
        }
    });
    if modal.should_close() {
        actions.push(Action::Tablet(None));
    }
}

/// QR-код адреса пульта: планшет уже в одной сети с компьютером.
fn address(ui: &mut Ui, status: &Status, host: usize, actions: &mut Vec<Action>) {
    ui.add(
        Label::new(
            "Планшет подключён к той же Wi-Fi-сети, что и этот компьютер? Наведи на код камеру планшета и открой \
             ссылку.",
        )
        .wrap(),
    );
    ui.add_space(8.0);
    let hosts = &status.hosts;
    if hosts.is_empty() {
        tinted(
            ui,
            "Компьютер пока не подключён ни к одной сети: планшету не к чему подключиться. Подключи компьютер к \
             Wi-Fi или включи прямое подключение.",
            theme::warning(),
        );
    } else {
        let k = host.min(hosts.len() - 1);
        let url = mixer_url(status, &hosts[k]);
        ui.horizontal_top(|ui| {
            qr::show(ui, &url, 176.0, "QR-код адреса пульта");
            ui.add_space(12.0);
            ui.vertical(|ui| {
                code(ui, &url, 16.0);
                if hosts.len() > 1 {
                    ui.add_space(6.0);
                    small(
                        ui,
                        "У компьютера несколько адресов. Не открывается — попробуй другой:",
                    );
                    ui.horizontal_wrapped(|ui| {
                        for (i, other) in hosts.iter().enumerate() {
                            let text = RichText::new(other).color(theme::accent());
                            let text = if i == k { text.strong().underline() } else { text };
                            if ui.link(text).clicked() {
                                actions.push(Action::Tablet(Some(Dialog::Address { host: i })));
                            }
                        }
                    });
                }
            });
        });
    }
    if status.hotspot.as_ref().is_some_and(|h| h.supported) {
        ui.add_space(8.0);
        flow(ui, |ui| {
            part(ui, "Нет общей сети или роутера? ", theme::text_dim());
            if ui
                .link(RichText::new("Прямое подключение").color(theme::accent()))
                .clicked()
            {
                actions.push(Action::DirectConnect);
            }
            part(
                ui,
                " — компьютер сам станет точкой доступа Wi-Fi.",
                theme::text_dim(),
            );
        });
    }
}

/// Строка «идёт…» с вертушкой.
fn wait(ui: &mut Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.spinner();
        ui.add(Label::new(text).wrap());
    });
}

/// Окно прямого подключения: точка доступа и как подключить планшет; не вышло — что делать.
fn direct(app: &StudentApp, ui: &mut Ui, status: &Status, actions: &mut Vec<Action>) {
    let default = Hotspot::default();
    let hotspot = status.hotspot.as_ref().unwrap_or(&default);
    let busy = app.tablet.busy || !app.connected;
    let phase = hotspot.phase.as_str();
    let preparing = hotspot.preparing;
    muted(
        ui,
        "Компьютер сам становится точкой доступа Wi-Fi: планшет подключается прямо к нему, интернет для урока не \
         нужен.",
    );
    ui.add_space(10.0);
    if !hotspot.supported {
        tinted(
            ui,
            "Прямое подключение работает только в Windows.",
            theme::error(),
        );
    }
    if preparing {
        wait(
            ui,
            "Настраиваю Windows… Появится окно «Разрешить этому приложению вносить изменения?» — нажми «Да». \
             Потом точка доступа включится сама.",
        );
    } else if phase == "starting" {
        wait(ui, "Включаю точку доступа Windows… Это до полуминуты.");
    }
    if phase == "stopping" {
        wait(ui, "Выключаю точку доступа…");
    }
    if phase == "on" {
        direct_on(ui, status, hotspot, app.tablets(), busy, actions);
    }
    if phase == "error" && !preparing {
        direct_error(ui, status, hotspot, busy, actions);
    }
    if phase == "off" && !preparing && hotspot.supported {
        ui.horizontal(|ui| {
            ui.label("Точка доступа выключена.");
            if ui.add_enabled(!busy, primary("Включить")).clicked() {
                actions.push(Action::Call(Call::HotspotStart));
            }
        });
    }
    if let Some(error) = &app.tablet.error {
        tinted(ui, error, theme::error());
    }
    if let Some(prepared) = hotspot.prepared.as_deref().filter(|_| !preparing) {
        small(ui, format!("Сделано: {prepared}."));
    }
}

/// Плитка шага в окне прямого подключения: заголовок и содержимое; `tall` — высота более высокой
/// из двух плиток в прошлом кадре, чтобы они стояли вровень. Возвращает высоту содержимого.
fn step_tile(ui: &mut Ui, width: f32, tall: f32, title: &str, add: impl FnOnce(&mut Ui)) -> f32 {
    egui::Frame::NONE
        .stroke(egui::Stroke::new(1.0, theme::border()))
        .corner_radius(theme::RADIUS_CARD)
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(width - 34.0);
            ui.set_min_height(tall);
            ui.vertical(|ui| {
                ui.label(RichText::new(title).font(theme::strong(15.0)));
                ui.add_space(8.0);
                add(ui);
            })
            .response
            .rect
            .height()
        })
        .inner
}

/// Точка доступа включена: сеть, пароль, адрес пульта; планшет не получает адрес — что делать.
fn direct_on(
    ui: &mut Ui,
    status: &Status,
    hotspot: &Hotspot,
    tablets: u32,
    busy: bool,
    actions: &mut Vec<Action>,
) {
    let ssid = hotspot.ssid.clone().unwrap_or_default();
    let url = hotspot.host.as_deref().map(|host| mixer_url(status, host));
    let vpn = vpn(hotspot);
    let preparing = hotspot.preparing;
    // два шага рядом, каждый своей плиткой: сеть с паролем и адрес пульта
    let gap = 16.0;
    let width = ((ui.available_width() - gap) / 2.0).floor();
    let tall_id = ui.make_persistent_id("direct-steps");
    let tall: f32 = ui.data(|d| d.get_temp(tall_id)).unwrap_or(0.0);
    let mut heights = [0.0_f32; 2];
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        heights[0] = step_tile(ui, width, tall, "1. Подключи планшет к Wi-Fi компьютера", |ui| {
            ui.horizontal_top(|ui| {
                if let Some(wifi) = &hotspot.wifi_qr {
                    qr::show(ui, wifi, 132.0, "QR-код сети Wi-Fi");
                    ui.add_space(8.0);
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(RichText::new("Сеть").color(theme::text_faint()).size(12.5));
                    code(ui, &ssid, 17.0);
                    if let Some(passphrase) = &hotspot.passphrase {
                        ui.add_space(6.0);
                        ui.label(RichText::new("Пароль").color(theme::text_faint()).size(12.5));
                        code(ui, passphrase, 17.0);
                    }
                });
            });
            ui.add_space(6.0);
            small(
                ui,
                "Наведи камеру планшета на код и нажми «Подключиться». Или выбери эту сеть в настройках Wi-Fi и \
                 введи пароль. Если Android скажет «без доступа к интернету», ответь, что остаёшься подключённым.",
            );
        });
        heights[1] = step_tile(ui, width, tall, "2. Открой пульт на планшете", |ui| match &url {
            Some(url) => {
                code(ui, url, 15.0);
                ui.add_space(4.0);
                ui.horizontal_top(|ui| {
                    qr::show(ui, url, 132.0, "QR-код адреса пульта");
                    ui.add_space(8.0);
                    small(
                        ui,
                        "Когда планшет подключится к сети из шага 1, наведи камеру на этот код — откроется браузер \
                         с пультом. Адрес можно набрать и вручную.",
                    );
                });
            }
            None => {
                wait(ui, "Жду адрес компьютера в этой сети…");
            }
        });
    });
    let taller = heights[0].max(heights[1]);
    if (taller - tall).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(tall_id, taller));
        ui.ctx().request_repaint();
    }
    ui.add_space(12.0);
    let mut line = if hotspot.clients > 0 {
        format!("К точке доступа подключено: {}", devices(hotspot.clients))
    } else if hotspot.orphan {
        "К точке доступа подключилось устройство, но адрес не получило.".to_string()
    } else {
        "К точке доступа пока никто не подключился.".to_string()
    };
    if tablets > 0 {
        line.push_str(&format!(" · пульт открыт на планшетах: {tablets}"));
    }
    if hotspot.internet {
        line.push_str(" · интернет компьютера тоже раздаётся");
    }
    let color = if hotspot.clients > 0 {
        theme::ok()
    } else if hotspot.orphan {
        theme::error()
    } else {
        theme::text_dim()
    };
    ui.add(Label::new(RichText::new(line).color(color)).wrap());
    let broken = hotspot.dhcp.as_deref() == Some("broken");
    if let Some(vpn) = vpn.as_deref().filter(|_| !broken && hotspot.clients == 0) {
        ui.add_space(6.0);
        crate::screens::notice(ui, theme::warning(), |ui| {
            ui.add(
                Label::new(format!(
                    "На компьютере включён VPN: {vpn}. С ним планшет обычно подключается к Wi-Fi, а адреса не \
                     получает, и пульт не открывается. Выключи VPN на время урока. Если планшет уже подключился, \
                     подключи его к сети «{ssid}» заново."
                ))
                .wrap(),
            );
        });
    }
    ui.add_space(6.0);
    if broken {
        crate::screens::notice(ui, theme::error(), |ui| {
            let head = if let Some(vpn) = &vpn {
                format!(
                    "Выключи VPN на компьютере ({vpn}) и подключи планшет к сети «{ssid}» заново. Пока VPN включён, \
                     планшет подключается к Wi-Fi, а адреса не получает, и пульт не открывается."
                )
            } else if hotspot.link_local {
                "Windows не раздаёт адреса в этой сети, но планшет может открыть пульт по запасному адресу из шага \
                 2. Не открывается — нажми «Починить раздачу адресов»."
                    .to_string()
            } else {
                format!(
                    "Планшет не получит адрес в этой сети: {}. В настройках Wi-Fi планшета будет адрес 169.254.…, и \
                     пульт не откроется.",
                    hotspot.dhcp_why.as_deref().unwrap_or("Windows не раздаёт адреса")
                )
            };
            ui.add(Label::new(head).wrap());
            if !hotspot.blockers.is_empty() {
                let lead = if vpn.is_some() {
                    "Ещё может мешать"
                } else {
                    "Может мешать"
                };
                ui.add(
                    Label::new(format!(
                        "{lead}: {}. Выключи на время урока.",
                        hotspot.blockers.join(", ")
                    ))
                    .wrap(),
                );
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                let button = if vpn.is_some() {
                    Button::new("Починить раздачу адресов")
                } else {
                    primary("Починить раздачу адресов")
                };
                if ui.add_enabled(!busy && !preparing, button).clicked() {
                    actions.push(Action::Call(Call::HotspotRepair));
                }
                let before = if vpn.is_some() {
                    "Если без VPN не помогло. "
                } else {
                    ""
                };
                small(
                    ui,
                    format!(
                        "{before}Windows спросит разрешения администратора, точка доступа включится заново."
                    ),
                );
            });
            if let Some(host) = hotspot.host.as_deref().filter(|_| !hotspot.link_local) {
                manual_ip(ui, host, hotspot.ssid.as_deref());
            }
        });
    } else {
        egui::CollapsingHeader::new("Планшет подключился к Wi-Fi, а пульт не открывается?")
            .id_salt("tablet-help")
            .show(ui, |ui| {
                ui.add(
                    Label::new(format!(
                        "Посмотри адрес планшета: Настройки → Wi-Fi → значок «i» (на Android — шестерёнка) у сети \
                         «{ssid}»."
                    ))
                    .wrap(),
                );
                bullet(ui, |ui| {
                    let now = vpn
                        .as_deref()
                        .map(|v| format!(" (сейчас включён: {v})"))
                        .unwrap_or_default();
                    let more = if hotspot.blockers.is_empty() {
                        "Ещё может мешать файрвол антивируса.".to_string()
                    } else {
                        format!("Ещё может мешать: {}.", hotspot.blockers.join(", "))
                    };
                    ui.add(
                        Label::new(format!(
                            "169.254.… — Windows не выдала планшету адрес. Чаще всего мешает VPN на компьютере{now}: \
                             выключи его и подключи планшет к Wi-Fi заново. {more} Не помогло — нажми «Починить \
                             раздачу адресов» (Windows спросит разрешения администратора)."
                        ))
                        .wrap(),
                    );
                    if ui
                        .add_enabled(!busy && !preparing, Button::new("Починить раздачу адресов").small())
                        .clicked()
                    {
                        actions.push(Action::Call(Call::HotspotRepair));
                    }
                });
                bullet(ui, |ui| {
                    let other = hotspot
                        .host
                        .as_deref()
                        .map(|h| format!("{}…", prefix(h)))
                        .unwrap_or_else(|| "Другой".into());
                    ui.add(
                        Label::new(format!(
                            "{other} — адрес есть, а страница не открывается: не пускает брандмауэр Windows."
                        ))
                        .wrap(),
                    );
                    if ui
                        .add_enabled(!busy && !preparing, Button::new("Разрешить").small())
                        .clicked()
                    {
                        actions.push(Action::Call(Call::HotspotPrepare { loopback: false }));
                    }
                });
                if let Some(host) = hotspot.host.as_deref().filter(|_| !hotspot.link_local) {
                    manual_ip(ui, host, hotspot.ssid.as_deref());
                }
            });
    }
    if hotspot.firewall.as_deref() == Some("blocked") {
        ui.add_space(6.0);
        crate::screens::notice(ui, theme::error(), |ui| {
            ui.add(
                Label::new(
                    "Брандмауэр Windows, скорее всего, не пустит планшет к MixPilot в этой сети. Нажми «Разрешить» \
                     один раз.",
                )
                .wrap(),
            );
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(!busy && !preparing, Button::new("Разрешить"))
                    .clicked()
                {
                    actions.push(Action::Call(Call::HotspotPrepare { loopback: false }));
                }
                small(ui, "Windows спросит разрешения администратора.");
            });
        });
    }
}

/// Точка доступа не включилась: почему и что делать.
fn direct_error(ui: &mut Ui, status: &Status, hotspot: &Hotspot, busy: bool, actions: &mut Vec<Action>) {
    ui.add(
        Label::new(
            RichText::new(format!(
                "Не получилось включить точку доступа. {}",
                hotspot.error.as_deref().unwrap_or("")
            ))
            .color(theme::error()),
        )
        .wrap(),
    );
    ui.add_space(4.0);
    let say = |ui: &mut Ui, text: &str| {
        ui.add(Label::new(text).wrap());
    };
    match hotspot.problem.as_deref() {
        Some("wifi-off") => say(
            ui,
            "Включи Wi-Fi: значок сети справа внизу экрана → Wi-Fi (и выключи «Режим в самолёте»). Потом нажми \
             «Попробовать снова».",
        ),
        Some("no-network") if hotspot.loopback == Some(true) => say(
            ui,
            "Адаптер-заглушка уже стоит, а Windows всё равно не включает точку доступа. Подожди минуту и попробуй \
             снова или перезагрузи компьютер. Не поможет — способ ниже.",
        ),
        Some("no-network") => {
            crate::screens::notice(ui, theme::accent(), |ui| {
                ui.add(
                    Label::new(
                        "Это можно исправить один раз. MixPilot добавит в Windows виртуальный сетевой \
                         адаптер-заглушку (Microsoft KM-TEST Loopback). С ним точка доступа включается и без сети, и \
                         без интернета. Заодно MixPilot разрешит планшету подключаться в брандмауэре.",
                    )
                    .wrap(),
                );
                ui.horizontal_wrapped(|ui| {
                    if ui.add_enabled(!busy, primary("Подготовить компьютер")).clicked() {
                        actions.push(Action::Call(Call::HotspotPrepare { loopback: true }));
                    }
                    small(ui, "Windows спросит разрешения администратора.");
                });
            });
        }
        Some("policy") => say(
            ui,
            "Это может разрешить только администратор компьютера. А пока подойдёт способ ниже.",
        ),
        Some("no-wifi") => say(
            ui,
            "Нужен Wi-Fi-адаптер, который умеет раздавать сеть (подойдёт и USB-адаптер), или способ ниже.",
        ),
        Some("powershell") => say(
            ui,
            "MixPilot включает точку доступа через Windows PowerShell, а он не запустился. Можно включить её \
             вручную: Параметры → Сеть и Интернет → Мобильный хот-спот.",
        ),
        _ => {}
    }
    if let Some(detail) = &hotspot.detail {
        egui::CollapsingHeader::new(
            RichText::new("Подробности для преподавателя").color(theme::text_faint()),
        )
        .id_salt("tablet-detail")
        .show(ui, |ui| {
            small(ui, detail);
        });
    }
    ui.add_space(4.0);
    if ui.add_enabled(!busy, Button::new("Попробовать снова")).clicked() {
        actions.push(Action::Call(Call::HotspotStart));
    }
    ui.add_space(8.0);
    fallback(ui, status);
}

/// Адрес на планшете вручную: тогда раздача адресов в сети точки доступа не нужна.
fn manual_ip(ui: &mut Ui, host: &str, ssid: Option<&str>) {
    let pre = prefix(host);
    let net = ssid.map_or_else(|| "компьютера".to_string(), |s| format!("«{s}»"));
    ui.add_space(4.0);
    small(
        ui,
        "Не помогло — задай адрес на планшете вручную, тогда раздача адресов не нужна:",
    );
    bullet(ui, |ui| {
        small(
            ui,
            format!(
                "iPad: Настройки → Wi-Fi → значок «i» у сети {net} → Настройка IP → Вручную. IP-адрес {pre}200, \
                 маска подсети 255.255.255.0, маршрутизатор {host}."
            ),
        );
    });
    bullet(ui, |ui| {
        small(
            ui,
            format!(
                "Android: Настройки → Wi-Fi → сеть {net} → шестерёнка → Дополнительно → Настройки IP → «Статический» \
                 («Пользовательские»). IP-адрес {pre}200, шлюз {host}, длина префикса 24."
            ),
        );
    });
    small(
        ui,
        format!("Второму планшету — {pre}201 и так далее. Потом открой пульт по адресу из шага 2."),
    );
}

/// Точка доступа не включилась: наоборот — сеть раздаёт планшет (или телефон), компьютер
/// подключается к ней.
fn fallback(ui: &mut Ui, status: &Status) {
    ui.label(
        RichText::new("Другой способ: точка доступа на планшете или телефоне").font(theme::strong(15.0)),
    );
    for (n, text) in [
        "На планшете включи точку доступа: Android — «Настройки → Подключения → Точка доступа», iPad с SIM-картой — \
         «Настройки → Режим модема». iPad без SIM-карты раздавать Wi-Fi не умеет — тогда включи точку доступа на \
         телефоне и подключи к ней и планшет, и компьютер.",
        "Подключи этот компьютер к этой сети: значок Wi-Fi справа внизу экрана.",
        "Открой пульт на планшете. Адрес появится здесь, как только компьютер подключится к сети:",
    ]
    .iter()
    .enumerate()
    {
        ui.horizontal_top(|ui| {
            ui.label(format!("{}.", n + 1));
            ui.add(Label::new(*text).wrap());
        });
    }
    match status.hosts.split_first() {
        Some((first, rest)) => {
            let url = mixer_url(status, first);
            ui.horizontal_top(|ui| {
                qr::show(ui, &url, 140.0, "QR-код адреса пульта");
                ui.add_space(12.0);
                ui.vertical(|ui| {
                    code(ui, &url, 16.0);
                    if !rest.is_empty() {
                        let others: Vec<String> = rest.iter().map(|h| mixer_url(status, h)).collect();
                        small(
                            ui,
                            format!("Не открывается — попробуй другой адрес: {}", others.join(" или ")),
                        );
                    }
                });
            });
        }
        None => {
            muted(ui, "Компьютер пока не подключён ни к одной сети.");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Ui24;

    #[test]
    fn the_mixer_address_follows_the_ui24_copy() {
        let mut status = Status {
            port: Some(3000),
            ..Status::default()
        };
        assert_eq!(mixer_url(&status, "192.168.1.5"), "http://192.168.1.5:3000/mixer");
        status.ui24 = Some(Ui24 {
            port: 3001,
            ready: true,
            clients: 0,
        });
        assert_eq!(mixer_url(&status, "192.168.1.5"), "http://192.168.1.5:3001/");
        assert_eq!(prefix("192.168.137.1"), "192.168.137.");
        assert_eq!(devices(1), "1 устройство");
        assert_eq!(devices(3), "3 устройства");
        assert_eq!(devices(11), "11 устройств");
    }

    #[test]
    fn the_direct_button_warns_about_vpn() {
        let mut hotspot = Hotspot {
            supported: true,
            phase: "off".into(),
            ..Hotspot::default()
        };
        assert_eq!(direct_button(&hotspot).0, "Прямое подключение — без роутера");
        hotspot.phase = "on".into();
        hotspot.vpn = vec!["WireGuard".into()];
        assert_eq!(
            direct_button(&hotspot),
            (
                "Прямое подключение включено · выключи VPN".into(),
                theme::warning()
            )
        );
        hotspot.dhcp = Some("broken".into());
        assert_eq!(
            direct_button(&hotspot).0,
            "Прямое подключение: планшет не получит адрес — выключи VPN"
        );
        hotspot.dhcp = Some("ok".into());
        hotspot.clients = 2;
        assert_eq!(
            direct_button(&hotspot).0,
            "Прямое подключение включено · 2 устройства"
        );
    }
}
