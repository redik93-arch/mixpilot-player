//! Полный пульт на экране урока: интерфейс Ui24R во всю ширину окна — для занятия, когда под рукой
//! нет планшета.
//!
//! Страница пульта — та же, что открывает планшет: на стенде её отдаёт сам Ui24R, дома — программа
//! MixPilot (копия его интерфейса, а за ней виртуальный пульт урока). Показывает её браузер, вложенный в
//! окно: WebView2 на Windows, WebKit на Mac ([`mixpilot_webview`]). Под страницей остаётся полоса урока: шаг и его проверки, транспорт, вся
//! песня и «К видео».
//!
//! Страница живёт, пока идёт урок: «К видео» её только прячет, и назад пульт приходит сразу. Она —
//! отдельное окно поверх нашего, поэтому пока открыто окно с теорией или список, страница спрятана.

use crate::app::{Action, StudentApp};
use crate::lesson::{self, TRANSPORT_ROW};
use crate::model::{Check, Session, Status};
use crate::screens;
use crate::steps;
use egui::text::{LayoutJob, TextWrapping};
use egui::{
    pos2, vec2, Color32, FontId, Galley, Id, Label, Margin, Rect, RichText, Role, Sense, Stroke, StrokeKind,
    TextFormat, Ui, UiBuilder, WidgetInfo,
};
use mixpilot_ui::os::Os;
use mixpilot_ui::{markdown, theme};
use mixpilot_webview::{Area, Event, Failure, Place, Setup};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Где берут WebView2, если его нет: страница Microsoft для всех.
const RUNTIME_SITE: &str = "https://developer.microsoft.com/microsoft-edge/webview2/consumer/";
/// Земля страницы Ui24R: ею залито место пульта, пока страницы ещё нет.
const GROUND: [u8; 3] = [0x1d, 0x1f, 0x24];
/// Программа, которую окно добавляет в страницу пульта.
const SCRIPT: &str = include_str!("full_mixer.js");
/// Страница загрузилась, а «готова» не сказала (у другой прошивки пульта всё может называться
/// иначе): через столько её показывают и так.
const READY_WAIT: Duration = Duration::from_secs(4);
/// Дольше этого пульт открывается, только если с ним что-то не так: окно подсказывает, что проверить.
const SLOW: Duration = Duration::from_secs(6);
/// Страница остановилась сама — окно открывает её ещё раз, но не чаще.
const REOPEN_EVERY: Duration = Duration::from_secs(30);

/// Интерфейс Ui24R показывает всё в полный размер на экране не ниже этого, а на экране ниже
/// уменьшается целиком. Полоса урока оставляет ему столько, если окно позволяет.
const PAGE_COMFORT: f32 = 720.0;
/// В окне такой ширины и высоты в полосе урока помещается и текст шага.
const ROOMY: egui::Vec2 = egui::Vec2::new(1400.0, 900.0);
/// Поля полосы урока.
const PAD: Margin = Margin {
    left: 16,
    right: 16,
    top: 10,
    bottom: 12,
};
/// Между шагом с проверками и транспортом.
const ROW_GAP: f32 = 8.0;
/// Высота полосы урока без шага с проверками.
const FIXED: f32 = (PAD.top + PAD.bottom) as f32 + ROW_GAP + TRANSPORT_ROW;
/// Между шагом и проверками.
const BLOCK_GAP: f32 = 16.0;
/// Проверки занимают не больше этой доли высоты окна; больше — прокручиваются.
const CHECKS_SHARE: f32 = 0.3;
/// Если над полным размером пульта остаётся больше этой доли окна, подробная полоса берёт только её.
const SPARE_SHARE: f32 = 0.15;

/// Страница пульта в окне. Настоящую показывает встроенный браузер, у тестов своя.
pub trait MixerPage {
    fn place(&mut self, place: Place);
    /// Вернуть страницу на её адрес, если она с него ушла.
    fn come_back(&mut self);
    fn events(&mut self) -> Vec<Event>;
}

impl MixerPage for mixpilot_webview::Page {
    fn place(&mut self, place: Place) {
        mixpilot_webview::Page::place(self, place);
    }

    fn come_back(&mut self) {
        mixpilot_webview::Page::come_back(self);
    }

    fn events(&mut self) -> Vec<Event> {
        mixpilot_webview::Page::events(self)
    }
}

/// Открыть страницу в окне. Второе — чем разбудить окно, когда у страницы есть новости.
pub type OpenPage = Box<dyn Fn(Setup, Box<dyn Fn()>) -> Box<dyn MixerPage>>;

/// Полный пульт в этом уроке.
#[derive(Default)]
pub(crate) struct Board {
    /// Полный пульт на экране вместо видео, шага и пульта урока.
    pub(crate) open: bool,
    /// Полоса урока подробная (текст шага, пояснения проверок целиком) или короткая, как решил
    /// ученик; `None` — сама: подробная в большом окне.
    more: Option<bool>,
    page: Option<Opened>,
    /// Почему страницы нет.
    failure: Option<Failure>,
    /// Когда страницу открывали заново после остановки.
    reopened: Option<Instant>,
    /// Место страницы в этом кадре.
    place: Option<Rect>,
    /// Высота шага с проверками в полосе и для чего её намерили.
    row: Option<(Measured, f32)>,
    /// Чем открывать страницу; `None` — нечем: у этой системы встроенного браузера нет.
    opener: Option<OpenPage>,
    /// Где встроенный браузер держит своё.
    folder: PathBuf,
}

struct Opened {
    target: Target,
    page: Box<dyn MixerPage>,
    at: Instant,
    /// Когда страница загрузилась.
    loaded: Option<Instant>,
    /// Страница соединилась с пультом, и на ней он, а не то, что было при съёмке копии.
    ready: bool,
}

/// От чего зависит высота полосы урока.
#[derive(PartialEq)]
struct Measured {
    lesson: String,
    steps: usize,
    checks: usize,
    layout: Layout,
    /// Размер текста и масштаб окна.
    text: f32,
    scale: f32,
}

/// Какую страницу показывать.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    pub(crate) url: String,
    /// Интерфейс Ui24R, а не свой пульт MixPilot.
    ui24r: bool,
    /// Адрес настоящего пульта — на стенде.
    host: Option<String>,
}

impl Target {
    /// Страница пульта для окна на этом компьютере. `None` — показывать нечего: режим пробный или
    /// адрес пульта не задан.
    pub(crate) fn of(status: &Status) -> Option<Target> {
        if status.home {
            // имя, а не 127.0.0.1: с этим адресом интерфейс Ui24R решает, что он в демонстрации, и
            // к пульту не подключается
            return Some(match status.ui24.filter(|ui24| ui24.ready) {
                Some(ui24) => Target {
                    url: format!("http://localhost:{}/mixer.html", ui24.port),
                    ui24r: true,
                    host: None,
                },
                None => Target {
                    url: format!("http://localhost:{}/mixer", status.port.unwrap_or(3000)),
                    ui24r: false,
                    host: None,
                },
            });
        }
        let host = status.mixer_host.as_deref().map(str::trim)?;
        (status.stand() && !status.mock && !host.is_empty()).then(|| Target {
            url: format!("http://{host}/mixer.html"),
            ui24r: true,
            host: Some(host.to_string()),
        })
    }

    /// Надпись на кнопке, которая открывает этот пульт.
    pub(crate) fn name(&self) -> &'static str {
        if self.ui24r {
            "Интерфейс Ui24R"
        } else {
            "Полный пульт"
        }
    }
}

impl Board {
    /// Чем открывать страницу пульта и где ей держать своё.
    pub(crate) fn use_pages(&mut self, folder: PathBuf, opener: OpenPage) {
        self.folder = folder;
        self.opener = Some(opener);
    }

    /// Страница пульта из этого окна подключена к программе или к пульту, как планшет: программа
    /// считает её среди планшетов.
    pub(crate) fn connected(&self) -> bool {
        self.page
            .as_ref()
            .is_some_and(|open| open.ready && open.target.ui24r)
    }

    /// Новый кадр: место страницы пока неизвестно.
    pub(crate) fn begin(&mut self) {
        self.place = None;
    }

    /// Урока больше нет: пульт закрывается, а следующий урок начнётся с видео.
    pub(crate) fn close(&mut self) {
        self.open = false;
        self.more = None;
        self.page = None;
        self.failure = None;
        self.reopened = None;
    }

    /// Показать полный пульт или вернуться к видео.
    pub(crate) fn show(&mut self, open: bool) {
        self.open = open;
        if open {
            // «нет связи» было в прошлый раз — теперь пробуем заново
            self.failure = None;
            if let Some(open) = &mut self.page {
                open.page.come_back();
            }
        }
    }

    /// Полоса урока подробная или короткая.
    pub(crate) fn more(&mut self, more: bool) {
        self.more = Some(more);
    }

    /// Открыть страницу ещё раз.
    pub(crate) fn retry(&mut self) {
        self.page = None;
        self.failure = None;
    }

    /// Что случилось на странице: клавиши урока, нажатые в ней, и ссылки, которые она открывает.
    pub(crate) fn hear(&mut self) -> Vec<Heard> {
        let mut heard = Vec::new();
        let Some(open) = &mut self.page else {
            return heard;
        };
        let mut failure = None;
        for event in open.page.events() {
            match event {
                Event::Message(line) => match line.as_str() {
                    "ready" => open.ready = true,
                    "space" => heard.push(Heard::Play),
                    "step-back" => heard.push(Heard::Step(-1)),
                    "step-next" => heard.push(Heard::Step(1)),
                    _ => {}
                },
                Event::Loaded => open.loaded = Some(Instant::now()),
                Event::Outside(url) => heard.push(Heard::Link(url)),
                Event::Failed(why) => failure = Some(why),
            }
        }
        if let Some(why) = failure {
            self.page = None;
            // страница работала и остановилась: один раз открываем её сами
            let again = why == Failure::Stopped && self.reopened.is_none_or(|at| at.elapsed() > REOPEN_EVERY);
            if again {
                self.reopened = Some(Instant::now());
            } else {
                self.failure = Some(why);
            }
        }
        heard
    }

    /// Поставить страницу на её место в этом кадре. `covered` — окно показывает поверх экрана своё.
    pub(crate) fn settle(&mut self, ctx: &egui::Context, covered: bool) {
        let Some(open) = &mut self.page else {
            return;
        };
        let scale = ctx.pixels_per_point();
        let place = match self.place {
            Some(rect) if open.shows() && !covered => Place::Shown(area(rect, scale)),
            Some(rect) if !open.shows() => Place::Aside(area(rect, scale)),
            _ => Place::Hidden,
        };
        open.page.place(place);
    }

    /// Окно свёрнуто: страница не рисует.
    pub(crate) fn hide(&mut self) {
        if let Some(open) = &mut self.page {
            open.page.place(Place::Hidden);
        }
    }

    /// Открыть страницу, если её ещё нет или пульт теперь по другому адресу.
    fn follow(&mut self, ctx: &egui::Context, target: &Target) {
        if self.page.as_ref().is_some_and(|open| open.target != *target) {
            self.retry();
        }
        if self.page.is_some() || self.failure.is_some() {
            return;
        }
        let Some(opener) = &self.opener else {
            self.failure = Some(Failure::NoRuntime);
            return;
        };
        let setup = Setup {
            url: target.url.clone(),
            script: SCRIPT.into(),
            folder: self.folder.clone(),
            background: GROUND,
        };
        let wake = ctx.clone();
        self.page = Some(Opened {
            target: target.clone(),
            page: opener(setup, Box::new(move || wake.request_repaint())),
            at: Instant::now(),
            loaded: None,
            ready: false,
        });
    }
}

impl Opened {
    /// Страницу пора показывать.
    fn shows(&self) -> bool {
        self.ready || self.loaded.is_some_and(|at| at.elapsed() >= READY_WAIT)
    }
}

/// Что сделали на странице пульта.
pub(crate) enum Heard {
    /// Пробел: старт и стоп.
    Play,
    /// PageUp и PageDown: к соседнему шагу.
    Step(i32),
    /// Ссылка для браузера.
    Link(String),
}

/// Прямоугольник окна в пикселях экрана. Соседние прямоугольники сходятся точно: округляются края,
/// а не размеры.
fn area(rect: Rect, scale: f32) -> Area {
    let px = |v: f32| (v * scale).round() as i32;
    let (left, top) = (px(rect.left()), px(rect.top()));
    Area {
        left,
        top,
        width: (px(rect.right()) - left).max(1),
        height: (px(rect.bottom()) - top).max(1),
    }
}

/// Как разложена полоса урока.
#[derive(Clone, Copy, PartialEq)]
struct Layout {
    /// Подробная: с текстом шага.
    more: bool,
    /// Ширина шага слева и проверок справа от него.
    step: f32,
    checks: f32,
    /// Выше этого шаг с проверками не растёт, а прокручивается.
    most: f32,
}

impl Layout {
    fn of(full: Rect, more: Option<bool>) -> Layout {
        let more = more.unwrap_or(full.width() >= ROOMY.x && full.height() >= ROOMY.y);
        let width = full.width() - PAD.sum().x;
        // шаг слева: коротко — номер и название, подробно — ещё и что сделать
        let step = if more {
            (width * 0.34).clamp(300.0, 660.0)
        } else {
            (width * 0.2).clamp(220.0, 320.0)
        };
        // в большом окне подробной полосе — всё, что остаётся сверх полного размера пульта
        let spare = full.height() - FIXED - PAGE_COMFORT;
        let most = if more && spare > full.height() * SPARE_SHARE {
            spare
        } else {
            full.height() * CHECKS_SHARE
        };
        Layout {
            more,
            step,
            checks: width - step - BLOCK_GAP,
            most,
        }
    }
}

/// Экран полного пульта: страница сверху во всю ширину, полоса урока внизу.
pub(crate) fn screen(app: &mut StudentApp, ui: &mut Ui, session: &Session, actions: &mut Vec<Action>) {
    let full = ui.available_rect_before_wrap();
    let layout = Layout::of(full, app.full.more);
    let row = row_height(app, ui, session, layout);
    let strip = Rect::from_min_max(pos2(full.left(), full.bottom() - FIXED - row), full.max);
    let page = Rect::from_min_max(full.min, pos2(full.right(), strip.top()));
    page_place(app, ui, page, actions);

    let inside = strip - PAD;
    let (above, below) = inside.split_top_bottom_at_y(inside.top() + row);
    let (step, checks) = above.split_left_right_at_x(above.left() + layout.step);
    let checks = checks.with_min_x(checks.left() + BLOCK_GAP);
    let part = |rect: Rect, name: &str| {
        UiBuilder::new()
            .id_salt(name.to_string())
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min))
    };
    let now = steps::now(session);
    ui.scope_builder(part(step, "full-step"), |ui| {
        egui::ScrollArea::vertical()
            .id_salt("full-step-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                step_block(ui, session, &now, layout.more, hint(app, session), actions);
            });
    });
    if let steps::Now::Step { step, .. } = &now {
        let list: Vec<&Check> = session.checks_of(&step.id).collect();
        let grid = Grid::fit(ui, &list, layout);
        ui.scope_builder(part(checks, "full-checks"), |ui| {
            egui::ScrollArea::vertical()
                .id_salt("full-checks-scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if let Some(file) = grid.show(ui) {
                        actions.push(Action::Theory(file));
                    }
                });
        });
    }
    ui.scope_builder(
        part(below.with_min_y(below.top() + ROW_GAP), "full-transport"),
        |ui| {
            let video = app.has_video();
            lesson::song_row(app, ui, session, actions, |ui, actions| {
                if back_button(ui, if video { "К видео" } else { "К уроку" }) {
                    actions.push(Action::FullMixer(false));
                }
                if session.at_end {
                    ui.add_space(4.0);
                    lesson::finish_button(ui, actions);
                }
            });
        },
    );
    ui.advance_cursor_after_rect(full);
}

/// Высота шага с проверками: столько, сколько нужно самому высокому шагу урока. Она одна на весь
/// урок: иначе вместе с ней меняла бы размер и страница пульта, прямо под рукой посреди песни.
fn row_height(app: &mut StudentApp, ui: &mut Ui, session: &Session, layout: Layout) -> f32 {
    let measured = Measured {
        lesson: session.lesson_id.clone(),
        steps: session.steps.len(),
        checks: session.checks.len(),
        layout,
        text: theme::body_size(ui.style()),
        scale: ui.pixels_per_point(),
    };
    if let Some((of, height)) = &app.full.row {
        if *of == measured {
            return *height;
        }
    }
    let corner = ui.max_rect().min;
    let mut tallest = 0.0_f32;
    for (i, step) in session.steps.iter().enumerate() {
        let checks: Vec<&Check> = session.checks_of(&step.id).collect();
        tallest = tallest.max(Grid::fit(ui, &checks, layout).height);
        // шаг меряется так же, как рисуется, только его не видно
        let now = steps::Now::Step {
            number: i + 1,
            step,
            next: None,
        };
        let place = UiBuilder::new()
            .id_salt(("full-measure", i))
            .max_rect(Rect::from_min_size(corner, vec2(layout.step, f32::INFINITY)))
            .layout(egui::Layout::top_down(egui::Align::Min))
            .invisible();
        let mut ui = ui.new_child(place);
        step_block(
            &mut ui,
            session,
            &now,
            layout.more,
            Some(BEFORE_PLAY),
            &mut Vec::new(),
        );
        tallest = tallest.max(ui.min_rect().height());
    }
    let height = tallest.min(layout.most).ceil();
    app.full.row = Some((measured, height));
    // кадр рисуется ещё раз, уже без того, что было нужно только для меры
    ui.ctx().request_discard("полоса урока под пультом: высота");
    height
}

/// «К видео»: в правом нижнем углу, где была кнопка, открывшая пульт.
fn back_button(ui: &mut Ui, name: &str) -> bool {
    let response = ui.add(
        theme::primary_button(RichText::new(name).font(theme::strong(theme::body_size(ui.style()))))
            .min_size(vec2(148.0, TRANSPORT_ROW)),
    );
    let icon = Rect::from_center_size(
        pos2(response.rect.left() + 26.0, response.rect.center().y),
        vec2(20.0, 15.0),
    );
    lesson::video_icon(ui.painter(), icon, theme::on_accent());
    response.clicked()
}

/// Подсказка под названием шага, пока песню ещё не включали.
const BEFORE_PLAY: Hint = Hint::Play("▶ или пробел — и проверки пойдут");

/// Подсказка под названием шага — одна строка.
#[derive(Clone, Copy)]
enum Hint {
    Play(&'static str),
    End(&'static str),
}

fn hint(app: &StudentApp, session: &Session) -> Option<Hint> {
    if session.at_end {
        Some(Hint::End("Запись закончилась"))
    } else if !session.ever_played && !app.playing() {
        Some(BEFORE_PLAY)
    } else {
        None
    }
}

/// Шаг, который идёт сейчас: номер, время, название; подробно — ещё и что сделать.
fn step_block(
    ui: &mut Ui,
    session: &Session,
    now: &steps::Now,
    more: bool,
    hint: Option<Hint>,
    actions: &mut Vec<Action>,
) {
    let size = theme::body_size(ui.style());
    let small = |text: String, color: Color32| RichText::new(text).color(color).size(size - 1.5);
    ui.spacing_mut().item_spacing.y = 2.0;
    let title = |ui: &mut Ui, text: &str| {
        let text = RichText::new(text).font(theme::strong(if more { 18.0 } else { 15.5 }));
        ui.add(Label::new(text).wrap());
    };
    match now {
        steps::Now::Step { number, step, .. } => {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let again = step.attempt > 1;
                // коротко — одна строка: время шага видно и на полосе песни
                let number = if again && !more {
                    format!("Шаг {number} из {}", session.steps.len())
                } else {
                    steps::number_text(session, step, *number)
                };
                ui.label(small(number, theme::text_dim()));
                if again {
                    ui.label(small(format!(" · попытка {}", step.attempt), theme::warning()));
                }
                ui.add_space(10.0);
                let word = if more {
                    "короче"
                } else {
                    "подробнее"
                };
                if ui.link(small(word.into(), theme::accent())).clicked() {
                    actions.push(Action::FullMixerMore(!more));
                }
            });
            title(ui, &step.title);
            if more && !step.text.trim().is_empty() {
                ui.add_space(4.0);
                markdown::show(ui, &step.text);
            }
        }
        steps::Now::Outside { head, next } => {
            title(ui, head);
            if let Some(next) = next {
                let text = format!("Дальше: {} с {}", next.title, crate::timeline::mmss(next.from));
                ui.add(Label::new(small(text, theme::text_dim())).wrap());
            }
        }
    }
    if let Some(hint) = hint {
        let (text, color) = match hint {
            Hint::Play(text) => (text, theme::accent()),
            Hint::End(text) => (text, theme::warning()),
        };
        ui.add(Label::new(small(text.into(), color)).truncate());
    }
}

/// Поля плашки проверки, значок итога и просветы.
const CHIP_PAD: egui::Vec2 = egui::Vec2::new(10.0, 6.0);
const CHIP_MARK: f32 = 14.0;
const CHIP_MARK_GAP: f32 = 7.0;
const CHIP_GAP: f32 = 6.0;
/// Плашка не уже этого: иначе проверка рассыпается на короткие строки.
const CHIP_LEAST: f32 = 170.0;

/// Проверка в полосе: что нужно и что с ней сейчас.
struct Chip<'a> {
    check: &'a Check,
    message: Arc<Galley>,
    now: Option<Arc<Galley>>,
    /// «Теория» у невыполненной проверки.
    theory: Option<(&'a String, Arc<Galley>)>,
    /// Место под то, что с проверкой сейчас: оно есть и у пустой, чтобы плашка не росла посреди шага.
    reserved: f32,
}

impl<'a> Chip<'a> {
    /// `rows` — сколько строк отдать на то, что с проверкой сейчас, `more` — писать ли подробно.
    fn new(ui: &Ui, check: &'a Check, width: f32, rows: usize, more: bool) -> Chip<'a> {
        let size = theme::body_size(ui.style());
        let width = (width - 2.0 * CHIP_PAD.x - CHIP_MARK - CHIP_MARK_GAP).max(40.0);
        let format = |size: f32, color: Color32| TextFormat::simple(FontId::proportional(size), color);
        let lay = |parts: &[(&str, TextFormat)], width: f32, rows: usize| {
            let mut job = LayoutJob::default();
            for (text, format) in parts {
                job.append(text, 0.0, format.clone());
            }
            job.wrap = TextWrapping {
                max_width: width,
                max_rows: rows,
                ..TextWrapping::default()
            };
            ui.painter().layout_job(job)
        };
        let small = format(size - 1.5, theme::text_dim());
        let message = lay(
            &[(check.message.as_str(), format(size - 0.5, theme::text()))],
            width,
            usize::MAX,
        );
        let blank = "Ж\n".repeat(rows);
        let reserved = if rows == 0 {
            0.0
        } else {
            lay(&[(blank.trim_end(), small.clone())], f32::INFINITY, rows)
                .size()
                .y
        };
        let theory = steps::theory_of(check).filter(|_| rows > 0).map(|file| {
            let link = format(size - 1.5, theme::accent());
            (file, lay(&[("Теория", link)], f32::INFINITY, 1))
        });
        // ссылка стоит в конце пояснения
        let taken = theory.as_ref().map_or(0.0, |(_, link)| link.size().x + 12.0);
        let mut now = steps::now_text(check, more);
        if more && check.severity == "soft" {
            let rest = if now.is_empty() { "" } else { " · " };
            now = format!("мягкая{rest}{now}");
        }
        let now = (rows > 0 && !now.is_empty())
            .then(|| lay(&[(now.as_str(), small)], (width - taken).max(40.0), rows));
        Chip {
            check,
            message,
            now,
            theory,
            reserved,
        }
    }

    fn height(&self) -> f32 {
        self.message.size().y + self.reserved + 2.0 * CHIP_PAD.y
    }

    /// Нарисовать плашку. Возвращает файл теории, который попросили открыть.
    fn show(&self, ui: &mut Ui, rect: Rect) -> Option<String> {
        let (fill, edge) = steps::row_colors(self.check.status);
        let response = ui.interact(rect, Id::unique(("full-check", &self.check.id)), Sense::hover());
        // для экранного диктора и тестов итог проверки — словами
        response.widget_info(|| {
            let status = steps::status_word(self.check.status);
            WidgetInfo::labeled(Role::Label, true, format!("{}: {status}", self.check.message))
        });
        let painter = ui.painter();
        painter.rect_filled(rect, theme::RADIUS, fill);
        painter.rect_stroke(rect, theme::RADIUS, Stroke::new(1.0, edge), StrokeKind::Inside);
        let inside = rect.shrink2(CHIP_PAD);
        let line = self.message.rows.first().map_or(CHIP_MARK, |row| row.height());
        let mark = Rect::from_center_size(
            pos2(inside.left() + CHIP_MARK / 2.0, inside.top() + line / 2.0),
            vec2(CHIP_MARK, CHIP_MARK),
        );
        steps::check_mark(painter, mark, self.check.status);
        let left = inside.left() + CHIP_MARK + CHIP_MARK_GAP;
        painter.galley(pos2(left, inside.top()), self.message.clone(), theme::text());
        let below = inside.top() + self.message.size().y;
        if let Some(now) = &self.now {
            painter.galley(pos2(left, below), now.clone(), theme::text_dim());
        }
        let (file, link) = self.theory.as_ref()?;
        let at = Rect::from_min_size(pos2(inside.right() - link.size().x, below), link.size());
        let link_id = Id::unique(("full-theory", &self.check.id));
        let response = ui.interact(at.expand(3.0), link_id, Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Link, true, "Теория"));
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        ui.painter().galley(at.min, link.clone(), theme::accent());
        if response.hovered() {
            ui.painter()
                .hline(at.x_range(), at.bottom() - 1.0, Stroke::new(1.0, theme::accent()));
        }
        response.clicked().then(|| (*file).clone())
    }
}

/// Проверки шага плашками в несколько столбцов.
struct Grid<'a> {
    rows: Vec<(f32, Vec<Chip<'a>>)>,
    column: f32,
    height: f32,
}

impl<'a> Grid<'a> {
    /// Разложить проверки так, чтобы полоса вышла ниже всего: столбцов столько, сколько для этого
    /// нужно. На то, что с проверкой сейчас, — одна строка, подробно — две; если так выше, чем можно,
    /// этих строк меньше или нет вовсе.
    fn fit(ui: &Ui, checks: &[&'a Check], layout: Layout) -> Grid<'a> {
        let Layout {
            more,
            checks: width,
            most,
            ..
        } = layout;
        let lines: &[usize] = if more { &[2, 1, 0] } else { &[1, 0] };
        let mut best = Grid::lay(ui, checks, width, 1, 0, more);
        for &rows in lines {
            let columns = 1..=checks.len().max(1);
            let grid = columns
                .filter(|n| *n == 1 || chip_width(width, *n) >= CHIP_LEAST)
                .map(|n| Grid::lay(ui, checks, width, n, rows, more))
                // одинаковой высоты — та, где столбцов меньше: плашки шире
                .reduce(|best, next| {
                    if next.height < best.height - 0.5 {
                        next
                    } else {
                        best
                    }
                });
            if let Some(grid) = grid {
                let fits = grid.height <= most;
                best = grid;
                if fits {
                    break;
                }
            }
        }
        best
    }

    fn lay(ui: &Ui, checks: &[&'a Check], width: f32, columns: usize, rows: usize, more: bool) -> Grid<'a> {
        let column = chip_width(width, columns);
        let rows: Vec<(f32, Vec<Chip>)> = checks
            .chunks(columns)
            .map(|line| {
                let chips: Vec<Chip> = line
                    .iter()
                    .map(|c| Chip::new(ui, c, column, rows, more))
                    .collect();
                let height = chips.iter().map(Chip::height).fold(0.0, f32::max).ceil();
                (height, chips)
            })
            .collect();
        let gaps = CHIP_GAP * rows.len().saturating_sub(1) as f32;
        let height = rows.iter().map(|(height, _)| height).sum::<f32>() + gaps;
        Grid { rows, column, height }
    }

    /// Нарисовать проверки. Возвращает файл теории, который попросили открыть.
    fn show(&self, ui: &mut Ui) -> Option<String> {
        let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), self.height), Sense::hover());
        let mut theory = None;
        let mut top = all.top();
        for (height, chips) in &self.rows {
            for (k, chip) in chips.iter().enumerate() {
                let left = all.left() + k as f32 * (self.column + CHIP_GAP);
                let rect = Rect::from_min_size(pos2(left, top), vec2(self.column, *height));
                theory = chip.show(ui, rect).or(theory);
            }
            top += height + CHIP_GAP;
        }
        theory
    }
}

fn chip_width(width: f32, columns: usize) -> f32 {
    ((width - CHIP_GAP * (columns - 1) as f32) / columns as f32).floor()
}

/// Место страницы: она сама ляжет сюда поверх окна, а пока её нет — что с ней.
fn page_place(app: &mut StudentApp, ui: &mut Ui, rect: Rect, actions: &mut Vec<Action>) {
    let ground = Color32::from_rgb(GROUND[0], GROUND[1], GROUND[2]);
    ui.painter().rect_filled(rect, 0.0, ground);
    app.full.place = Some(rect);
    let target = app.status.as_ref().and_then(Target::of);
    let Some(target) = target else {
        return;
    };
    app.full.follow(ui.ctx(), &target);
    let ctx = ui.ctx().clone();
    if let Some(open) = &app.full.page {
        if open.shows() {
            return;
        }
        // страница показывается по времени, даже если сама ничего не сказала
        ctx.request_repaint_after(Duration::from_millis(100));
    }
    let slow = app
        .full
        .page
        .as_ref()
        .is_some_and(|open| open.at.elapsed() >= SLOW);
    let failure = app.full.failure.clone();
    let place = Rect::from_center_size(
        rect.center(),
        vec2(
            (rect.width() - 40.0).clamp(200.0, 560.0),
            (rect.height() - 20.0).max(60.0),
        ),
    );
    ui.scope_builder(UiBuilder::new().id_salt("full-page").max_rect(place), |ui| {
        if failure.is_none() && !slow {
            let line = 24.0;
            ui.add_space((ui.available_height() - line) / 2.0);
            ui.vertical_centered(|ui| {
                ui.horizontal(|ui| {
                    let text = RichText::new("Открываю пульт…").color(Color32::from_gray(0xd8));
                    let width = 160.0;
                    ui.add_space((ui.available_width() - width).max(0.0) / 2.0);
                    ui.add(egui::Spinner::new().color(Color32::from_gray(0xd8)));
                    ui.label(text);
                });
            });
            return;
        }
        let words = words(failure.as_ref(), &target);
        trouble(ui, &words, &target, actions);
    });
}

/// Что сказать, когда пульта на экране нет.
struct Words {
    head: String,
    text: String,
    /// Кнопка «Скачать WebView2».
    runtime: bool,
}

fn words(failure: Option<&Failure>, target: &Target) -> Words {
    let mixer = match &target.host {
        Some(host) => {
            let permission = match Os::HERE {
                Os::MacOs => {
                    " И что Mac пускает MixPilot к устройствам сети: «Системные настройки» → \
                     «Конфиденциальность и безопасность» → «Локальная сеть»."
                }
                _ => "",
            };
            format!(
                "Проверь, что пульт {host} включён и в одной сети с этим компьютером, а его адрес в MixPilot \
                 верный.{permission}"
            )
        }
        None => "Пульт отдаёт сама программа MixPilot. Если не помогает, перезапусти её.".into(),
    };
    match failure {
        Some(Failure::NoRuntime) => Words {
            head: "Чтобы показать пульт здесь, нужен WebView2".into(),
            text: "Это часть Windows от Microsoft, а на этом компьютере её нет. Скачай и установи её, \
                   потом нажми «Попробовать ещё раз». Или открой пульт в браузере."
                .into(),
            runtime: true,
        },
        Some(Failure::Start(why)) => Words {
            head: "Пульт здесь не открылся".into(),
            text: format!(
                "Встроенный браузер не запустился: {why}. Пульт можно открыть и в браузере компьютера."
            ),
            runtime: false,
        },
        Some(Failure::Address(why)) => Words {
            head: format!("Пульт не отвечает: {why}"),
            text: mixer,
            runtime: false,
        },
        Some(Failure::Stopped) => Words {
            head: "Страница пульта остановилась".into(),
            text: "Открой её ещё раз: настройки пульта на месте.".into(),
            runtime: false,
        },
        None => Words {
            head: "Пульт открывается дольше обычного…".into(),
            text: mixer,
            runtime: false,
        },
    }
}

/// Плитка посреди места пульта: что случилось и что сделать.
fn trouble(ui: &mut Ui, words: &Words, target: &Target, actions: &mut Vec<Action>) {
    let id = Id::unique("full-trouble-height");
    let tall: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(170.0);
    ui.add_space(((ui.available_height() - tall) / 2.0).max(0.0));
    let tile = theme::tile_frame()
        .inner_margin(Margin::symmetric(22, 18))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(Label::new(RichText::new(&words.head).font(theme::strong(17.0))).wrap());
            ui.add_space(4.0);
            ui.add(Label::new(RichText::new(&words.text).color(theme::text_dim())).wrap());
            ui.add_space(12.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                if words.runtime && ui.add(screens::primary("Скачать WebView2")).clicked() {
                    actions.push(Action::OpenSite(RUNTIME_SITE.into()));
                }
                let again = if words.runtime {
                    egui::Button::new("Попробовать ещё раз")
                } else {
                    screens::primary("Попробовать ещё раз")
                };
                if ui.add(again).clicked() {
                    actions.push(Action::FullMixerRetry);
                }
                if ui.button("Открыть пульт в браузере").clicked() {
                    actions.push(Action::OpenSite(target.url.clone()));
                }
            });
        });
    let height = tile.response.rect.height();
    if (height - tall).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(id, height));
        ui.ctx().request_discard("плитка посреди места пульта");
    }
}
