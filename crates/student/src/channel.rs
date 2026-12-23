//! Панель канала виртуального пульта дома: EQ с кривой, гейт, компрессор, де-эссер, посылы на
//! эффекты, панорама и фаза одного канала — то же, что на странице `/mixer`, но в окне.
//! Открывается щелчком по имени канала на пульте урока и встаёт в боковую колонку на место шагов
//! урока.
//!
//! Выглядит панель как экран цифрового пульта: у EQ — кривая с цветными полосами, ручки полос
//! на ней тянут мышью; у компрессора и гейта — график «вход и выход» и метр сжатия; у де-эссера —
//! вырез, который он делает на «с» и «ш»; под графиками — ручки-крутилки с подписью и значением.
//!
//! Ручки ходят положениями 0…1, как ручки пульта Ui24R, и уходят программе командой `mixer-set`.
//! Подписи в единицах (Гц, дБ, мс) и кривую EQ окно берёт из панели, которую присылает программа:
//! шкалы пульта считает она. Ручка полосы на кривой — это две ручки пульта, положенные на поле
//! графика: ход частоты лежит по его ширине, ход усиления — по высоте.

use crate::mirror::{db_text, Knob};
use crate::model::{
    Band, ChannelDetail, CheckStatus, CompUnits, DeesserUnits, Detail, DetailUnits, EqUnits, FxStrip,
    GateUnits, SendUnits,
};
use crate::steps;
use egui::{
    pos2, vec2, Align2, Color32, Event, FontId, Id, MouseWheelSource, MouseWheelUnit, Pos2, Rect, Response,
    RichText, Role, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, WidgetInfo,
};
use mixpilot_ui::graph::{self, FreqPlot, Handle, LevelPlot, Mark};
use mixpilot_ui::{knob, theme};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::f64::consts::{PI, SQRT_2};

/// Чья панель: канала или эффекта FX (номера с единицы) или мастера.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    Channel(u32),
    Master,
    Fx(u32),
}

impl Target {
    /// Подписаться на панель: что сказать программе.
    pub fn request(self) -> Value {
        match self {
            Target::Channel(channel) => json!({ "type": "mixer-detail", "channel": channel }),
            Target::Master => json!({ "type": "mixer-detail", "master": true }),
            Target::Fx(fx) => json!({ "type": "mixer-detail", "fx": fx }),
        }
    }

    /// Панель от программы — это панель этой цели.
    pub fn matches(self, detail: &Detail) -> bool {
        match (self, detail) {
            (Target::Channel(n), Detail::Channel(d)) => d.channel == n,
            (Target::Master, Detail::Master(_)) => true,
            (Target::Fx(k), Detail::Fx(d)) => d.fx == k,
            _ => false,
        }
    }
}

/// Открытая панель: канала, мастера или эффекта.
#[derive(Debug, Clone, PartialEq)]
pub struct Panel {
    pub target: Target,
    /// Имя с полосы пульта: его видно, пока программа не прислала панель.
    pub name: String,
    /// Панель от программы; `None` — ещё не пришла.
    pub detail: Option<Detail>,
}

impl Panel {
    pub fn new(target: Target, name: String) -> Panel {
        Panel {
            target,
            name,
            detail: None,
        }
    }

    /// Номер канала, если это панель канала.
    pub fn channel(&self) -> Option<u32> {
        match self.target {
            Target::Channel(n) => Some(n),
            _ => None,
        }
    }
}

/// Что сейчас происходит на пульте с открытой панелью: метры и возвраты эффектов.
#[derive(Debug, Clone, Copy, Default)]
pub struct Live<'a> {
    /// Сжатие компрессора канала (у панели мастера — мастера) сейчас, доля 0…1 (×20 дБ).
    pub gr: f64,
    /// Уровень на входе канала (у мастера — до его обработки) сейчас, дБFS; `None` — сигнала нет.
    pub pre: Option<f64>,
    /// На сколько де-эссер канала сейчас убавляет середину своей полосы, доля 0…1 (×20 дБ).
    pub deesser: f64,
    /// Возвраты эффектов пульта: по ним видно, слышен ли посыл.
    pub fx: &'a [FxStrip],
}

/// Сколько держать своё положение ручки после того, как её отпустили: пока программа не
/// пришлёт новое.
const HOLD_SECONDS: f64 = 0.6;

/// Вкладка панели, как на Ui24R: EQ, гейт, компрессор, де-эссер, посылы (с панорамой и фазой
/// канала).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Tab {
    #[default]
    Eq,
    Gate,
    Comp,
    Deesser,
    Sends,
}

/// Панель шире этого — график и ручки рядом, уже — столбиком.
const WIDE: f32 = 520.0;

/// Сколько высоты нужно странице панели вместе с шапкой: от этого шапка плотнее или короче, а
/// место остаётся ручкам.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Need {
    /// Панель ниже этого — ряды шапки ближе друг к другу, а ряд страницы, который стоял под
    /// заголовком, встаёт рядом с ним ([`Head::beside`]). Так на ноутбуке 1920×1080 при 150 %.
    pub roomy: f32,
    /// Ниже этого (низкое окно, крупный текст) — шапка одной строкой: назад, заголовок и вкладки;
    /// шаг урока тогда в подсказке у «← К шагам урока».
    pub tight: f32,
}

impl Need {
    /// То же для страницы с компрессором на панели шириной `width`: где пять его ручек рядом с
    /// графиком в один ряд не встают, плотной шапке нужно место для двух.
    pub fn with_comp(self, width: f32) -> Need {
        let two_rows = if width >= COMP_ABREAST { 0.0 } else { 256.0 };
        Need {
            tight: self.tight.max(two_rows),
            ..self
        }
    }
}

/// Канал: в обычной шапке помещается компрессор с ручками в два ряда, в плотной — кривая EQ
/// высотой 70 с ручками под ней.
const NEED: Need = Need {
    roomy: 274.0,
    tight: 222.0,
};

/// Вкладке осталось меньше этого — её график ниже обычного.
const LOW: f32 = 156.0;

/// Высота строки шапки с заголовком и вкладками.
const HEAD_ROW: f32 = 32.0;
/// Зазор между заголовком, рядом страницы рядом с ним и вкладками.
const BESIDE_GAP: f32 = 14.0;

/// Края поля кривой EQ: ход ручки частоты (20 Гц…22 кГц) лежит по ширине поля, ход ручки
/// усиления (±20 дБ) — по его высоте.
pub(crate) const EQ_LOW_HZ: f64 = 20.0;
pub(crate) const EQ_HIGH_HZ: f64 = 22_050.0;
const EQ_SPAN_DB: f64 = 20.0;
/// Фильтр, ручку которого на кривой довели почти до края, выключается: ближе этой доли хода.
const FILTER_SNAP: f64 = 0.012;
/// Один щелчок колеса мыши над ручкой полосы на кривой — такая доля хода её Q.
const Q_WHEEL_STEP: f64 = 0.02;

/// Диаметр ручки-крутилки в ряду под кривой EQ; в просторной панели — крупнее.
const DIAL: f32 = 36.0;
const DIAL_BIG: f32 = 44.0;
/// Панель выше и шире этого — просторная: ручки под кривой EQ крупные.
const ROOMY: Vec2 = vec2(600.0, 380.0);
/// Ширина места под ручку в ряду EQ: на столько шире самой ручки, от и до.
const CELL_LEAST: f32 = 12.0;
const CELL_MOST: f32 = 30.0;
/// Промежуток между группами ручек EQ и между ручками в группе.
const GROUP_GAP: f32 = 14.0;
const CELL_GAP: f32 = 2.0;
/// Ширина места под кнопки среза HPF «12 | 24».
const SLOPE_W: f32 = 48.0;
/// Ширина кнопки полосы («1 · 120 Гц») в узкой панели и номера полосы в широкой.
const CHIP_W: f32 = 84.0;
const BADGE_W: f32 = 20.0;
/// Панель шире этого — под кривой ручки всех четырёх полос диаметром `dial`; уже — ручки
/// выбранной полосы.
const fn all_bands(dial: f32) -> f32 {
    14.0 * (dial + CELL_LEAST) + 2.0 * CELL_GAP + SLOPE_W + 4.0 * (BADGE_W + 3.0 * CELL_GAP) + 5.0 * GROUP_GAP
}

/// Края графика «вход и выход» компрессора и гейта, дБFS.
const LEVEL_LOW_DB: f64 = -60.0;
const LEVEL_HIGH_DB: f64 = 6.0;
/// Ширина мягкого колена компрессора пульта, дБ (`crates/console`, `comp_knee`).
const SOFT_KNEE_DB: f64 = 12.0;
/// Низ шкалы метра сжатия, дБ.
const REDUCTION_MOST_DB: f32 = 20.0;
/// Ширина метра сжатия рядом с графиком компрессора.
const METER_W: f32 = 50.0;
/// За сколько секунд точка уровня и метр сжатия доходят до нового значения: метры от программы
/// приходят раз пять в секунду, между ними рисунок идёт плавно.
const GLIDE: f32 = 0.15;

/// Размер выключателя раздела.
const POWER: Vec2 = vec2(62.0, 24.0);
/// Место под полосу прокрутки справа, когда панель не помещается по высоте.
const SCROLL_ROOM: f32 = 12.0;

/// Нарисовать панель на месте шага урока. `live` — метры канала (мастера) сейчас; `step` — шаг
/// урока, который идёт сейчас, одной строкой и итоги его проверок ([`steps::brief`]), чтобы
/// видеть, засчитано ли то, что крутишь. У канала ручки — на вкладках EQ, Гейт, Компрессор,
/// Де-эссер, Посылы, у мастера — EQ и Компрессор, у эффекта — одна страница: каждая помещается без
/// прокрутки. Возвращает, что сделали с ручками; закрыли панель — [`Knob::Close`].
pub fn show(ui: &mut Ui, panel: &Panel, live: &Live, step: Option<&(String, Vec<CheckStatus>)>) -> Vec<Knob> {
    let mut knobs = Vec::new();
    let room = ui.available_height();
    // панель не поместилась в прошлом кадре — справа место под полосу прокрутки: иначе она ляжет
    // на ручки
    let fits_id = ui.make_persistent_id("channel-fits");
    let fits = ui.data(|d| d.get_temp::<bool>(fits_id)).unwrap_or(true);
    if !fits {
        ui.set_max_width((ui.available_width() - SCROLL_ROOM).max(0.0));
    }
    let name = |detail_name: Option<&str>| {
        detail_name
            .filter(|n| !n.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| panel.name.clone())
    };
    let open = Open { step, fits };
    match (panel.target, &panel.detail) {
        (Target::Master, detail) => {
            let detail = match detail {
                Some(Detail::Master(d)) => Some(d.as_ref()),
                _ => None,
            };
            crate::master::show(ui, detail, live, &open, &mut knobs);
        }
        (Target::Fx(_), detail) => {
            let detail = match detail {
                Some(Detail::Fx(d)) => Some(d.as_ref()),
                _ => None,
            };
            crate::effect::show(ui, &panel.name, detail, live, &open, &mut knobs);
        }
        (Target::Channel(channel), detail) => {
            let detail = match detail {
                Some(Detail::Channel(d)) => Some(d.as_ref()),
                _ => None,
            };
            let title = format!("Канал {channel} · {}", name(detail.map(|d| d.name.as_str())));
            channel_panel(ui, &title, detail, live, &open, &mut knobs);
        }
    }
    let fits = ui.min_rect().height() <= room + 0.5;
    ui.data_mut(|d| d.insert_temp(fits_id, fits));
    knobs
}

/// Что панели нужно знать о месте, где её рисуют.
pub(crate) struct Open<'a> {
    /// Шаг урока строкой и итоги его проверок.
    pub step: Option<&'a (String, Vec<CheckStatus>)>,
    /// Панель целиком помещалась в прошлом кадре: колесо мыши крутит ручки (иначе прокручивает).
    pub fits: bool,
}

/// Что написано в шапке панели.
pub(crate) struct Heading<'a> {
    pub title: &'a str,
    /// Заголовок, рядом с которым встал ряд страницы: того, что видно в самом ряду, в нём нет.
    pub short: &'a str,
    /// Под этим именем помнится выбранная вкладка.
    pub id: &'a str,
    pub need: Need,
    /// Ширина ряда страницы, который в плотной шапке встаёт рядом с заголовком; 0 — такого нет.
    pub row: f32,
}

/// Шапка панели, как она встала.
pub(crate) struct Head {
    /// Панель шире [`WIDE`]: график и ручки рядом.
    pub wide: bool,
    /// Вкладке осталось мало высоты ([`LOW`]).
    pub low: bool,
    /// Место рядом с заголовком для ряда страницы ([`Heading::row`]), если шапка плотная и ряд там
    /// помещается; иначе он стоит под шапкой.
    pub beside: Option<Rect>,
}

/// Как стоит шапка панели.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Form {
    /// Два ряда с обычными промежутками.
    Roomy,
    /// Два ряда поближе.
    Tight,
    /// Одна строка.
    Line,
}

/// Шапка панели: «← К шагам урока» и шаг урока строкой, под ними — заголовок и вкладки `tabs`
/// (в низкой панели — всё одной строкой, см. [`Need`]). Вкладка, выбранная под именем
/// `heading.id`, — в `tab`; если её сейчас нет среди `tabs`, `tab` остаётся, каким был, а выбор
/// помнится. Нажали «назад» — в `knobs` [`Knob::Close`].
pub(crate) fn head<T>(
    ui: &mut Ui,
    heading: &Heading,
    tabs: &[(T, &str)],
    tab: &mut T,
    open: &Open,
    knobs: &mut Vec<Knob>,
) -> Head
where
    T: Copy + PartialEq + Send + Sync + 'static,
{
    let room = ui.available_height();
    let wide = ui.available_width() >= WIDE;
    let form = if !wide || room >= heading.need.roomy {
        Form::Roomy
    } else if room >= heading.need.tight {
        Form::Tight
    } else {
        Form::Line
    };
    let beside = heading.row > 0.0 && form != Form::Roomy;
    let step = open.step;
    let spacing = ui.spacing().item_spacing.y;
    if form == Form::Tight {
        ui.spacing_mut().item_spacing.y = 4.0;
    }
    // ряд 1: назад к шагу и сам шаг одной строкой
    let mut back = false;
    if form != Form::Line {
        egui::containers::Sides::new().shrink_right().truncate().show(
            ui,
            |ui| back = ui.button("← К шагам урока").clicked(),
            |ui| {
                if let Some((text, marks)) = step {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    ui.add(
                        egui::Label::new(RichText::new(text).color(theme::text_dim()).size(12.5)).truncate(),
                    );
                    ui.add_space(4.0);
                    for status in marks.iter().rev() {
                        steps::mark(ui, *status);
                    }
                }
            },
        );
        if form == Form::Roomy {
            ui.add_space(8.0);
        }
    }
    // ряд 2: заголовок и вкладки
    let id = ui.make_persistent_id(heading.id);
    let saved = ui.data(|d| d.get_temp::<T>(id));
    if let Some(saved) = saved.filter(|saved| tabs.iter().any(|(t, _)| t == saved)) {
        *tab = saved;
    }
    let title = if beside { heading.short } else { heading.title };
    let title = RichText::new(title).font(theme::strong(17.0));
    let mut chosen = false;
    let mut segmented = |ui: &mut Ui, tab: &mut T| {
        if !tabs.is_empty() {
            let width = ui.available_width();
            chosen = crate::screens::segmented_within(ui, tab, tabs, width);
        }
    };
    let mut place = None;
    if wide {
        let (title, tabs) = egui::containers::Sides::new()
            .height(HEAD_ROW)
            .shrink_left()
            .truncate()
            .show(
                ui,
                |ui| {
                    // всё одной строкой: «← К шагам урока», заголовок, вкладки справа
                    if form == Form::Line {
                        let button = ui.button("← К шагам урока");
                        let button = match step {
                            Some((text, _)) => button.on_hover_text(format!("Сейчас: {text}")),
                            None => button,
                        };
                        back = button.clicked();
                    }
                    ui.add(egui::Label::new(title).truncate()).rect
                },
                |ui| {
                    segmented(ui, tab);
                    ui.min_rect()
                },
            );
        // ряд страницы — от заголовка до вкладок
        let line = Rect::from_center_size(title.center(), Vec2::splat(HEAD_ROW)).y_range();
        let between = title.right() + BESIDE_GAP..=tabs.left() - BESIDE_GAP;
        place =
            Some(Rect::from_x_y_ranges(between, line)).filter(|place| beside && place.width() >= heading.row);
    } else {
        ui.label(title);
        if !tabs.is_empty() {
            ui.add_space(4.0);
            segmented(ui, tab);
        }
    }
    if chosen {
        ui.data_mut(|d| d.insert_temp(id, *tab));
    }
    if back {
        knobs.push(Knob::Close);
    }
    ui.spacing_mut().item_spacing.y = spacing;
    ui.add_space(match form {
        Form::Roomy => 8.0,
        Form::Tight | Form::Line => 2.0,
    });
    Head {
        wide,
        low: wide && ui.available_height() < LOW,
        beside: place,
    }
}

/// Ряд страницы на месте `place` рядом с заголовком ([`Head::beside`]).
pub(crate) fn row_beside(ui: &mut Ui, place: Rect) -> Ui {
    let row = egui::Layout::left_to_right(egui::Align::Center);
    ui.new_child(egui::UiBuilder::new().max_rect(place).layout(row))
}

/// Панель ещё не пришла от программы: крутилка и слова.
pub(crate) fn waiting(ui: &mut Ui, what: &str) {
    ui.horizontal(|ui| {
        ui.spinner();
        ui.label(format!("Жду {what} от программы…"));
    });
}

/// Панель канала: шапка с вкладками и вкладка.
fn channel_panel(
    ui: &mut Ui,
    title: &str,
    detail: Option<&ChannelDetail>,
    live: &Live,
    open: &Open,
    knobs: &mut Vec<Knob>,
) {
    // есть ли у программы звука де-эссер, видно по панели; пока её нет — как в прошлый раз
    let has_id = Id::unique("channel-has-deesser");
    let has = match detail {
        Some(detail) => detail.units.deesser.is_some(),
        None => ui.data(|d| d.get_temp(has_id)).unwrap_or(false),
    };
    ui.data_mut(|d| d.insert_temp(has_id, has));
    let tabs: Vec<_> = [
        (Tab::Eq, "EQ"),
        (Tab::Gate, "Гейт"),
        (Tab::Comp, "Компрессор"),
        (Tab::Deesser, "Де-эссер"),
        (Tab::Sends, "Посылы"),
    ]
    .into_iter()
    .filter(|(tab, _)| *tab != Tab::Deesser || has)
    .collect();
    let mut tab = Tab::default();
    let heading = Heading {
        title,
        short: title,
        id: "channel-tab",
        need: NEED.with_comp(ui.available_width()),
        row: 0.0,
    };
    let Head { wide, low, .. } = head(ui, &heading, &tabs, &mut tab, open, knobs);
    let Some(detail) = detail else {
        waiting(ui, "панель канала");
        return;
    };
    // колесо мыши крутит ручки, только пока панель помещается целиком: иначе оно её прокручивает
    let prefix = format!("i.{}.", detail.channel.saturating_sub(1));
    let mut knob = Knobs::new(&detail.raw, &detail.limits, prefix, knobs, open.fits);
    let units = &detail.units;
    match tab {
        Tab::Eq => eq(ui, &mut knob, &units.eq, wide),
        Tab::Gate => gate(ui, &mut knob, &units.gate, live, wide, low),
        Tab::Comp => comp(ui, &mut knob, &units.comp, "", live, wide, low),
        Tab::Deesser => {
            if let Some(units) = &units.deesser {
                deesser(ui, &mut knob, units, live, wide);
            }
        }
        Tab::Sends => sends(ui, &mut knob, units, live, wide),
    }
}

/// Ручки панели и куда складывать, что крутили.
pub(crate) struct Knobs<'a> {
    /// Положения ручек 0…1 по ключам пульта.
    raw: &'a BTreeMap<String, f64>,
    /// Ручки, которые ходят не по всему 0…1.
    limits: &'a BTreeMap<String, [f64; 2]>,
    /// Начало ключа: `i.2.` у канала 3, `m.` у мастера, `f.1.` у FX 2.
    prefix: String,
    list: &'a mut Vec<Knob>,
    /// Колесо мыши крутит ручки.
    pub wheel: bool,
}

impl<'a> Knobs<'a> {
    pub fn new(
        raw: &'a BTreeMap<String, f64>,
        limits: &'a BTreeMap<String, [f64; 2]>,
        prefix: String,
        list: &'a mut Vec<Knob>,
        wheel: bool,
    ) -> Knobs<'a> {
        Knobs {
            raw,
            limits,
            prefix,
            list,
            wheel,
        }
    }

    /// Ключ ручки: `eq.hpf.freq` → `i.2.eq.hpf.freq`.
    pub fn key(&self, part: &str) -> String {
        format!("{}{part}", self.prefix)
    }

    /// Имя ручки в окне: под ним же лежит её своё положение, пока её держат. Одно на всё окно:
    /// ручку полосы на кривой и ручку-крутилку под кривой держат одни и те же положения.
    pub fn id(&self, part: &str) -> Id {
        Id::unique(("channel-knob", self.key(part)))
    }

    pub fn raw(&self, part: &str) -> f64 {
        self.raw.get(&self.key(part)).copied().unwrap_or(0.0)
    }

    pub fn limits(&self, part: &str) -> [f64; 2] {
        self.limits
            .get(&self.key(part))
            .copied()
            .filter(|[a, b]| a < b)
            .unwrap_or([0.0, 1.0])
    }

    /// Своё положение ручки, пока её держат и чуть после.
    pub fn held(&self, ui: &Ui, part: &str) -> Option<f64> {
        held(ui, self.id(part))
    }

    /// Положение ручки на экране: своё, пока её держат и чуть после, иначе — от программы.
    pub fn shown(&self, ui: &Ui, part: &str) -> f64 {
        let [min, max] = self.limits(part);
        self.held(ui, part)
            .unwrap_or_else(|| self.raw(part))
            .clamp(min, max)
    }

    pub fn set(&mut self, part: &str, value: f64, last: bool) {
        self.list.push(Knob::Set {
            key: self.key(part),
            value,
            last,
        });
    }

    /// Ручку повернули: показать это у себя сразу и сказать программе.
    pub fn turn(&mut self, ui: &Ui, part: &str, value: f64, last: bool) {
        hold(ui, self.id(part), value, HOLD_SECONDS);
        self.set(part, value, last);
    }

    /// Ручку ведут за графиком: сказать программе, если она сдвинулась или жест кончился.
    fn lead(&mut self, ui: &Ui, part: &str, to: f64, last: bool) {
        let [min, max] = self.limits(part);
        let to = to.clamp(min, max);
        if last || to != self.shown(ui, part) {
            self.turn(ui, part, to, last);
        }
    }

    /// Сказать программе что-то, кроме положения ручки (пресет эффекта, темп).
    pub fn command(&mut self, command: Value) {
        self.list.push(Knob::Command(command));
    }
}

/// Своё положение ручки, пока её держат и чуть после.
fn held(ui: &Ui, id: Id) -> Option<f64> {
    let now = ui.input(|i| i.time);
    ui.data(|d| d.get_temp::<(f64, f64)>(id))
        .filter(|(_, until)| now < *until)
        .map(|(value, _)| value)
}

fn hold(ui: &Ui, id: Id, value: f64, seconds: f64) {
    let until = ui.input(|i| i.time) + seconds;
    ui.data_mut(|d| d.insert_temp(id, (value, until)));
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_secs_f64(seconds));
}

/// Сколько шагов прошло колесо мыши в этом кадре: от себя — плюс. Инерция трекпада Mac, когда пальцы
/// уже подняли, ручку не крутит.
pub(crate) fn wheel_steps(ui: &Ui) -> f64 {
    ui.input(|i| {
        i.events
            .iter()
            .map(|event| match event {
                Event::MouseWheel {
                    source: MouseWheelSource::Momentum,
                    ..
                } => 0.0,
                Event::MouseWheel { unit, delta, .. } => match unit {
                    MouseWheelUnit::Point => f64::from(delta.y) / 40.0,
                    MouseWheelUnit::Line => f64::from(delta.y),
                    MouseWheelUnit::Page => f64::from(delta.y) * 10.0,
                },
                _ => 0.0,
            })
            .sum()
    })
}

/// Ручку на графике ведут мышью: где теперь обе ручки пульта, которые она крутит (вбок и вверх), и
/// отпустили ли её. `from` — где они были, когда её взяли, `travel` — сколько точек графика занимает
/// ход каждой. С Shift — точнее. `None` — ручку не держат.
fn dragged(ui: &Ui, response: &Response, from: [f64; 2], travel: Vec2) -> Option<([f64; 2], bool)> {
    let grip_id = response.id.with("grip");
    let moved = |[x, y]: [f64; 2], by: Vec2| {
        let share = by / travel.max(Vec2::splat(1.0));
        [x + f64::from(share.x), y - f64::from(share.y)]
    };
    if response.drag_started() {
        // то, что мышь прошла до того, как окно поняло, что это протяжка, тоже в счёт
        let start = response.total_drag_delta().unwrap_or_default() - response.drag_delta();
        ui.data_mut(|d| d.insert_temp(grip_id, moved(from, start)));
    }
    let last = response.drag_stopped();
    if !last && !response.dragged() {
        return None;
    }
    let grip = ui.data(|d| d.get_temp::<[f64; 2]>(grip_id))?;
    let slow = if ui.input(|i| i.modifiers.shift) {
        knob::FINE
    } else {
        1.0
    };
    let to = moved(grip, response.drag_delta() * slow);
    ui.data_mut(|d| {
        if last {
            d.remove::<[f64; 2]>(grip_id);
        } else {
            d.insert_temp(grip_id, to);
        }
    });
    Some((to, last))
}

/// Подпись ручки без раздела: «Полоса 1: частота» → «частота».
fn label_tail(label: &str) -> &str {
    label.rsplit_once(": ").map_or(label, |(_, tail)| tail)
}

// ---------------------------------------------------------------- кнопки и ручки

/// Выключатель раздела в `rect`: огонёк и «вкл» или «выкл». Возвращает, что его нажали.
pub(crate) fn power_at(ui: &mut Ui, rect: Rect, label: &str, on: bool) -> bool {
    let response = ui.interact(rect, Id::unique(("channel-power", label)), Sense::click());
    let name = label.to_string();
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, on, name.clone()));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let fill = if response.is_pointer_button_down_on() {
            theme::button_down()
        } else if response.hovered() {
            theme::button_hover()
        } else if on {
            theme::accent_tint()
        } else {
            theme::button()
        };
        painter.rect_filled(rect, theme::RADIUS, fill);
        let edge = if on { theme::accent() } else { theme::border() };
        painter.rect_stroke(rect, theme::RADIUS, Stroke::new(1.0, edge), StrokeKind::Inside);
        graph::led(
            painter,
            pos2(rect.left() + 13.0, rect.center().y),
            on,
            theme::ok(),
        );
        painter.text(
            pos2(rect.left() + 24.0, rect.center().y),
            Align2::LEFT_CENTER,
            if on { "вкл" } else { "выкл" },
            theme::strong(12.5),
            if on { theme::text() } else { theme::text_dim() },
        );
    }
    response
        .on_hover_text(if on {
            "Работает. Щелчок — выключить (обход)"
        } else {
            "Выключено: звук идёт мимо. Щелчок — включить"
        })
        .clicked()
}

/// Выключатель раздела в ряду.
pub(crate) fn power(ui: &mut Ui, label: &str, on: bool) -> bool {
    let (_, rect) = ui.allocate_space(POWER);
    power_at(ui, rect, label, on)
}

/// Кнопка-переключатель: подсвечена, когда включена.
pub(crate) fn toggle(ui: &mut Ui, text: &str, label: &str, on: bool, enabled: bool) -> bool {
    toggle_sized(ui, text, label, on, enabled, TOGGLE)
}

/// Обычный размер кнопки-переключателя и её букв.
pub(crate) const TOGGLE: Vec2 = vec2(36.0, 22.0);
pub(crate) const TOGGLE_TEXT: f32 = 12.0;

/// Кнопка-переключатель не меньше `least`.
pub(crate) fn toggle_sized(
    ui: &mut Ui,
    text: &str,
    label: &str,
    on: bool,
    enabled: bool,
    least: Vec2,
) -> bool {
    let fill = if on { theme::toggle_on() } else { theme::button() };
    let response = ui.add_enabled(
        enabled,
        // на бирюзовой заливке включённой кнопки — светлые буквы в обеих темах
        egui::Button::new(RichText::new(text).size(TOGGLE_TEXT).color(if on {
            Color32::WHITE
        } else {
            theme::text_dim()
        }))
        .fill(fill)
        .min_size(least),
    );
    let label = label.to_string();
    response.widget_info(|| WidgetInfo::selected(Role::Button, enabled, on, label.clone()));
    response.clicked()
}

/// Выбор из двух положений ручки в ряду: подпись и кнопки. `options` — текст кнопки и положение.
fn choice(ui: &mut Ui, knob: &mut Knobs, title: &str, part: &str, options: &[(&str, f64)], enabled: bool) {
    let current = knob.raw(part);
    ui.spacing_mut().item_spacing.x = 3.0;
    ui.label(RichText::new(title).color(theme::text_dim()).size(12.5));
    ui.add_space(2.0);
    for (text, value) in options {
        let selected = (current - value).abs() < 0.25;
        if toggle(ui, text, &format!("{title}: {text}"), selected, enabled) && !selected {
            knob.set(part, *value, true);
        }
    }
}

/// Ручка-крутилка пульта: что на ней написано и какой ручкой пульта она крутит.
pub(crate) struct Dial<'a> {
    /// Имя для экранного диктора: «Полоса 1: частота». Над ручкой — то, что после двоеточия.
    label: &'a str,
    /// Ключ ручки канала: `eq.b1.freq`.
    part: &'a str,
    /// Значение в единицах, от программы.
    text: &'a str,
    /// Что ручка делает, для подсказки.
    hint: &'a str,
    enabled: bool,
    /// Положение по двойному щелчку.
    reset: Option<f64>,
    /// Кольцо растёт от этого положения в обе стороны.
    origin: Option<f64>,
    color: Color32,
}

impl<'a> Dial<'a> {
    pub(crate) fn new(
        label: &'a str,
        part: &'a str,
        text: &'a str,
        hint: &'a str,
        enabled: bool,
    ) -> Dial<'a> {
        Dial {
            label,
            part,
            text,
            hint,
            enabled,
            reset: None,
            origin: None,
            color: theme::accent(),
        }
    }

    /// Ручка с нулём посередине: двойной щелчок ставит её в нуль, кольцо растёт от нуля.
    fn centered(mut self) -> Self {
        self.reset = Some(0.5);
        self.origin = Some(0.5);
        self
    }

    fn color(mut self, color: Color32) -> Self {
        self.color = color;
        self
    }

    /// Двойной щелчок ставит ручку в положение `value` (как после сброса).
    pub(crate) fn back_to(mut self, value: f64) -> Self {
        self.reset = Some(value);
        self
    }
}

/// Нарисовать ручку-крутилку диаметром `diameter` на месте шириной `width`.
pub(crate) fn dial(ui: &mut Ui, knob: &mut Knobs, diameter: f32, width: f32, dial: &Dial) -> Response {
    let how = match (dial.reset, dial.origin) {
        (Some(_), Some(_)) => "Тяни вверх или вправо, с Shift — точнее. Двойной щелчок — в нуль.",
        (Some(_), None) => "Тяни вверх или вправо, с Shift — точнее. Двойной щелчок — как после сброса.",
        _ => "Тяни вверх или вправо, с Shift — точнее.",
    };
    let hint = format!("{}\n{how}", dial.hint);
    let mut widget = knob::Knob::new(knob.id(dial.part), dial.label, knob.shown(ui, dial.part))
        .caption(label_tail(dial.label))
        .text(dial.text)
        .range(knob.limits(dial.part))
        .reset(dial.reset)
        .color(dial.color)
        .enabled(dial.enabled)
        .size(diameter, width)
        .wheel(knob.wheel)
        .hint(&hint);
    if let Some(origin) = dial.origin {
        widget = widget.origin(origin);
    }
    let (response, turn) = widget.show(ui);
    if let Some(turn) = turn {
        knob.turn(ui, dial.part, turn.value, turn.last);
    }
    response
}

/// Диаметр ручек-крутилок гейта и компрессора: от самого крупного, который пробуем, к меньшим.
const DIAL_SIZES: [f32; 3] = [64.0, 56.0, 48.0];
/// Самый мелкий: когда места мало.
const DIAL_SMALL: f32 = 38.0;
/// Ширина места под ручку гейта и компрессора: не меньше подписи «восстановление» и не шире этого.
const DIAL_CELL_LEAST: f32 = 90.0;
const DIAL_CELL_MOST: f32 = 150.0;
/// Столько высоты крупные ручки оставляют под пояснение.
const NOTE_ROOM: f32 = 44.0;

/// Промежуток между рядами ручек и под ними, сверх обычного.
const DIAL_LINE_GAP: f32 = 4.0;

/// Какого диаметра ручки встанут в `lines` рядов с промежутком `gap` на месте высотой `room` при
/// ширине места под ручку `cell`: чем просторнее, тем крупнее. Под ними останется место высотой
/// `under`, а под самыми крупными — ещё и пояснению.
fn dial_size(lines: usize, cell: f32, room: f32, gap: f32, under: f32) -> f32 {
    let fits = |d: f32| {
        let note = if d > 48.0 { NOTE_ROOM } else { 0.0 };
        let below = under + note;
        // под последним рядом промежуток нужен, только если там что-то стоит
        let gaps = if below > 0.0 { lines } else { lines - 1 };
        d + 40.0 <= cell && lines as f32 * knob::height(d) + gaps as f32 * gap + below <= room
    };
    DIAL_SIZES.into_iter().find(|d| fits(*d)).unwrap_or(DIAL_SMALL)
}

/// Ручки рядами, как они собраны в `rows` (уровни в одном ряду, времена в другом); все в один
/// ряд, если каждой хватает места на подпись. `under` — высота того, что встанет под ними: ручки
/// оставят ему место.
pub(crate) fn dial_rows(ui: &mut Ui, knob: &mut Knobs, rows: &[&[Dial]], under: f32) {
    let width = ui.available_width();
    let count: usize = rows.iter().map(|row| row.len()).sum();
    let longest = rows.iter().map(|row| row.len()).max().unwrap_or(0);
    if count == 0 {
        return;
    }
    let one = width / count as f32 >= DIAL_CELL_LEAST;
    let (per_row, lines) = if one { (count, 1) } else { (longest, rows.len()) };
    let cell = (width / per_row as f32).floor().min(DIAL_CELL_MOST);
    let gap = DIAL_LINE_GAP + ui.spacing().item_spacing.y;
    let diameter = dial_size(lines, cell, ui.available_height(), gap, under);
    if one {
        dial_line(ui, knob, diameter, cell, rows.iter().flat_map(|row| row.iter()));
    } else {
        for (k, row) in rows.iter().enumerate() {
            if k > 0 {
                ui.add_space(DIAL_LINE_GAP);
            }
            dial_line(ui, knob, diameter, cell, row.iter());
        }
    }
    // под последним рядом — пока есть место: панели впритык он добавил бы прокрутку
    if ui.available_height() >= DIAL_LINE_GAP {
        ui.add_space(DIAL_LINE_GAP);
    }
}

/// Сторона графика `side` рядом с ручками, которых `dials` (`between` — ширина того, что стоит
/// между ними): не помещаются ручки в два ряда по высоте — график меньше, и они встают в один.
fn side_by_dials(ui: &Ui, side: f32, between: f32, dials: usize) -> f32 {
    let spacing = ui.spacing().item_spacing.y;
    let two_rows = POWER.y + 6.0 + DIAL_LINE_GAP + 2.0 * (knob::height(DIAL_SMALL) + spacing);
    let one_row = ui.available_width() - between - BESIDE_GRAPH - dials as f32 * DIAL_CELL_LEAST;
    if ui.available_height() < two_rows && one_row >= LEVEL_SIDE_LOW {
        side.min(one_row)
    } else {
        side
    }
}

/// Один ряд ручек-крутилок.
fn dial_line<'a, 'b: 'a>(
    ui: &mut Ui,
    knob: &mut Knobs,
    diameter: f32,
    cell: f32,
    row: impl Iterator<Item = &'a Dial<'b>>,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for d in row {
            dial(ui, knob, diameter, cell, d);
        }
    });
}

/// Высота места под фейдер посыла и размер его ручки.
const FADER_H: f32 = 30.0;
const FADER_CAP: Vec2 = vec2(16.0, 26.0);

/// Фейдер в ряду: дорожка с заливкой до ручки. Щелчок ставит ручку в точку, протяжка ведёт её.
#[allow(clippy::too_many_arguments)]
fn fader(
    ui: &mut Ui,
    knob: &mut Knobs,
    width: f32,
    label: &str,
    part: &str,
    text: &str,
    color: Color32,
    enabled: bool,
) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, FADER_H), Sense::hover());
    let [min, max] = knob.limits(part);
    let id = knob.id(part);
    let value = knob.shown(ui, part);
    let sense = if enabled {
        Sense::click_and_drag()
    } else {
        Sense::hover()
    };
    let response = ui.interact(rect, id, sense);
    let mut shown = value;
    if enabled {
        let at = |response: &Response| {
            response.interact_pointer_pos().map(|p| {
                let share = f64::from((p.x - rect.left() - FADER_CAP.x / 2.0) / (rect.width() - FADER_CAP.x));
                min + share.clamp(0.0, 1.0) * (max - min)
            })
        };
        if response.drag_stopped() || response.clicked() {
            shown = at(&response).unwrap_or(shown);
            knob.turn(ui, part, shown, true);
        } else if response.is_pointer_button_down_on() {
            if let Some(v) = at(&response) {
                if v != shown || knob.held(ui, part).is_none() {
                    shown = v;
                    knob.turn(ui, part, shown, false);
                }
            }
        }
    }
    let (text, name) = (text.to_string(), label.to_string());
    response.widget_info(|| {
        let mut info = WidgetInfo::slider(enabled, shown, name.clone());
        info.current_text_value = Some(text.clone());
        info
    });
    let active = response.hovered() || response.is_pointer_button_down_on();
    if enabled {
        // фейдер ходит, как на пульте Ui24R
        response.on_hover_text("Тяни или щёлкни в нужное место");
    }
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let share = ((shown - min) / (max - min)).clamp(0.0, 1.0) as f32;
    let groove = Rect::from_center_size(rect.center(), vec2(rect.width() - FADER_CAP.x, 8.0));
    // дорожка и заливка выходят под края ручки, чтобы у упора не было зазора
    let track = groove.expand2(vec2(4.0, 0.0));
    painter.rect_filled(track, 4.0, theme::well());
    painter.rect_stroke(track, 4.0, Stroke::new(1.0, theme::border()), StrokeKind::Inside);
    let x = groove.left() + share * groove.width();
    painter.rect_filled(
        Rect::from_x_y_ranges(track.left()..=x, track.y_range()).shrink(1.0),
        3.0,
        if enabled { color } else { theme::button_hover() },
    );
    let cap = Rect::from_center_size(pos2(x, rect.center().y), FADER_CAP);
    let shade = if theme::is_light() { 22 } else { 70 };
    painter.rect_filled(
        cap.translate(vec2(0.0, 1.5)),
        4.0,
        Color32::from_black_alpha(shade),
    );
    let fill = if !enabled {
        theme::button_hover()
    } else if active {
        theme::thumb_hover()
    } else {
        theme::thumb()
    };
    painter.rect_filled(cap, 4.0, fill);
    painter.rect_stroke(cap, 4.0, Stroke::new(1.0, theme::knob_edge()), StrokeKind::Inside);
    painter.hline(
        cap.left() + 3.0..=cap.right() - 3.0,
        cap.center().y,
        Stroke::new(1.5, theme::ink().gamma_multiply(0.75)),
    );
}

// ---------------------------------------------------------------- EQ

/// За какую ручку на кривой EQ взялись.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Grab {
    Hpf,
    Lpf,
    /// Полоса, с нуля.
    Band(usize),
}

impl Grab {
    /// Ключи ручек пульта под этой ручкой на кривой: частота, усиление и Q.
    fn parts(self) -> (String, Option<String>, Option<String>) {
        match self {
            Grab::Hpf => ("eq.hpf.freq".into(), None, None),
            Grab::Lpf => ("eq.lpf.freq".into(), None, None),
            Grab::Band(k) => {
                let n = k + 1;
                (
                    format!("eq.b{n}.freq"),
                    Some(format!("eq.b{n}.gain")),
                    Some(format!("eq.b{n}.q")),
                )
            }
        }
    }

    /// Имя ручки на кривой для экранного диктора.
    fn label(self) -> String {
        match self {
            Grab::Hpf => "HPF на кривой".into(),
            Grab::Lpf => "LPF на кривой".into(),
            Grab::Band(k) => format!("Полоса {} на кривой", k + 1),
        }
    }
}

/// Срез фильтра словами: «80 Гц» или «выкл».
fn filter_text(hz: f64) -> String {
    if hz <= 0.0 {
        "выкл".into()
    } else {
        self::hz(hz)
    }
}

/// Кривая EQ не ниже этого: в широкой панели, где ручки под ней видны всегда, и в узкой, где до них
/// доходят прокруткой.
const CURVE_LEAST_WIDE: f32 = 70.0;
const CURVE_LEAST: f32 = 120.0;
/// Кривая ниже этого — выключатель EQ на ней закрыл бы ручку LPF и стоит справа.
const CURVE_WITH_POWER: f32 = 98.0;

/// Вкладка EQ: кривая с цветными полосами и ручками на ней, под кривой — ручки-крутилки.
fn eq(ui: &mut Ui, knob: &mut Knobs, units: &EqUnits, wide: bool) {
    let units = units.clone();
    let width = ui.available_width();
    let band_id = Id::unique("channel-eq-band");
    let mut selected = ui
        .data(|d| d.get_temp::<usize>(band_id))
        .unwrap_or(0)
        .min(units.bands.len().clamp(1, 4) - 1);
    // под кривой — ряд ручек: его высота намерена в прошлом кадре, кривой — остальное
    let rows_id = Id::unique("channel-eq-rows");
    let spacing = ui.spacing().item_spacing.y;
    let below = ui
        .data(|d| d.get_temp::<f32>(rows_id))
        .unwrap_or(knob::height(DIAL))
        + 8.0
        + spacing;
    let least = if wide { CURVE_LEAST_WIDE } else { CURVE_LEAST };
    // в просторной панели ручки под кривой крупнее; ручки всех полос сразу важнее их размера
    let all = units.bands.len() >= 4 && width >= all_bands(DIAL);
    let fit = if all { all_bands(DIAL_BIG) } else { ROOMY.x };
    let roomy = width >= fit && ui.available_height() >= ROOMY.y;
    let row = EqRow {
        dial: if roomy { DIAL_BIG } else { DIAL },
        all,
    };
    // под ручками — ещё промежуток, пока высоты хватает
    let room = ui.available_height() - below;
    let height = if room - spacing >= CURVE_LEAST {
        room - spacing
    } else {
        room
    };
    // целое число точек: лишняя доля точки показала бы полосу прокрутки
    let height = height.floor().clamp(least, 460.0);
    let (place, response) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Image, true, "Кривая EQ"));
    // выключатель EQ — в правом верхнем углу экрана, у низкого — справа от него
    let (screen, corner) = if height < CURVE_WITH_POWER {
        let screen = place.with_max_x(place.right() - POWER.x - 8.0);
        let at = pos2(place.right() - POWER.x / 2.0, place.center().y);
        (screen, Rect::from_center_size(at, POWER))
    } else {
        let at = pos2(place.right() - POWER.x - 8.0, place.top() + 8.0);
        (place, Rect::from_min_size(at, POWER))
    };
    let plot = FreqPlot::inside(screen, EQ_LOW_HZ, EQ_HIGH_HZ, EQ_SPAN_DB);
    let hot = eq_handles(ui, knob, &plot, &units, &mut selected);
    eq_screen(ui, knob, screen, &plot, &units, selected, hot);
    if power_at(ui, corner, "EQ: вкл/выкл", units.on) {
        knob.set("eq.bypass", if units.on { 1.0 } else { 0.0 }, true);
    }
    ui.add_space(8.0);
    let rows = ui
        .vertical(|ui| eq_dials(ui, knob, &units, &mut selected, width, row))
        .response
        .rect
        .height();
    ui.data_mut(|d| {
        d.insert_temp(rows_id, rows);
        d.insert_temp(band_id, selected);
    });
}

/// EQ, как его показывать сейчас. Ручку, которую держат, увели от положения, которое знает
/// программа: на столько же долей хода её частота и усиление сдвинуты по полю графика. Остальное —
/// от программы. Так кривая идёт за рукой сразу, не дожидаясь ответа, и ручка на кривой не
/// отстаёт от указателя.
fn eq_shown(ui: &Ui, knob: &Knobs, units: &EqUnits, plot: &FreqPlot) -> EqUnits {
    let mut eq = units.clone();
    let moved = |part: &str| knob.held(ui, part).map(|raw| raw - knob.raw(part));
    for (k, band) in eq.bands.iter_mut().enumerate().take(4) {
        let (freq, gain, _) = Grab::Band(k).parts();
        if let Some(by) = moved(&freq) {
            band.hz = plot.hz_at(plot.share(band.hz) + by);
        }
        if let Some(by) = gain.and_then(|gain| moved(&gain)) {
            band.db = (band.db + 2.0 * by * plot.span).clamp(-plot.span, plot.span);
        }
    }
    // фильтр у края своего хода выключен; выключенный стоит у края поля
    if let Some(raw) = knob.held(ui, "eq.hpf.freq") {
        let [min, _] = knob.limits("eq.hpf.freq");
        let from = if eq.hpf > 0.0 { plot.share(eq.hpf) } else { 0.0 };
        eq.hpf = if raw <= min {
            0.0
        } else {
            plot.hz_at(from + raw - knob.raw("eq.hpf.freq"))
        };
    }
    if let Some(raw) = knob.held(ui, "eq.lpf.freq") {
        let [_, max] = knob.limits("eq.lpf.freq");
        let from = if eq.lpf > 0.0 { plot.share(eq.lpf) } else { 1.0 };
        eq.lpf = if raw >= max {
            0.0
        } else {
            plot.hz_at(from + raw - knob.raw("eq.lpf.freq"))
        };
    }
    eq
}

/// Где на поле графика стоит ручка: фильтры — на линии нуля у своего среза (выключенные — у
/// края), полосы — на своей частоте и своём усилении.
fn handle_center(plot: &FreqPlot, eq: &EqUnits, grab: Grab) -> Pos2 {
    match grab {
        Grab::Hpf => pos2(
            if eq.hpf > 0.0 {
                plot.x(eq.hpf)
            } else {
                plot.area.left()
            },
            plot.y(0.0),
        ),
        Grab::Lpf => pos2(
            if eq.lpf > 0.0 {
                plot.x(eq.lpf)
            } else {
                plot.area.right()
            },
            plot.y(0.0),
        ),
        Grab::Band(k) => {
            let band = eq.bands.get(k).cloned().unwrap_or_default();
            pos2(plot.x(band.hz), plot.y(band.db))
        }
    }
}

/// В каком порядке стоят ручки на кривой: фильтры снизу, выбранная полоса сверху — её и берёт
/// указатель, когда ручки сошлись.
fn handle_order(eq: &EqUnits, selected: usize) -> Vec<Grab> {
    let bands = eq.bands.len().min(4);
    let mut order = vec![Grab::Hpf, Grab::Lpf];
    order.extend((0..bands).filter(|k| *k != selected).map(Grab::Band));
    if selected < bands {
        order.push(Grab::Band(selected));
    }
    order
}

/// Ручки на кривой EQ: что с ними делает мышь. Протяжка ведёт частоту (вбок) и усиление (вверх
/// и вниз), колесо — Q, двойной щелчок ставит усиление в нуль. Возвращает ручку под указателем.
fn eq_handles(
    ui: &mut Ui,
    knob: &mut Knobs,
    plot: &FreqPlot,
    units: &EqUnits,
    selected: &mut usize,
) -> Option<Grab> {
    let now = eq_shown(ui, knob, units, plot);
    let mut hot = None;
    for grab in handle_order(units, *selected) {
        let center = handle_center(plot, &now, grab);
        let id = Id::unique(("channel-eq-handle", grab));
        let rect = Rect::from_center_size(center, Vec2::splat(2.0 * graph::HANDLE_GRAB));
        let sense = if units.on {
            Sense::click_and_drag()
        } else {
            Sense::hover()
        };
        let response = ui.interact(rect, id, sense);
        let (name, on) = (grab.label(), units.on);
        let text = match grab {
            Grab::Hpf => filter_text(units.hpf),
            Grab::Lpf => filter_text(units.lpf),
            Grab::Band(k) => units.bands.get(k).map(band_text).unwrap_or_default(),
        };
        response.widget_info(|| {
            let mut info = WidgetInfo::labeled(Role::Slider, on, name.clone());
            info.current_text_value = Some(text.clone());
            info
        });
        if response.hovered() || response.dragged() || response.is_pointer_button_down_on() {
            hot = Some(grab);
        }
        if !units.on {
            continue;
        }
        let (freq, gain, q) = grab.parts();
        if let Grab::Band(k) = grab {
            if response.drag_started() || response.clicked() || response.double_clicked() {
                *selected = k;
            }
        }
        let from = [
            knob.shown(ui, &freq),
            gain.as_ref().map_or(0.5, |gain| knob.shown(ui, gain)),
        ];
        let drag = dragged(ui, &response, from, plot.area.size());
        if let (true, Some(gain)) = (response.double_clicked(), &gain) {
            knob.turn(ui, gain, 0.5, true);
        } else if let Some(([mut f, g], last)) = drag {
            let [min, max] = knob.limits(&freq);
            // фильтр у самого края хода — выключен
            match grab {
                Grab::Hpf if f < min + FILTER_SNAP => f = min,
                Grab::Lpf if f > max - FILTER_SNAP => f = max,
                _ => {}
            }
            knob.lead(ui, &freq, f, last);
            if let Some(gain) = &gain {
                knob.lead(ui, gain, g, last);
            }
        } else if let (true, true, Some(q)) = (knob.wheel, response.hovered(), &q) {
            let steps = wheel_steps(ui);
            if steps != 0.0 {
                let [min, max] = knob.limits(q);
                let to = (knob.shown(ui, q) + steps * Q_WHEEL_STEP).clamp(min, max);
                knob.turn(ui, q, to, true);
            }
        }
    }
    hot
}

/// Полоса словами: «1.25 кГц · +4.5 дБ · Q 1.41».
fn band_text(band: &Band) -> String {
    format!("{} · {} дБ · Q {:.2}", hz(band.hz), db_text(band.db), band.q)
}

/// Экран EQ: сетка, «колокол» каждой полосы её цветом, общая кривая, ручки полос и фильтров.
/// Выключатель EQ, как у Ui24R, обходит только полосы: HPF и LPF режут и без них, поэтому у
/// выключенного EQ поверх серой кривой остаётся их кривая.
fn eq_screen(
    ui: &Ui,
    knob: &Knobs,
    screen: Rect,
    plot: &FreqPlot,
    units: &EqUnits,
    selected: usize,
    hot: Option<Grab>,
) {
    if !ui.is_rect_visible(screen) {
        return;
    }
    let eq = eq_shown(ui, knob, units, plot);
    let painter = ui.painter_at(screen);
    graph::screen(&painter, screen);
    plot.grid(&painter, screen);
    let freqs = plot.freqs();
    let zero = plot.y(0.0);
    let stages = Stages::of(&eq);
    // кривая идёт от края экрана до края: за полем графика — с тем же наклоном, что у его края
    let to_edges = |mut points: Vec<Pos2>| {
        let n = points.len();
        if n >= 2 {
            let reach = |from: Pos2, next: Pos2, x: f32| {
                pos2(x, from.y + (from.y - next.y) / (from.x - next.x) * (x - from.x))
            };
            let first = reach(points[0], points[1], screen.left());
            let last = reach(points[n - 1], points[n - 2], screen.right());
            points.insert(0, first);
            points.push(last);
        }
        points
    };
    // срезы фильтров — серой тенью, «колокола» полос — их цветами
    for stage in stages.cuts() {
        let points = to_edges(plot.points(&freqs, |k| level(&[stage], freqs[k])));
        graph::fill(&painter, &points, zero, theme::text_faint(), 0.2, 0.2);
    }
    if eq.on {
        for (k, stage) in stages.bands.iter().enumerate() {
            let Some(stage) = stage else { continue };
            let levels: Vec<f64> = freqs.iter().map(|hz| level(&[*stage], *hz)).collect();
            let points = plot.points(&freqs, |i| levels[i]);
            graph::fill(&painter, &points, zero, theme::band(k), 0.5, 0.1);
            // контур «колокола» — только там, где полоса что-то меняет: вдали от неё он лёг бы
            // на линию нуля
            let outline: Vec<_> = points
                .iter()
                .zip(&levels)
                .filter(|(_, db)| db.abs() > 0.1)
                .map(|(p, _)| *p)
                .collect();
            painter.add(Shape::line(
                outline,
                Stroke::new(1.0, theme::band(k).gamma_multiply(0.9)),
            ));
        }
    }
    let curve = |stages: &[Stage], color: Color32| {
        let points = to_edges(plot.points(&freqs, |k| level(stages, freqs[k])));
        painter.add(Shape::line(points, Stroke::new(2.0, color)));
    };
    if eq.on {
        curve(&stages.all(), theme::text());
    } else {
        curve(&stages.all(), theme::text_faint());
        let cuts = stages.cuts();
        if !cuts.is_empty() {
            curve(&cuts, theme::text());
        }
    }
    for grab in handle_order(&eq, selected) {
        let (color, mark, active) = match grab {
            Grab::Hpf => (theme::text_dim(), Mark::HighPass, eq.hpf > 0.0),
            Grab::Lpf => (theme::text_dim(), Mark::LowPass, eq.lpf > 0.0),
            Grab::Band(k) => (theme::band(k), Mark::Text(BAND_DIGITS[k.min(3)]), eq.on),
        };
        graph::handle(
            &painter,
            &Handle {
                center: handle_center(plot, &eq, grab),
                color,
                mark,
                selected: eq.on && grab == Grab::Band(selected),
                hot: hot == Some(grab) && (eq.on || !matches!(grab, Grab::Band(_))),
                active,
            },
        );
    }
    // подпись у ручки под указателем: числа — от программы
    if let Some(grab) = hot {
        let text = match grab {
            Grab::Hpf if units.hpf > 0.0 => format!("HPF · {} · {} дБ/окт", hz(units.hpf), units.hpf_slope),
            Grab::Hpf => "HPF выключен: потяните вправо".into(),
            Grab::Lpf if units.lpf > 0.0 => format!("LPF · {}", hz(units.lpf)),
            Grab::Lpf => "LPF выключен: потяните влево".into(),
            Grab::Band(k) => units.bands.get(k).map(band_text).unwrap_or_default(),
        };
        graph::bubble(&painter, handle_center(plot, &eq, grab), &text, screen);
    }
}

/// Цифры на ручках полос.
const BAND_DIGITS: [&str; 4] = ["1", "2", "3", "4"];

/// Группа ручек под кривой EQ.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Part {
    /// Срез HPF и его крутизна.
    Hpf,
    Lpf,
    /// Кнопки четырёх полос: какую полосу крутят ручки рядом.
    Chips,
    /// Частота, усиление и Q полосы (с нуля).
    Band(usize),
}

/// Ряд ручек под кривой EQ: какого они диаметра и все ли полосы в нём сразу.
#[derive(Debug, Clone, Copy, PartialEq)]
struct EqRow {
    dial: f32,
    /// Ручки всех четырёх полос; перед ручками полосы стоит её номер.
    all: bool,
}

/// Ширина группы ручек при ширине места под ручку `cell`. `badge` — перед ручками полосы стоит
/// её номер.
fn part_width(part: Part, cell: f32, badge: bool) -> f32 {
    match part {
        Part::Hpf => cell + CELL_GAP + SLOPE_W,
        Part::Lpf => cell,
        Part::Chips => 2.0 * CHIP_W + 4.0,
        Part::Band(_) if badge => BADGE_W + 3.0 * (cell + CELL_GAP),
        Part::Band(_) => 3.0 * cell + 2.0 * CELL_GAP,
    }
}

/// Разложить группы шириной `widths` в ряды шириной не больше `width`: сколько групп в каждом
/// ряду.
fn wrap(widths: &[f32], width: f32, gap: f32) -> Vec<usize> {
    let mut rows = Vec::new();
    let (mut count, mut used) = (0, 0.0);
    for w in widths {
        let next = if count == 0 { *w } else { used + gap + *w };
        if count > 0 && next > width + 0.5 {
            rows.push(count);
            (count, used) = (1, *w);
        } else {
            (count, used) = (count + 1, next);
        }
    }
    if count > 0 {
        rows.push(count);
    }
    rows
}

/// Ручки под кривой EQ. В широкой панели — все: HPF, четыре полосы по три ручки, LPF. В панели
/// поуже — HPF, кнопки полос, три ручки выбранной полосы, LPF; совсем узкой — в два ряда.
fn eq_dials(ui: &mut Ui, knob: &mut Knobs, units: &EqUnits, selected: &mut usize, width: f32, row: EqRow) {
    let EqRow { dial: size, all } = row;
    let parts: Vec<Part> = if all {
        let mut parts = vec![Part::Hpf];
        parts.extend((0..4).map(Part::Band));
        parts.push(Part::Lpf);
        parts
    } else {
        vec![Part::Hpf, Part::Chips, Part::Band(*selected), Part::Lpf]
    };
    // ручкам — места побольше, но не ценой лишнего ряда
    let rows_at = |cell: f32| {
        let widths: Vec<f32> = parts.iter().map(|p| part_width(*p, cell, all)).collect();
        wrap(&widths, width, GROUP_GAP)
    };
    let fewest = rows_at(size + CELL_LEAST).len();
    let mut cell = size + CELL_MOST;
    while cell > size + CELL_LEAST && rows_at(cell).len() > fewest {
        cell -= 1.0;
    }
    let rows = rows_at(cell);
    let mut next = 0;
    for count in &rows {
        let row = &parts[next..next + count];
        // один ряд — группы от края до края: HPF под низом кривой, LPF под её верхом
        let used: f32 = row.iter().map(|p| part_width(*p, cell, all)).sum();
        let gap = if rows.len() == 1 && row.len() > 1 {
            ((width - used) / (row.len() - 1) as f32)
                .clamp(GROUP_GAP, 64.0)
                .floor()
        } else {
            GROUP_GAP
        };
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for part in row {
                eq_part(ui, knob, units, selected, *part, cell, EqRow { dial: size, all });
            }
        });
        next += count;
    }
}

/// Одна группа ручек под кривой EQ.
fn eq_part(
    ui: &mut Ui,
    knob: &mut Knobs,
    units: &EqUnits,
    selected: &mut usize,
    part: Part,
    cell: f32,
    row: EqRow,
) {
    let on = units.on;
    let EqRow { dial: d, all: badge } = row;
    let size = vec2(part_width(part, cell, badge), knob::height(d));
    ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Min), |ui| {
        ui.set_min_size(size);
        ui.spacing_mut().item_spacing.x = CELL_GAP;
        match part {
            Part::Hpf => {
                let text = filter_text(units.hpf);
                let spec = Dial::new(
                    "EQ: HPF",
                    "eq.hpf.freq",
                    &text,
                    "Срез низких частот: убирает всё, что ниже. Влево до упора — выключен. Работает и \
                     при выключенном EQ.",
                    true,
                )
                .color(theme::text_dim());
                dial(ui, knob, d, cell, &spec);
                slope(ui, knob, true, d);
            }
            Part::Lpf => {
                let text = filter_text(units.lpf);
                let spec = Dial::new(
                    "EQ: LPF",
                    "eq.lpf.freq",
                    &text,
                    "Срез высоких частот: убирает всё, что выше. Вправо до упора — выключен. Работает \
                     и при выключенном EQ.",
                    true,
                )
                .color(theme::text_dim());
                dial(ui, knob, d, cell, &spec);
            }
            Part::Chips => chips(ui, units, selected, d),
            Part::Band(k) => {
                let Some(band) = units.bands.get(k) else {
                    return;
                };
                let n = k + 1;
                if badge {
                    badge_of(ui, k, on, *selected == k, d);
                }
                let (freq, gain, q) = Grab::Band(k).parts();
                let (gain, q) = (gain.unwrap_or_default(), q.unwrap_or_default());
                let labels = [
                    format!("Полоса {n}: частота"),
                    format!("Полоса {n}: усиление"),
                    format!("Полоса {n}: Q"),
                ];
                let texts = [
                    hz(band.hz),
                    format!("{} дБ", db_text(band.db)),
                    format!("{:.2}", band.q),
                ];
                let color = theme::band(k);
                let dials = [
                    Dial::new(
                        &labels[0],
                        &freq,
                        &texts[0],
                        "Частота, на которой работает полоса.",
                        on,
                    )
                    .color(color),
                    Dial::new(
                        &labels[1],
                        &gain,
                        &texts[1],
                        "Усиление: поднять эту частоту или убрать её.",
                        on,
                    )
                    .centered()
                    .color(color),
                    Dial::new(
                        &labels[2],
                        &q,
                        &texts[2],
                        "Ширина полосы: чем больше Q, тем полоса уже.",
                        on,
                    )
                    .color(color),
                ];
                for spec in &dials {
                    let response = dial(ui, knob, d, cell, spec);
                    if response.dragged() || response.clicked() || response.double_clicked() {
                        *selected = k;
                    }
                }
            }
        }
    });
}

/// Номер полосы перед её ручками: кружок цвета полосы, как её ручка на кривой.
fn badge_of(ui: &mut Ui, k: usize, on: bool, selected: bool, dial: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(BADGE_W, knob::height(dial)), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let center = pos2(rect.center().x, rect.top() + knob::center(dial));
    let painter = ui.painter();
    let color = if on { theme::band(k) } else { theme::button_hover() };
    painter.circle_filled(center, 8.5, color);
    if selected && on {
        painter.circle_stroke(center, 11.0, Stroke::new(1.2, theme::text_dim()));
    }
    painter.text(
        center + vec2(0.0, -0.5),
        Align2::CENTER_CENTER,
        BAND_DIGITS[k.min(3)],
        theme::strong(11.0),
        if on { theme::on_band() } else { theme::text_faint() },
    );
}

/// Кнопки полос в панели поуже: номер полосы её цветом и её частота. Нажатая — та, чьи ручки
/// стоят рядом.
fn chips(ui: &mut Ui, units: &EqUnits, selected: &mut usize, dial: f32) {
    let size = vec2(2.0 * CHIP_W + 4.0, knob::height(dial));
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let chip = vec2(CHIP_W, (size.y - 4.0) / 2.0);
    for (k, band) in units.bands.iter().enumerate().take(4) {
        let at = Rect::from_min_size(
            rect.min + vec2((k % 2) as f32 * (chip.x + 4.0), (k / 2) as f32 * (chip.y + 4.0)),
            chip,
        );
        let response = ui.interact(at, Id::unique(("channel-eq-chip", k)), Sense::click());
        if response.clicked() {
            *selected = k;
        }
        let on = *selected == k;
        let (name, text) = (format!("Полоса {}", k + 1), band_text(band));
        response.widget_info(|| {
            let mut info = WidgetInfo::selected(Role::Button, true, on, name.clone());
            info.current_text_value = Some(text.clone());
            info
        });
        if !ui.is_rect_visible(at) {
            continue;
        }
        let painter = ui.painter();
        let color = if units.on {
            theme::band(k)
        } else {
            theme::button_hover()
        };
        let fill = if on {
            // подложка цвета полосы поверх плитки
            theme::tile().lerp_to_gamma(color, 0.22)
        } else if response.hovered() {
            theme::button_hover()
        } else {
            theme::button()
        };
        painter.rect_filled(at, theme::RADIUS - 2, fill);
        painter.rect_stroke(
            at,
            theme::RADIUS - 2,
            Stroke::new(
                if on { 1.5 } else { 1.0 },
                if on { color } else { theme::border() },
            ),
            StrokeKind::Inside,
        );
        let dot = pos2(at.left() + 15.0, at.center().y);
        painter.circle_filled(dot, 8.5, color);
        painter.text(
            dot + vec2(0.0, -0.5),
            Align2::CENTER_CENTER,
            BAND_DIGITS[k.min(3)],
            theme::strong(11.0),
            if units.on {
                theme::on_band()
            } else {
                theme::text_faint()
            },
        );
        painter.text(
            pos2(at.left() + 29.0, at.center().y),
            Align2::LEFT_CENTER,
            hz(band.hz),
            FontId::proportional(12.0),
            if units.on {
                theme::text()
            } else {
                theme::text_faint()
            },
        );
        response.on_hover_text(format!("Полоса {}: {}", k + 1, band_text(band)));
    }
}

/// Крутизна HPF рядом с его ручкой: «12 | 24» дБ на октаву.
fn slope(ui: &mut Ui, knob: &mut Knobs, enabled: bool, dial: f32) {
    let current = knob.raw("eq.hpf.slope");
    let (rect, _) = ui.allocate_exact_size(vec2(SLOPE_W, knob::height(dial)), Sense::hover());
    let dim = if enabled {
        theme::text_dim()
    } else {
        theme::text_faint()
    };
    ui.painter().text(
        knob::caption_at(rect),
        Align2::CENTER_CENTER,
        "срез",
        knob::caption_font(),
        dim,
    );
    ui.painter().text(
        knob::value_at(rect),
        Align2::CENTER_CENTER,
        "дБ/окт",
        knob::caption_font(),
        dim,
    );
    let buttons = Rect::from_center_size(
        pos2(rect.center().x, rect.top() + knob::center(dial)),
        vec2(SLOPE_W, 22.0),
    );
    let mut row = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(buttons)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    row.spacing_mut().item_spacing.x = 2.0;
    row.spacing_mut().button_padding.x = 2.0;
    for (text, value) in [("12", 0.0), ("24", 1.0)] {
        let selected = (current - value).abs() < 0.25;
        let label = format!("срез HPF: {text} дБ/окт");
        if toggle_sized(&mut row, text, &label, selected, enabled, vec2(23.0, 22.0)) && !selected {
            knob.set("eq.hpf.slope", value, true);
        }
    }
}

// ---------------------------------------------------------------- гейт и компрессор

/// Сторона графика «вход и выход» в широкой панели не меньше этого: в низкой и в остальных.
const LEVEL_SIDE_LOW: f32 = 120.0;
const LEVEL_SIDE: f32 = 150.0;

/// Сторона квадратного графика «вход и выход» на вкладке.
pub(crate) fn level_side(ui: &Ui, wide: bool, low: bool) -> f32 {
    if wide {
        let least = if low { LEVEL_SIDE_LOW } else { LEVEL_SIDE };
        // целое число точек: лишняя доля точки показала бы полосу прокрутки
        ui.available_height()
            .floor()
            .clamp(least, 380.0)
            .min(ui.available_width() * 0.42)
    } else {
        (ui.available_width() - METER_W - 8.0).clamp(140.0, 240.0)
    }
}

/// График «вход и выход»: что на нём нарисовано.
struct Transfer<'a> {
    /// Имя графика для экранного диктора.
    label: &'a str,
    /// Что видно на графике, для подсказки.
    hint: &'a str,
    /// Раздел включён: выключенный рисуется серым, без точки уровня.
    on: bool,
    /// Порог, дБ.
    threshold: f64,
    /// Уровень на выходе по уровню на входе, дБ.
    law: &'a dyn Fn(f64) -> f64,
    /// Уровень на входе сейчас, дБ.
    level: Option<f64>,
    /// На сколько сейчас сжимает, дБ: рядом с точкой уровня — столбик такой высоты.
    squeeze: f64,
}

/// Нарисовать график «вход и выход» со стороной `side`.
fn transfer(ui: &mut Ui, side: f32, t: &Transfer) {
    let (screen, response) = ui.allocate_exact_size(Vec2::splat(side), Sense::hover());
    let name = t.label.to_string();
    response.widget_info(|| WidgetInfo::labeled(Role::Image, true, name.clone()));
    let response = response.on_hover_text(t.hint);
    if !ui.is_rect_visible(screen) {
        return;
    }
    let painter = ui.painter_at(screen);
    graph::screen(&painter, screen);
    let plot = LevelPlot::inside(screen, LEVEL_LOW_DB, LEVEL_HIGH_DB);
    plot.grid(&painter, screen);
    let font = FontId::proportional(10.0);
    painter.text(
        plot.area.right_bottom() + vec2(-4.0, -3.0),
        Align2::RIGHT_BOTTOM,
        "вход, дБ",
        font.clone(),
        theme::text_faint(),
    );
    painter.text(
        plot.area.left_top() + vec2(4.0, 3.0),
        Align2::LEFT_TOP,
        "выход",
        font.clone(),
        theme::text_faint(),
    );
    let inside = painter.with_clip_rect(plot.area.intersect(painter.clip_rect()));
    let curve = plot.curve(t.law);
    let color = if t.on {
        theme::accent()
    } else {
        theme::text_faint()
    };
    if t.on {
        graph::fill(&inside, &curve, plot.area.bottom(), color, 0.3, 0.04);
    }
    // порог: пунктир во всю высоту и подпись у его верха
    let x = plot.x(t.threshold);
    if plot.area.x_range().contains(x) {
        inside.extend(Shape::dashed_line(
            &[pos2(x, plot.area.top()), pos2(x, plot.area.bottom())],
            Stroke::new(1.0, theme::text_dim().gamma_multiply(0.8)),
            3.0,
            3.0,
        ));
        let left = x > plot.area.center().x;
        let word = inside.layout_no_wrap("порог".into(), font, theme::text_dim());
        let size = word.size();
        let start = if left { x - 4.0 - size.x } else { x + 4.0 };
        // при пороге у самого верха кривая идёт как раз через подпись: тогда она внизу, над
        // словами «вход, дБ»
        let top = plot.area.top() + 16.0;
        let line = [start, start + size.x].map(|x| plot.y((t.law)(plot.db_at_x(x))));
        let crossed = line[0].min(line[1]) < top + size.y + 2.0 && line[0].max(line[1]) > top - 2.0;
        let top = if crossed {
            plot.area.bottom() - 18.0 - size.y
        } else {
            top
        };
        inside.galley(pos2(start, top), word, theme::text_dim());
    }
    inside.add(Shape::line(curve, Stroke::new(2.0, color)));
    if plot.area.x_range().contains(x) {
        inside.circle(
            plot.at(t.threshold, (t.law)(t.threshold)),
            3.5,
            theme::screen(),
            Stroke::new(1.5, color),
        );
    }
    let Some(level) = t.level.filter(|level| t.on && *level > LEVEL_LOW_DB) else {
        return;
    };
    // уровень сейчас: точка на кривой; над ней — сколько компрессор отнял
    let level = f64::from(ui.ctx().animate_value_with_time(
        response.id.with("level"),
        level.min(LEVEL_HIGH_DB) as f32,
        GLIDE,
    ));
    let at = plot.at(level, (t.law)(level));
    let squeezing = t.squeeze > 0.2;
    if squeezing {
        inside.line_segment(
            [plot.at(level, (t.law)(level) + t.squeeze), at],
            Stroke::new(3.0, theme::warning()),
        );
    }
    graph::ball(
        &inside,
        at,
        if squeezing {
            theme::warning()
        } else {
            theme::text()
        },
    );
}

/// Сколько компрессор отнимает у уровня `input`, дБ (≤ 0): выше порога — по `ratio`, вокруг
/// порога — плавный переход шириной `knee`.
fn comp_gain(input: f64, threshold: f64, ratio: Option<f64>, knee: f64) -> f64 {
    let slope = ratio.map_or(-1.0, |r| 1.0 / r.max(1.0) - 1.0);
    let over = input - threshold;
    if knee > 0.0 && over.abs() < knee / 2.0 {
        slope * (over + knee / 2.0).powi(2) / (2.0 * knee)
    } else if over > 0.0 {
        slope * over
    } else {
        0.0
    }
}

/// Уровень на входе компрессора, при котором он сжимает на `squeeze` дБ: обратный ход
/// [`comp_gain`]. `None` — так сжать он не может (ratio 1:1).
fn comp_input(squeeze: f64, threshold: f64, ratio: Option<f64>, knee: f64) -> Option<f64> {
    let slope = ratio.map_or(-1.0, |r| 1.0 / r.max(1.0) - 1.0);
    if slope > -1e-6 || squeeze <= 0.0 {
        return None;
    }
    let over = squeeze / -slope;
    if knee > 0.0 && over < knee / 2.0 {
        // в колене: squeeze = −slope · (over + knee/2)² / (2 · knee)
        Some(threshold + (2.0 * knee * squeeze / -slope).sqrt() - knee / 2.0)
    } else {
        Some(threshold + over)
    }
}

/// Чем подписан метр «на сколько тише сейчас».
struct Reduction<'a> {
    /// Имя для экранного диктора: «Компрессор: сжатие».
    label: &'a str,
    /// Слово над столбиком.
    title: &'a str,
    hint: &'a str,
}

/// Метр сжатия рядом с графиком компрессора и такой же у де-эссера: столбик сверху вниз и число под
/// ним.
fn reduction(ui: &mut Ui, height: f32, db: f64, words: &Reduction) {
    let (screen, response) = ui.allocate_exact_size(vec2(METER_W, height), Sense::hover());
    response.widget_info(|| {
        let mut info = WidgetInfo::labeled(Role::Meter, true, words.label);
        info.value = Some(db);
        info.current_text_value = Some(format!("{db:.0} дБ"));
        info
    });
    let response = response.on_hover_text(words.hint);
    if !ui.is_rect_visible(screen) {
        return;
    }
    let shown = ui
        .ctx()
        .animate_value_with_time(response.id.with("gr"), db as f32, GLIDE);
    let painter = ui.painter_at(screen);
    graph::screen(&painter, screen);
    // в низком метре место — столбику, а что он показывает, говорит подсказка
    let titled = height >= 110.0;
    if titled {
        painter.text(
            pos2(screen.center().x, screen.top() + 5.0),
            Align2::CENTER_TOP,
            words.title,
            FontId::proportional(10.0),
            theme::text_faint(),
        );
    }
    let (above, below) = if titled { (22.0, 28.0) } else { (8.0, 22.0) };
    let bar = Rect::from_min_max(
        pos2(screen.left() + 11.0, screen.top() + above),
        pos2(screen.right() - 6.0, screen.bottom() - below),
    );
    graph::reduction(&painter, bar, shown, REDUCTION_MOST_DB);
    let squeezing = db >= 0.5;
    painter.text(
        pos2(screen.center().x, screen.bottom() - 6.0),
        Align2::CENTER_BOTTOM,
        if squeezing {
            format!("−{db:.0} дБ")
        } else {
            "0 дБ".into()
        },
        theme::strong(11.5),
        if squeezing {
            theme::warning()
        } else {
            theme::text_faint()
        },
    );
}

/// Пояснение под ручками, если оно помещается целиком.
pub(crate) fn note(ui: &mut Ui, text: &str) {
    let (text, size) = note_text(ui, text);
    if ui.available_height() >= size.y + 2.0 {
        ui.add_space(2.0);
        ui.label(text);
    }
}

/// Текст пояснения и сколько места он займёт на ширине панели.
fn note_text(ui: &Ui, text: &str) -> (RichText, Vec2) {
    let text = RichText::new(text).color(theme::text_faint()).size(12.5);
    let galley = egui::WidgetText::from(text.clone()).into_galley(
        ui,
        Some(egui::TextWrapMode::Wrap),
        ui.available_width(),
        egui::TextStyle::Body,
    );
    (text, galley.size())
}

/// Промежуток между графиком и метром и между ними и тем, что справа.
const GRAPH_GAP: f32 = 8.0;
const BESIDE_GRAPH: f32 = GRAPH_GAP + 6.0;
/// На панели шире этого пять ручек компрессора встают в один ряд рядом с графиком и метром.
const COMP_ABREAST: f32 = LEVEL_SIDE_LOW + GRAPH_GAP + METER_W + BESIDE_GRAPH + 5.0 * DIAL_CELL_LEAST;

/// График слева, всё остальное (`rest`) справа; в узкой панели — график, под ним остальное.
pub(crate) fn beside_graph(ui: &mut Ui, wide: bool, graph: impl FnOnce(&mut Ui), rest: impl FnOnce(&mut Ui)) {
    if !wide {
        ui.horizontal_top(graph);
        ui.add_space(6.0);
        rest(ui);
        return;
    }
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = GRAPH_GAP;
        graph(ui);
        ui.add_space(BESIDE_GRAPH - GRAPH_GAP);
        let size = ui.available_size();
        ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(size.x);
            ui.spacing_mut().item_spacing.x = 6.0;
            rest(ui);
        });
    });
}

/// Вкладка «Гейт»: график «вход и выход» с порогом и глубиной, рядом выключатель и ручки.
fn gate(ui: &mut Ui, knob: &mut Knobs, gate: &GateUnits, live: &Live, wide: bool, low: bool) {
    let gate: GateUnits = gate.clone();
    let on = gate.on;
    let mut side = level_side(ui, wide, low);
    if wide {
        side = side_by_dials(ui, side, 0.0, 5);
    }
    let law = |input: f64| {
        if input >= gate.threshold {
            input
        } else {
            input + gate.depth.min(0.0)
        }
    };
    let texts = [
        format!("{} дБ", db_text(gate.threshold)),
        format!("{} дБ", db_text(gate.depth)),
        ms(gate.attack),
        ms(gate.hold),
        ms(gate.release),
    ];
    beside_graph(
        ui,
        wide,
        |ui| {
            transfer(
                ui,
                side,
                &Transfer {
                    label: "График гейта",
                    hint: "Слева от порога гейт закрыт: звук тише на глубину. Точка — уровень на входе \
                           канала сейчас.",
                    on,
                    threshold: gate.threshold,
                    law: &law,
                    level: live.pre,
                    squeeze: 0.0,
                },
            );
        },
        |ui| {
            ui.horizontal(|ui| {
                if power(ui, "Гейт: вкл/выкл", on) {
                    knob.set("gate.bypass", if on { 1.0 } else { 0.0 }, true);
                    knob.set("gate.enabled", if on { 0.0 } else { 1.0 }, true);
                }
            });
            ui.add_space(6.0);
            let dials = [
                Dial::new(
                    "Гейт: порог",
                    "gate.thresh",
                    &texts[0],
                    "Порог: тише этого уровня гейт закрывает канал.",
                    on,
                ),
                Dial::new(
                    "Гейт: глубина",
                    "gate.depth",
                    &texts[1],
                    "Глубина: на сколько гейт делает тише, когда закрыт.",
                    on,
                ),
                Dial::new(
                    "Гейт: атака",
                    "gate.attack",
                    &texts[2],
                    "Атака: как быстро гейт открывается.",
                    on,
                ),
                Dial::new(
                    "Гейт: удержание",
                    "gate.hold",
                    &texts[3],
                    "Удержание: сколько гейт остаётся открытым после того, как стало тише порога.",
                    on,
                ),
                Dial::new(
                    "Гейт: восстановление",
                    "gate.release",
                    &texts[4],
                    "Восстановление: как плавно гейт закрывается.",
                    on,
                ),
            ];
            // уровни — в верхнем ряду, времена — в нижнем
            dial_rows(ui, knob, &[&dials[..2], &dials[2..]], 0.0);
            note(
                ui,
                "Гейт закрывает канал, пока сигнал тише порога: шум и подзвук между фразами.",
            );
        },
    );
}

/// Вкладка «Компрессор»: график «вход и выход», метр сжатия, рядом выключатель, колено и ручки.
/// `side` — сторона мастера в ключах ручек (`l.` в `m.dyn.l.ratio`); у канала — пусто.
pub(crate) fn comp(
    ui: &mut Ui,
    knob: &mut Knobs,
    comp: &CompUnits,
    side: &str,
    live: &Live,
    wide: bool,
    low: bool,
) {
    let comp: CompUnits = comp.clone();
    let on = comp.on;
    let squeeze = if on {
        (live.gr * 20.0).clamp(0.0, 20.0)
    } else {
        0.0
    };
    let knee = if comp.soft { SOFT_KNEE_DB } else { 0.0 };
    let mut graph_side = level_side(ui, wide, low);
    if wide {
        graph_side = side_by_dials(ui, graph_side, METER_W + GRAPH_GAP, 5);
    }
    let law = |input: f64| input + comp_gain(input, comp.threshold, comp.ratio, knee) + comp.out;
    // где сейчас уровень: когда компрессор сжимает — там, где кривая даёт такое сжатие; иначе —
    // уровень на входе, но не выше начала сжатия
    let level = comp_input(squeeze, comp.threshold, comp.ratio, knee)
        .filter(|_| squeeze > 0.2)
        .or_else(|| live.pre.map(|pre| pre.min(comp.threshold - knee / 2.0)));
    let texts = [
        format!("{} дБ", db_text(comp.threshold)),
        ratio(comp.ratio),
        format!("{} дБ", db_text(comp.out)),
        ms(comp.attack),
        ms(comp.release),
    ];
    let part = |name: &str| format!("dyn.{side}{name}");
    let parts = [
        part("threshold"),
        part("ratio"),
        part("outgain"),
        part("attack"),
        part("release"),
        part("softknee"),
    ];
    beside_graph(
        ui,
        wide,
        |ui| {
            transfer(
                ui,
                graph_side,
                &Transfer {
                    label: "График компрессора",
                    hint: "Правее порога кривая идёт положе: громкое становится тише. Точка — уровень \
                           сейчас, жёлтый столбик над ней — сжатие.",
                    on,
                    threshold: comp.threshold,
                    law: &law,
                    level,
                    squeeze,
                },
            );
            reduction(
                ui,
                graph_side,
                squeeze,
                &Reduction {
                    label: "Компрессор: сжатие",
                    title: "сжатие",
                    hint: "Сжатие: на сколько децибел компрессор сейчас делает тише",
                },
            );
        },
        |ui| {
            ui.horizontal(|ui| {
                if power(ui, "Компрессор: вкл/выкл", on) {
                    knob.set("dyn.bypass", if on { 1.0 } else { 0.0 }, true);
                }
                ui.add_space(8.0);
                choice(
                    ui,
                    knob,
                    "колено",
                    &parts[5],
                    &[("жёсткое", 0.0), ("мягкое", 1.0)],
                    on,
                );
            });
            ui.add_space(6.0);
            let dials = [
                Dial::new(
                    "Компрессор: порог",
                    &parts[0],
                    &texts[0],
                    "Порог: громче этого уровня компрессор начинает сжимать.",
                    on,
                ),
                Dial::new(
                    "Компрессор: ratio",
                    &parts[1],
                    &texts[1],
                    "Ratio: во сколько раз сжимать то, что громче порога. Сильнее предела Ui24R не \
                     сжимает: 2:1 — на 6 дБ, 4:1 — на 12 дБ.",
                    on,
                ),
                Dial::new(
                    "Компрессор: выход",
                    &parts[2],
                    &texts[2],
                    "Выход: вернуть громкость, которую компрессор отнял.",
                    on,
                ),
                Dial::new(
                    "Компрессор: атака",
                    &parts[3],
                    &texts[3],
                    "Атака: как быстро компрессор начинает сжимать.",
                    on,
                ),
                Dial::new(
                    "Компрессор: восстановление",
                    &parts[4],
                    &texts[4],
                    "Восстановление: как быстро компрессор отпускает, когда стало тише.",
                    on,
                ),
            ];
            // уровни — в верхнем ряду, времена — в нижнем
            dial_rows(ui, knob, &[&dials[..3], &dials[3..]], 0.0);
            note(
                ui,
                "Сжимает громкое выше порога: ratio — во сколько раз, выход — вернуть громкость.",
            );
        },
    );
}

// ---------------------------------------------------------------- де-эссер

/// Ручки де-эссера: частота, порог, ratio.
const DEESSER: [&str; 3] = ["deesser.freq", "deesser.threshold", "deesser.ratio"];
/// Экран де-эссера не ниже этого: тогда он помещается вместе с ручками и в узкой панели; в широкой,
/// где тесно, ручки под ним мельче и ближе, а в низкой он стоит с ними в ряд, вровень с их высотой.
const DIP_LEAST: f32 = 86.0;
const DIP_LEAST_TIGHT: f32 = 80.0;
const DIP_LEAST_LOW: f32 = 70.0;
/// Ширина места под ручку де-эссера: в низкой панели и в остальных.
const DEESSER_CELL_LOW: f32 = 66.0;
const DEESSER_CELL: f32 = 80.0;
/// Столько высоты узкая панель оставляет пояснению под ручками де-эссера, если экрану над ними
/// хватает остального.
const DEESSER_NOTE_ROOM: f32 = 72.0;
/// Линии на экране де-эссера: на сколько тише стало в полосе, дБ.
const DIP_GRID: [(f64, &str); 5] = [
    (0.0, "0"),
    (3.0, "−3"),
    (6.0, "−6"),
    (12.0, "−12"),
    (f64::INFINITY, "−∞"),
];

/// Вкладка «Де-эссер»: экран с вырезом, который он делает на «с» и «ш», и метр ослабления, под ними
/// выключатель, ручки и пояснение; в низкой панели всё это — в один ряд.
fn deesser(ui: &mut Ui, knob: &mut Knobs, units: &DeesserUnits, live: &Live, wide: bool) {
    let most = f64::from(REDUCTION_MOST_DB);
    let cut = if units.on {
        (live.deesser * most).clamp(0.0, most)
    } else {
        0.0
    };
    let meter = Reduction {
        label: "Де-эссер: ослабление",
        title: "тише на",
        hint: "На сколько децибел де-эссер сейчас убавляет середину своей полосы. На самом Ui24R \
               такого метра нет.",
    };
    let gap = 8.0;
    let spacing = ui.spacing().item_spacing.y;
    let room = ui.available_height();
    let tight = wide && room < DIP_LEAST + spacing + gap + knob::height(DIAL_BIG);
    let (dial, least, below) = if tight {
        (DIAL, DIP_LEAST_TIGHT, 4.0)
    } else {
        (DIAL_BIG, DIP_LEAST, gap)
    };
    let row = knob::height(dial);
    if tight && room < least + spacing + below + row {
        // целое число точек: лишняя доля точки показала бы полосу прокрутки
        let height = ui.available_height().floor().clamp(DIP_LEAST_LOW, 160.0);
        let controls = POWER.x + gap + 3.0 * DEESSER_CELL_LOW;
        let size = vec2(ui.available_width(), height);
        ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = gap;
            let width = ui.available_width() - METER_W - controls - 2.0 * gap;
            dip(ui, knob, units, cut, vec2(width, height));
            reduction(ui, height, cut, &meter);
            deesser_dials(ui, knob, units, DIAL, DEESSER_CELL_LOW);
        });
        return;
    }
    let room = room - row - below - if tight { spacing } else { 2.0 * spacing };
    let spare = if wide { 0.0 } else { DEESSER_NOTE_ROOM };
    let height = if room - spare >= 150.0 { room - spare } else { room };
    let height = height.floor().clamp(least, 460.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        let width = ui.available_width() - METER_W - gap;
        dip(ui, knob, units, cut, vec2(width, height));
        reduction(ui, height, cut, &meter);
    });
    ui.add_space(below);
    let words = "Убавляет полосу «с» и «ш», только пока они громче порога. Опускай порог, пока метр не \
                 покажет 3–6 дБ на «с»: больше — и голос шепелявит.";
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        let cell = ((ui.available_width() - POWER.x - gap) / 3.0).min(DEESSER_CELL);
        deesser_dials(ui, knob, units, dial, cell);
        if wide {
            ui.add_space(gap);
            note_beside(ui, words, row);
        }
    });
    if !wide {
        note(ui, words);
    }
}

/// Пояснение справа от ряда ручек высотой `height`, посередине его высоты, если помещается.
fn note_beside(ui: &mut Ui, text: &str, height: f32) {
    let width = ui.available_width();
    let (text, size) = note_text(ui, text);
    if width < 160.0 || size.y > height {
        return;
    }
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let at = Rect::from_center_size(rect.center(), vec2(width, size.y));
    let column = egui::Layout::top_down(egui::Align::Min);
    ui.new_child(egui::UiBuilder::new().max_rect(at).layout(column))
        .label(text);
}

/// Выключатель де-эссера и его ручки в ряду.
fn deesser_dials(ui: &mut Ui, knob: &mut Knobs, units: &DeesserUnits, diameter: f32, cell: f32) {
    let on = units.on;
    // выключатель — на высоте ручек
    let (place, _) = ui.allocate_exact_size(vec2(POWER.x, knob::height(diameter)), Sense::hover());
    let center = pos2(place.center().x, place.top() + knob::center(diameter));
    if power_at(
        ui,
        Rect::from_center_size(center, POWER),
        "Де-эссер: вкл/выкл",
        on,
    ) {
        knob.set("deesser.enabled", if on { 0.0 } else { 1.0 }, true);
    }
    let texts = [
        hz(units.hz),
        format!("{} дБ", db_text(units.threshold)),
        ratio(units.ratio),
    ];
    let words = [
        (
            "Де-эссер: частота",
            "Частота: середина полосы, которую де-эссер убавляет. «С» режет слух обычно на 5–9 кГц, «ш» — \
             ниже. Полоса широкая: стоит она на 6 кГц — тише станет и на 2 кГц.",
        ),
        (
            "Де-эссер: порог",
            "Порог: пока в полосе громче этого уровня, она становится тише. Ui24R срабатывает на 18 дБ \
             выше, чем пишет: −45 дБ на ручке — это −27 дБ в полосе.",
        ),
        (
            "Де-эссер: ratio",
            "Ratio: самый глубокий вырез. 2:1 — не больше 6 дБ, 4:1 — 12 дБ, ∞:1 — сколько понадобится.",
        ),
    ];
    ui.spacing_mut().item_spacing.x = 0.0;
    for (k, (label, hint)) in words.into_iter().enumerate() {
        let mut d = Dial::new(label, DEESSER[k], &texts[k], hint, on);
        d.reset = units.reset.map(|reset| reset[k]);
        dial(ui, knob, diameter, cell, &d);
    }
}

/// Поле экрана де-эссера: по ширине — частоты, те же, что у EQ, по высоте — сколько звука осталось
/// в полосе. Верх поля (нуль) — весь, низ — ничего: ход ручки ratio лежит по высоте.
fn dip_plot(screen: Rect) -> FreqPlot {
    let zero = screen.top() + (screen.height() * 0.12).clamp(14.0, 24.0);
    let half = screen.bottom() - 20.0 - zero;
    FreqPlot {
        area: Rect::from_min_max(
            pos2(screen.left() + 14.0, zero - half),
            pos2(screen.right() - 14.0, zero + half),
        ),
        low: EQ_LOW_HZ,
        high: EQ_HIGH_HZ,
        span: 1.0,
    }
}

/// Место на поле экрана де-эссера, где в полосе осталась доля звука `left`.
fn dip_share(left: f64) -> f64 {
    left - 1.0
}

/// Экран де-эссера размером `size`: вырез, глубже которого он не убавляет (пунктир), вырез сейчас —
/// `cut` дБ (жёлтый) — и ручка на самой глубокой точке. Её тянут вбок — частота, вверх и вниз —
/// ratio; колесо — порог, двойной щелчок — всё как после сброса.
fn dip(ui: &mut Ui, knob: &mut Knobs, units: &DeesserUnits, cut: f64, size: Vec2) {
    let (screen, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Image, true, "График де-эссера"));
    let plot = dip_plot(screen);
    // какую долю ширины поля занимает ход ручки частоты: концы хода присылает программа
    let run = plot.share(units.range[1]) - plot.share(units.range[0]);
    // ручки, которые держат, увели от положений, которые знает программа: на столько же долей хода
    // сдвинут вырез (как у EQ, [`eq_shown`])
    let moved =
        |ui: &Ui, knob: &Knobs, part: &str| knob.held(ui, part).map_or(0.0, |raw| raw - knob.raw(part));
    let [freq, threshold, depth] = DEESSER;
    let shown = |ui: &Ui, knob: &Knobs| {
        let left = units.ratio.map_or(0.0, |ratio| 1.0 / ratio.max(1.0));
        (
            plot.hz_at(plot.share(units.hz) + moved(ui, knob, freq) * run),
            (left + moved(ui, knob, depth)).clamp(0.0, 1.0),
        )
    };
    let place = |(hz, left): (f64, f64)| pos2(plot.x(hz), plot.y(dip_share(left)));
    let grab = Rect::from_center_size(place(shown(ui, knob)), Vec2::splat(2.0 * graph::HANDLE_GRAB));
    let sense = if units.on {
        Sense::click_and_drag()
    } else {
        Sense::hover()
    };
    let handle = ui.interact(grab, Id::unique("channel-deesser-handle"), sense);
    let text = format!(
        "{} · {} · до {} дБ",
        hz(units.hz),
        ratio(units.ratio),
        units
            .ratio
            .map_or_else(|| "−∞".into(), |ratio| db_text(-20.0 * ratio.max(1.0).log10())),
    );
    handle.widget_info(|| {
        let mut info = WidgetInfo::labeled(Role::Slider, units.on, "Де-эссер на графике");
        info.current_text_value = Some(text.clone());
        info
    });
    if units.on {
        // поле графика — только нижняя половина поля [`FreqPlot`]
        let travel = vec2(run as f32 * plot.area.width(), plot.area.height() / 2.0);
        let from = [knob.shown(ui, freq), knob.shown(ui, depth)];
        if let (true, Some(reset)) = (handle.double_clicked(), units.reset) {
            for (part, value) in DEESSER.into_iter().zip(reset) {
                knob.turn(ui, part, value, true);
            }
        } else if let Some(([f, left], last)) = dragged(ui, &handle, from, travel) {
            knob.lead(ui, freq, f, last);
            knob.lead(ui, depth, left, last);
        } else if knob.wheel && handle.hovered() {
            let steps = wheel_steps(ui);
            if steps != 0.0 {
                let to = knob.shown(ui, threshold) + steps * knob::WHEEL_STEP;
                knob.lead(ui, threshold, to, true);
            }
        }
    }
    if !ui.is_rect_visible(screen) {
        return;
    }
    let hot = handle.hovered() || handle.dragged() || handle.is_pointer_button_down_on();
    let (hz, left) = shown(ui, knob);
    let now = f64::from(
        ui.ctx()
            .animate_value_with_time(response.id.with("cut"), cut as f32, GLIDE),
    );
    let painter = ui.painter_at(screen);
    graph::screen(&painter, screen);
    plot.freq_grid(&painter, screen);
    dip_grid(&painter, screen, &plot);
    let zero = plot.y(0.0);
    // вырез — от края экрана до края, по точке на два пикселя; выше половины частоты дискретизации
    // звука нет
    let steps = (screen.width() / 2.0).max(2.0) as usize;
    let curve = |left: f64| -> Vec<Pos2> {
        let stage = notch(hz, units.q, left).map(|c| (c, 1));
        let at = |k: usize| {
            let x = screen.left() + screen.width() * k as f32 / steps as f32;
            let octaves = f64::from((x - plot.area.left()) / plot.area.width());
            let hz = plot.low * (plot.high / plot.low).powf(octaves);
            let left = 10f64.powf(level(stage.as_slice(), hz.min(SR / 2.0)) / 20.0);
            pos2(x, plot.y(dip_share(left)))
        };
        (0..=steps).map(at).collect()
    };
    let ink = if units.on {
        theme::text_dim()
    } else {
        theme::text_faint()
    };
    let deepest = curve(left);
    if units.on {
        graph::fill(&painter, &deepest, zero, theme::accent(), 0.22, 0.05);
    }
    painter.extend(Shape::dashed_line(&deepest, Stroke::new(1.2, ink), 4.0, 3.0));
    if now > 0.2 {
        let points = curve(10f64.powf(-now / 20.0));
        graph::fill(&painter, &points, zero, theme::warning(), 0.45, 0.12);
        painter.add(Shape::line(points, Stroke::new(2.0, theme::warning())));
    } else {
        let color = if units.on {
            theme::text()
        } else {
            theme::text_faint()
        };
        painter.hline(screen.x_range(), zero, Stroke::new(2.0, color));
    }
    let center = place((hz, left));
    graph::handle(
        &painter,
        &Handle {
            center,
            color: theme::accent(),
            mark: Mark::Text("DS"),
            selected: false,
            hot: hot && units.on,
            active: units.on,
        },
    );
    if hot {
        graph::bubble(&painter, center, &text, screen);
    }
    response.on_hover_text(
        "Пунктир — самый глубокий вырез при этом ratio, жёлтый — что де-эссер убирает сейчас. Ручку DS \
         тяни вбок — частота, вверх и вниз — ratio, колесо над ней — порог. На самом Ui24R де-эссер \
         открывается из EQ.",
    );
}

/// Сетка экрана де-эссера по высоте: на сколько тише стало, дБ. В низком экране подписаны не все
/// линии.
fn dip_grid(painter: &egui::Painter, screen: Rect, plot: &FreqPlot) {
    // «−3» и «−6» ближе всех: между ними пятая часть высоты
    let dense = plot.area.height() / 2.0 < 60.0;
    for (k, (db, label)) in DIP_GRID.into_iter().enumerate() {
        let y = plot.y(dip_share(10f64.powf(-db / 20.0)));
        let color = if db == 0.0 {
            theme::text_faint().gamma_multiply(0.55)
        } else {
            theme::screen_grid()
        };
        painter.hline(screen.x_range(), y, Stroke::new(1.0, color));
        if dense && k % 2 == 1 {
            continue;
        }
        painter.text(
            pos2(screen.left() + 5.0, y - 1.0),
            Align2::LEFT_BOTTOM,
            label,
            FontId::proportional(10.0),
            theme::text_faint(),
        );
    }
}

// ---------------------------------------------------------------- посылы

/// Вкладка «Посылы»: посылы на эффекты урока, рядом сам канал — панорама и фаза.
fn sends(ui: &mut Ui, knob: &mut Knobs, units: &DetailUnits, live: &Live, wide: bool) {
    let list = units.sends.clone();
    let units = units.clone();
    if !wide {
        send_rows(ui, knob, &list, live, SEND_CARDS);
        ui.add_space(8.0);
        channel_knobs(ui, knob, &units);
        return;
    }
    let right = 196.0;
    let gap = 28.0;
    let left = (ui.available_width() - right - gap).max(200.0);
    let row = ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        let column = |ui: &mut Ui, width: f32, add: &mut dyn FnMut(&mut Ui)| {
            ui.allocate_ui_with_layout(
                vec2(width, ui.available_height()),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing.x = 6.0;
                    add(ui);
                },
            )
            .response
            .rect
        };
        let first = column(ui, left, &mut |ui| {
            let form = SendForm::of(ui, list.len());
            send_rows(ui, knob, &list, live, form);
        });
        column(ui, right, &mut |ui| channel_knobs(ui, knob, &units));
        first.right() + gap / 2.0
    });
    // черта между посылами и ручками канала
    ui.painter().vline(
        row.inner,
        row.response.rect.y_range(),
        Stroke::new(1.0, theme::border()),
    );
}

/// Как стоят плашки посылов.
#[derive(Debug, Clone, Copy, PartialEq)]
struct SendForm {
    /// Посыл в одну строку, а не в две.
    line: bool,
    /// Поле плашки сверху и снизу и промежуток между плашками.
    pad: i8,
    gap: f32,
    /// Есть ли место заголовку.
    title: bool,
}

/// Посыл в две строки: имя и уровень, под ними фейдер и кнопки.
const SEND_CARDS: SendForm = SendForm {
    line: false,
    pad: 8,
    gap: 12.0,
    title: true,
};
/// Поле плашки слева и справа.
const SEND_SIDE: i8 = 12;
/// В одну строку: поле плашки сверху и снизу — от и до — и промежуток между плашками.
const SEND_LINE_PAD: [i8; 2] = [0, 5];
const SEND_LINE_GAP: f32 = 3.0;
/// В одной строке: место под уровень, самый короткий фейдер, самое короткое имя и зазор между ними.
const SEND_LEVEL_W: f32 = 58.0;
const SEND_FADER_LEAST: f32 = 80.0;
const SEND_NAME_LEAST: f32 = 64.0;
const SEND_SPACE: f32 = 8.0;
/// Кнопки посыла «вкл», «после», «до» и промежуток между ними.
const SEND_BUTTONS: [f32; 3] = [40.0, 56.0, 36.0];
const SEND_BUTTON_GAP: f32 = 3.0;
const SEND_BUTTONS_W: f32 = SEND_BUTTONS[0] + SEND_BUTTONS[1] + SEND_BUTTONS[2] + 2.0 * SEND_BUTTON_GAP;
/// Всё, что стоит в строке рядом с именем, при самом коротком фейдере.
const SEND_BESIDE_NAME: f32 = SEND_FADER_LEAST + SEND_LEVEL_W + SEND_BUTTONS_W + 3.0 * SEND_SPACE;
/// Зазор под заголовком посылов и ручек канала.
const SEND_TITLE_GAP: f32 = 4.0;

impl SendForm {
    /// Плашки для `count` посылов на месте, которое осталось в `ui`: в две строки, а не помещаются
    /// все по высоте — в одну. Место под слова о закрытых возвратах считается всегда: появятся они,
    /// пока фейдер под рукой, — плашки не сдвинутся.
    fn of(ui: &Ui, count: usize) -> SendForm {
        let spacing = ui.spacing().item_spacing.y;
        let text = |font: FontId| {
            let galley = ui.painter().layout_no_wrap("Ё".into(), font, Color32::WHITE);
            galley.size().y + spacing
        };
        let (room, n) = (ui.available_height(), count.max(1) as f32);
        let title = text(theme::strong(13.5)) + SEND_TITLE_GAP;
        let shut = text(FontId::proportional(12.0));
        let height = |inside: f32, pad: i8, gap: f32| n * (inside + 2.0 * f32::from(pad)) + (n - 1.0) * gap;
        let inside = ui.spacing().interact_size.y + spacing + FADER_H + shut;
        let cards = title + height(inside, SEND_CARDS.pad, SEND_CARDS.gap);
        let least = SEND_NAME_LEAST + SEND_BESIDE_NAME + 2.0 * f32::from(SEND_SIDE);
        if cards <= room || ui.available_width() < least {
            return SEND_CARDS;
        }
        let [pad, most] = SEND_LINE_PAD;
        let lines = height(FADER_H, pad, SEND_LINE_GAP) + shut;
        let titled = title + lines <= room;
        let spare = room - lines - if titled { title } else { 0.0 };
        // лишнее — полям плашек, чтобы они не жались кверху
        let more = (spare / (2.0 * n)).floor().clamp(0.0, f32::from(most - pad));
        SendForm {
            line: true,
            pad: pad + more as i8,
            gap: SEND_LINE_GAP,
            title: titled,
        }
    }
}

/// Посылы канала на эффекты: у каждого имя эффекта, фейдер, уровень, «вкл» и «до или после
/// фейдера».
fn send_rows(ui: &mut Ui, knob: &mut Knobs, list: &[SendUnits], live: &Live, form: SendForm) {
    if form.title {
        ui.label(RichText::new("Посылы на эффекты").font(theme::strong(13.5)));
        ui.add_space(SEND_TITLE_GAP);
    }
    if list.is_empty() {
        ui.label(RichText::new("в этом уроке эффектов нет").color(theme::text_faint()));
        return;
    }
    let spacing = ui.spacing().item_spacing.y;
    let name_w = send_names_width(ui, list, ui.available_width() - 2.0 * f32::from(SEND_SIDE));
    for (k, send) in list.iter().enumerate() {
        if k > 0 {
            ui.add_space(form.gap - spacing);
        }
        // посыл — плашкой того же цвета, что полоса его эффекта на пульте урока
        egui::Frame::new()
            .fill(theme::fx_panel())
            .corner_radius(theme::RADIUS)
            .inner_margin(egui::Margin::symmetric(SEND_SIDE, form.pad))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if form.line {
                    send_line(ui, knob, send, name_w);
                } else {
                    send_card(ui, knob, send, live);
                }
            });
    }
    if form.line {
        shut_returns(ui, list, live);
    }
    if ui.available_height() >= SEND_TITLE_GAP {
        ui.add_space(SEND_TITLE_GAP);
    }
    note(
        ui,
        "Посыл подмешивает канал в эффект. «После» — посыл идёт за фейдером канала, «до» — \
         не зависит от него.",
    );
}

/// Под плашками в одну строку — у каких открытых посылов закрыт возврат эффекта, одной строкой.
fn shut_returns(ui: &mut Ui, list: &[SendUnits], live: &Live) {
    let shut: Vec<String> = list
        .iter()
        .filter(|send| send_is_shut(send, live))
        .map(|send| format!("FX{}", send.fx.max(1)))
        .collect();
    let words = match shut.len() {
        0 => return,
        1 => format!("Возврат {} на пульте закрыт: эффекта не слышно.", shut[0]),
        _ => format!(
            "Возвраты {} на пульте закрыты: эффектов не слышно.",
            shut.join(", ")
        ),
    };
    ui.add(egui::Label::new(RichText::new(words).color(theme::warning()).size(12.0)).truncate());
}

/// Имя эффекта посыла: «FX1 · Plate».
fn send_name(send: &SendUnits) -> String {
    let fx = send.fx.max(1);
    if send.name.is_empty() {
        format!("FX{fx}")
    } else {
        format!("FX{fx} · {}", send.name)
    }
}

/// Уровень посыла: «−12.5 дБ», «−∞».
fn send_db(send: &SendUnits) -> String {
    let db = |db| format!("{} дБ", db_text(db));
    send.db.map_or_else(|| "−∞".to_string(), db)
}

/// Посыл открыт, а возврат эффекта на пульте закрыт: эффекта не слышно.
fn send_is_shut(send: &SendUnits, live: &Live) -> bool {
    let back = live.fx.iter().find(|strip| strip.index == send.fx.max(1));
    send.on && send.db.is_some() && back.is_some_and(|strip| strip.mute || strip.fader < -90.0)
}

/// Сколько места в строке шириной `inside` взять именам эффектов: по самому длинному, но не больше,
/// чем остаётся рядом с самым коротким фейдером.
fn send_names_width(ui: &Ui, list: &[SendUnits], inside: f32) -> f32 {
    let width = |send: &SendUnits| {
        let galley = ui
            .painter()
            .layout_no_wrap(send_name(send), theme::strong(12.5), Color32::WHITE);
        galley.size().x.ceil() + 1.0
    };
    let widest = list.iter().map(width).fold(0.0, f32::max);
    widest.min(inside - SEND_BESIDE_NAME).max(SEND_NAME_LEAST)
}

/// Имя эффекта и уровень посыла: слова одного размера; уровень выключенного посыла бледный.
fn send_words(send: &SendUnits) -> (RichText, RichText) {
    let color = if send.on {
        theme::text()
    } else {
        theme::text_faint()
    };
    let font = theme::strong(12.5);
    (
        RichText::new(send_name(send)).font(font.clone()),
        RichText::new(send_db(send)).font(font).color(color),
    )
}

/// Посыл плашкой в две строки: имя эффекта и уровень, под ними фейдер и кнопки.
fn send_card(ui: &mut Ui, knob: &mut Knobs, send: &SendUnits, live: &Live) {
    let fx = send.fx.max(1);
    let (name, level) = send_words(send);
    egui::containers::Sides::new().shrink_left().truncate().show(
        ui,
        |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(name);
            let back = live.fx.iter().find(|strip| strip.index == fx);
            if let Some(kind) = back.map(|strip| strip.kind.as_str()).filter(|k| !k.is_empty()) {
                ui.add(
                    egui::Label::new(RichText::new(kind).color(theme::text_faint()).size(12.0)).truncate(),
                );
            }
        },
        |ui| {
            ui.label(level);
        },
    );
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = SEND_BUTTON_GAP;
        let width = ui.available_width() - SEND_BUTTONS_W - SEND_SPACE - SEND_BUTTON_GAP;
        send_fader(ui, knob, send, width.max(SEND_FADER_LEAST));
        ui.add_space(SEND_SPACE);
        send_buttons(ui, knob, send);
    });
    if send_is_shut(send, live) {
        ui.label(
            RichText::new(format!(
                "Возврат FX{fx} на пульте закрыт: посыл не слышно, пока не поднят его фейдер."
            ))
            .color(theme::warning())
            .size(12.0),
        );
    }
}

/// Посыл в одну строку: имя эффекта (место под него — `name_w`), фейдер, уровень и кнопки.
fn send_line(ui: &mut Ui, knob: &mut Knobs, send: &SendUnits, name_w: f32) {
    let (name, level) = send_words(send);
    let place = |ui: &mut Ui, width: f32, layout: egui::Layout, text: RichText| {
        let (rect, _) = ui.allocate_exact_size(vec2(width, FADER_H), Sense::hover());
        ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout))
            .add(egui::Label::new(text).truncate());
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = SEND_SPACE;
        place(ui, name_w, egui::Layout::left_to_right(egui::Align::Center), name);
        let width = ui.available_width() - SEND_LEVEL_W - SEND_BUTTONS_W - 2.0 * SEND_SPACE;
        send_fader(ui, knob, send, width.max(SEND_FADER_LEAST));
        place(
            ui,
            SEND_LEVEL_W,
            egui::Layout::right_to_left(egui::Align::Center),
            level,
        );
        ui.spacing_mut().item_spacing.x = SEND_BUTTON_GAP;
        send_buttons(ui, knob, send);
    });
}

/// Фейдер посыла шириной `width`.
fn send_fader(ui: &mut Ui, knob: &mut Knobs, send: &SendUnits, width: f32) {
    let fx = send.fx.max(1);
    fader(
        ui,
        knob,
        width,
        &format!("FX{fx}: уровень"),
        &format!("fx.{}.value", fx - 1),
        &send_db(send),
        theme::envelope(),
        send.on,
    );
}

/// Кнопки посыла: включён ли он, до фейдера канала или после.
fn send_buttons(ui: &mut Ui, knob: &mut Knobs, send: &SendUnits) {
    let fx = send.fx.max(1);
    let [on, post, pre] = SEND_BUTTONS.map(|width| vec2(width, 22.0));
    let mut button = |text: &str, what: &str, now: bool, size: Vec2| {
        toggle_sized(ui, text, &format!("FX{fx}: {what}"), now, true, size)
    };
    let switched = button(if send.on { "вкл" } else { "выкл" }, "вкл/выкл", send.on, on);
    let after = button("после", "после фейдера", send.post, post);
    let before = button("до", "до фейдера", !send.post, pre);
    let part = |what: &str| format!("fx.{}.{what}", fx - 1);
    if switched {
        knob.set(&part("mute"), if send.on { 1.0 } else { 0.0 }, true);
    }
    if after && !send.post {
        knob.set(&part("post"), 1.0, true);
    }
    if before && send.post {
        knob.set(&part("post"), 0.0, true);
    }
}

/// Ручки самого канала на вкладке «Посылы»: панорама и фаза.
fn channel_knobs(ui: &mut Ui, knob: &mut Knobs, units: &DetailUnits) {
    ui.label(RichText::new("Канал").font(theme::strong(13.5)));
    ui.add_space(SEND_TITLE_GAP);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let text = pan_text(units.pan);
        let spec = Dial::new(
            "Канал: панорама",
            "pan",
            &text,
            "Панорама: где канал стоит между левой и правой колонкой.",
            true,
        )
        .centered();
        dial(ui, knob, 46.0, 86.0, &spec);
        // фаза: кнопка на высоте ручки, сверху и снизу — подпись и состояние, как у ручки
        let size = vec2(92.0, knob::height(46.0));
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        ui.painter().text(
            knob::caption_at(rect),
            Align2::CENTER_CENTER,
            "фаза",
            knob::caption_font(),
            theme::text_dim(),
        );
        ui.painter().text(
            knob::value_at(rect),
            Align2::CENTER_CENTER,
            if units.invert {
                "перевёрнута"
            } else {
                "прямая"
            },
            knob::value_font(),
            theme::text(),
        );
        let at = Rect::from_center_size(
            pos2(rect.center().x, rect.top() + knob::center(46.0)),
            vec2(44.0, 28.0),
        );
        let mut cell = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(at)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        if toggle_sized(&mut cell, "Ø", "Канал: фаза", units.invert, true, at.size()) {
            knob.set("invert", if units.invert { 0.0 } else { 1.0 }, true);
        }
    });
}

/// Частота для подписи: «80 Гц», «1.25 кГц», «12.5 кГц».
pub fn hz(v: f64) -> String {
    if v >= 10_000.0 {
        format!("{:.1} кГц", v / 1000.0)
    } else if v >= 1000.0 {
        format!("{:.2} кГц", v / 1000.0)
    } else {
        format!("{v:.0} Гц")
    }
}

/// Время для подписи: «3.5 мс», «120 мс», «1.25 с».
pub fn ms(v: f64) -> String {
    if v >= 1000.0 {
        format!("{:.2} с", v / 1000.0)
    } else if v < 10.0 {
        format!("{v:.1} мс")
    } else {
        format!("{v:.0} мс")
    }
}

/// Ratio компрессора: «2.50:1», «4.0:1», «∞:1».
pub fn ratio(r: Option<f64>) -> String {
    match r {
        None => "∞:1".into(),
        Some(r) if r < 3.0 => format!("{r:.2}:1"),
        Some(r) => format!("{r:.1}:1"),
    }
}

/// Панорама: «центр», «L 50», «R 30».
pub fn pan_text(v: f64) -> String {
    let v = v.round() as i64;
    match v {
        0 => "центр".into(),
        v if v < 0 => format!("L {}", -v),
        v => format!("R {v}"),
    }
}

// --- АЧХ канального EQ: те же биквады, что в звуке пульта (RBJ при 48 кГц)

const SR: f64 = 48_000.0;

/// Биквад: b0, b1, b2, a1, a2 (a0 = 1).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Coef([f64; 5]);

pub(crate) fn high_pass(hz: f64, q: f64) -> Option<Coef> {
    if hz < 20.1 {
        return None;
    }
    let w = 2.0 * PI * hz / SR;
    let (c, a) = (w.cos(), w.sin() / (2.0 * q));
    let n = 1.0 / (1.0 + a);
    Some(Coef([
        0.5 * (1.0 + c) * n,
        -(1.0 + c) * n,
        0.5 * (1.0 + c) * n,
        -2.0 * c * n,
        (1.0 - a) * n,
    ]))
}

pub(crate) fn low_pass(hz: f64, q: f64) -> Option<Coef> {
    if hz > 22_049.9 {
        return None;
    }
    let w = 2.0 * PI * hz / SR;
    let (c, a) = (w.cos(), w.sin() / (2.0 * q));
    let n = 1.0 / (1.0 + a);
    Some(Coef([
        0.5 * (1.0 - c) * n,
        (1.0 - c) * n,
        0.5 * (1.0 - c) * n,
        -2.0 * c * n,
        (1.0 - a) * n,
    ]))
}

pub(crate) fn peak(hz: f64, q: f64, gain_db: f64) -> Option<Coef> {
    if gain_db.abs() <= 0.001 {
        return None;
    }
    let a = 10f64.powf(gain_db / 40.0);
    let w = 2.0 * PI * hz / SR;
    let c = w.cos();
    let bw = w * (2.0 * PI - w) / (q * (4.0 * PI - w));
    let n = 1.0 / (1.0 + bw / a);
    Some(Coef([
        (1.0 + bw * a) * n,
        -2.0 * c * n,
        (1.0 - bw * a) * n,
        -2.0 * c * n,
        (1.0 - bw / a) * n,
    ]))
}

/// Вырез де-эссера: из звука вычли долю его полосы с серединой `hz` и добротностью `q`, и в середине
/// осталась доля `left`. Это тот же «колокол», что у полосы EQ, только ширина задана полосой, какой
/// бы глубины вырез ни был. `None` — осталось всё.
fn notch(hz: f64, q: f64, left: f64) -> Option<Coef> {
    let left = left.clamp(1e-4, 1.0);
    peak(hz.max(20.0), q.max(0.05) / left.sqrt(), 20.0 * left.log10())
}

/// |H(e^jw)|² биквада.
fn mag2(Coef([b0, b1, b2, a1, a2]): Coef, w: f64) -> f64 {
    let (cw, c2w, sw, s2w) = (w.cos(), (2.0 * w).cos(), w.sin(), (2.0 * w).sin());
    let (nr, ni) = (b0 + b1 * cw + b2 * c2w, -(b1 * sw + b2 * s2w));
    let (dr, di) = (1.0 + a1 * cw + a2 * c2w, -(a1 * sw + a2 * s2w));
    (nr * nr + ni * ni) / (dr * dr + di * di)
}

/// Звено EQ: биквад и сколько раз он стоит подряд (срез 24 дБ на октаву — дважды).
pub(crate) type Stage = (Coef, usize);

/// Звенья EQ по отдельности: по ним рисуются и общая кривая, и «колокол» каждой полосы.
struct Stages {
    hpf: Option<Stage>,
    /// По звену на полосу; `None` — полоса в нуле и кривую не меняет.
    bands: Vec<Option<Stage>>,
    lpf: Option<Stage>,
}

impl Stages {
    fn of(eq: &EqUnits) -> Stages {
        let times = |slope: u32| if slope >= 24 { 2 } else { 1 };
        Stages {
            hpf: (eq.hpf > 0.0)
                .then(|| high_pass(eq.hpf.clamp(20.0, 1000.0), SQRT_2 / 2.0))
                .flatten()
                .map(|c| (c, times(eq.hpf_slope))),
            bands: eq
                .bands
                .iter()
                .map(|Band { hz, db, q }| peak(hz.max(20.0), q.max(0.05), *db).map(|c| (c, 1)))
                .collect(),
            lpf: (eq.lpf > 0.0)
                .then(|| low_pass(eq.lpf.clamp(1000.0, 22_050.0), SQRT_2 / 2.0))
                .flatten()
                .map(|c| (c, times(eq.lpf_slope))),
        }
    }

    /// Все звенья: порядок на кривую не влияет.
    fn all(&self) -> Vec<Stage> {
        let bands = self.bands.iter().flatten().copied();
        self.cuts().into_iter().chain(bands).collect()
    }

    /// Фильтры HPF и LPF: выключатель EQ их не трогает.
    fn cuts(&self) -> Vec<Stage> {
        self.hpf.into_iter().chain(self.lpf).collect()
    }
}

/// Уровень звеньев `stages` на частоте `hz`, дБ.
pub(crate) fn level(stages: &[Stage], hz: f64) -> f64 {
    let w = 2.0 * PI * hz / SR;
    let m2: f64 = stages.iter().map(|(c, n)| mag2(*c, w).powi(*n as i32)).product();
    10.0 * m2.max(1e-12).log10()
}

/// Точки АЧХ (Гц, дБ) по логарифмической сетке 20 Гц…22 кГц. Выключенный EQ рисуется тоже
/// (серым), как на странице `/mixer`.
pub fn response_points(eq: &EqUnits, points: usize) -> Vec<(f64, f64)> {
    let stages = Stages::of(eq).all();
    let points = points.max(2);
    (0..points)
        .map(|k| {
            let f = EQ_LOW_HZ * (EQ_HIGH_HZ / EQ_LOW_HZ).powf(k as f64 / (points - 1) as f64);
            (f, level(&stages, f))
        })
        .collect()
}

/// Метки обработки на полосе пульта: что включено в канале. Де-эссер (DS) — сразу за EQ: на Ui24R он
/// открывается оттуда же.
pub fn flags(hpf: f64, eq: bool, comp: bool, gate: bool, deesser: bool) -> Vec<&'static str> {
    [
        ("HPF", hpf > 0.0),
        ("EQ", eq),
        ("DS", deesser),
        ("COMP", comp),
        ("GATE", gate),
    ]
    .into_iter()
    .filter(|(_, on)| *on)
    .map(|(name, _)| name)
    .collect()
}

/// Цвет метки COMP, когда компрессор сейчас сжимает, и DS, когда убавляет де-эссер.
pub fn squeezing() -> Color32 {
    theme::warning()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(points: &[(f64, f64)], f: f64) -> f64 {
        points
            .iter()
            .min_by(|a, b| (a.0 - f).abs().total_cmp(&(b.0 - f).abs()))
            .unwrap()
            .1
    }

    fn eq(hpf: f64, slope: u32, bands: &[(f64, f64, f64)]) -> EqUnits {
        EqUnits {
            on: true,
            hpf,
            hpf_slope: slope,
            lpf: 0.0,
            lpf_slope: 12,
            bands: bands.iter().map(|&(hz, db, q)| Band { hz, db, q }).collect(),
        }
    }

    #[test]
    fn a_flat_eq_is_flat() {
        let points = response_points(&eq(0.0, 12, &[(100.0, 0.0, 1.0), (1000.0, 0.0, 1.0)]), 120);
        assert_eq!(points.len(), 120);
        assert!((points[0].0 - 20.0).abs() < 1e-9 && (points[119].0 - 22_050.0).abs() < 0.01);
        assert!(points.iter().all(|(_, db)| db.abs() < 1e-9));
    }

    #[test]
    fn a_band_lifts_its_frequency() {
        let points = response_points(&eq(0.0, 12, &[(1000.0, 6.0, 1.0)]), 400);
        let top = at(&points, 1000.0);
        assert!((top - 6.0).abs() < 0.2, "{top}");
        assert!(at(&points, 50.0).abs() < 0.3 && at(&points, 15_000.0).abs() < 0.6);
    }

    #[test]
    fn hpf_cuts_below_and_24_cuts_twice_as_steep() {
        let gentle = response_points(&eq(100.0, 12, &[]), 600);
        let steep = response_points(&eq(100.0, 24, &[]), 600);
        assert!((at(&gentle, 100.0) + 3.0).abs() < 0.3, "{}", at(&gentle, 100.0));
        assert!((at(&steep, 100.0) + 6.0).abs() < 0.5, "{}", at(&steep, 100.0));
        assert!((at(&gentle, 50.0) + 12.3).abs() < 1.0, "{}", at(&gentle, 50.0));
        assert!((at(&steep, 50.0) - 2.0 * at(&gentle, 50.0)).abs() < 0.5);
        assert!(at(&gentle, 1000.0).abs() < 0.1);
    }

    #[test]
    fn each_band_has_its_own_bell() {
        let eq = eq(100.0, 12, &[(120.0, 0.0, 1.0), (1000.0, 6.0, 1.0)]);
        let stages = Stages::of(&eq);
        assert!(stages.hpf.is_some() && stages.lpf.is_none());
        assert!(stages.bands[0].is_none(), "полоса в нуле кривую не меняет");
        let bell = stages.bands[1].unwrap();
        assert!((level(&[bell], 1000.0) - 6.0).abs() < 0.05);
        assert!(level(&[bell], 60.0).abs() < 0.2, "вдали от полосы — нуль");
        // общая кривая — сумма звеньев
        let all = stages.all();
        assert_eq!((all.len(), stages.cuts().len()), (2, 1));
        let sum = level(&[stages.hpf.unwrap()], 300.0) + level(&[bell], 300.0);
        assert!((level(&all, 300.0) - sum).abs() < 1e-9);
    }

    #[test]
    fn the_deesser_cuts_a_wide_band() {
        let (hz, q) = (9500.0, 0.15);
        let at = |left: f64, f: f64| level(&[(notch(hz, q, left).unwrap(), 1)], f);
        for left in [0.9, 0.5, 0.25] {
            assert!((at(left, hz) - 20.0 * left.log10()).abs() < 1e-6, "{left}");
        }
        // так полосу убавляет настоящий пульт: и вдвое, и впятеро ниже середины ещё заметно
        for (f, db) in [(3000.0, -4.4), (2000.0, -3.2), (1000.0, -1.3), (500.0, -0.4)] {
            assert!((at(0.5, f) - db).abs() < 0.06, "{f} Гц: {}", at(0.5, f));
        }
        // звук минус доля его полосы: ширина полосы от глубины не зависит
        let w = 2.0 * PI * hz / SR;
        let alpha = w * (2.0 * PI - w) / (q * (4.0 * PI - w));
        for left in [0.75, 0.1] {
            let n = 1.0 / (1.0 + alpha);
            let (b1, a2) = (-2.0 * w.cos() * n, (1.0 - alpha) * n);
            let want = Coef([(1.0 + alpha * left) * n, b1, (1.0 - alpha * left) * n, b1, a2]);
            for f in [300.0, 4000.0, 15_000.0] {
                assert!(
                    (at(left, f) - level(&[(want, 1)], f)).abs() < 1e-6,
                    "{left}: {f} Гц"
                );
            }
        }
        assert!(notch(hz, q, 1.0).is_none(), "ratio 1:1 — выреза нет");
        assert!(at(0.0, hz) < -60.0, "∞:1 — в середине ничего не осталось");
    }

    #[test]
    fn the_compressor_curve_and_its_way_back() {
        // жёсткое колено: ниже порога не трогает, выше — по ratio
        assert_eq!(comp_gain(-30.0, -18.0, Some(4.0), 0.0), 0.0);
        assert!((comp_gain(-6.0, -18.0, Some(4.0), 0.0) + 9.0).abs() < 1e-9);
        assert!(
            (comp_gain(-6.0, -18.0, None, 0.0) + 12.0).abs() < 1e-9,
            "∞:1 — всё, что выше"
        );
        // мягкое колено начинается за полширины до порога и сходится с прямой через полширины
        assert_eq!(comp_gain(-24.0, -18.0, Some(4.0), 12.0), 0.0);
        assert!((comp_gain(-18.0, -18.0, Some(4.0), 12.0) + 1.125).abs() < 1e-9);
        assert!((comp_gain(-12.0, -18.0, Some(4.0), 12.0) + 4.5).abs() < 1e-9);
        // по сжатию находится уровень на входе
        for knee in [0.0, 12.0] {
            for input in [-20.0, -15.0, -9.0, 0.0] {
                let squeeze = -comp_gain(input, -18.0, Some(4.0), knee);
                if squeeze <= 0.0 {
                    continue;
                }
                let back = comp_input(squeeze, -18.0, Some(4.0), knee).unwrap();
                assert!((back - input).abs() < 1e-9, "колено {knee}: {input} → {back}");
            }
        }
        assert_eq!(comp_input(3.0, -18.0, Some(1.0), 0.0), None, "1:1 не сжимает");
        assert_eq!(comp_input(0.0, -18.0, Some(4.0), 0.0), None);
    }

    #[test]
    fn groups_of_knobs_wrap_into_rows() {
        assert_eq!(wrap(&[100.0, 100.0, 100.0], 330.0, 10.0), [3]);
        assert_eq!(wrap(&[100.0, 100.0, 100.0], 300.0, 10.0), [2, 1]);
        assert_eq!(wrap(&[100.0, 250.0, 100.0], 260.0, 10.0), [1, 1, 1]);
        assert_eq!(wrap(&[400.0], 260.0, 10.0), [1], "шире ряда — всё равно в ряд");
        assert!(wrap(&[], 260.0, 10.0).is_empty());
        // широкая панель вмещает ручки всех полос в один ряд
        let parts = [
            Part::Hpf,
            Part::Band(0),
            Part::Band(1),
            Part::Band(2),
            Part::Band(3),
            Part::Lpf,
        ];
        for dial in [DIAL, DIAL_BIG] {
            let widths: Vec<f32> = parts
                .iter()
                .map(|p| part_width(*p, dial + CELL_LEAST, true))
                .collect();
            assert_eq!(wrap(&widths, all_bands(dial), GROUP_GAP), [6], "ручки {dial}");
        }
    }

    #[test]
    fn knobs_grow_with_the_room() {
        let size = |lines, cell, room| dial_size(lines, cell, room, 10.0, 0.0);
        // просторно — ручки крупные, и пояснению под ними остаётся место
        assert_eq!(size(2, 140.0, 300.0), 64.0);
        // место под ручку поуже — ручка по нему
        assert_eq!(size(2, 100.0, 300.0), 56.0);
        // тесно по высоте — мельче, до самой мелкой
        assert_eq!(size(2, 140.0, 190.0), 48.0);
        assert_eq!(size(2, 140.0, 150.0), DIAL_SMALL);
        assert_eq!(size(1, 80.0, 400.0), DIAL_SMALL);
        // впритык: под последним рядом промежутка нет
        assert_eq!(size(2, 140.0, 2.0 * knob::height(48.0) + 10.0), 48.0);
    }

    #[test]
    fn knobs_leave_room_for_what_is_under_them() {
        // те же ручки, а под ними ряды темпа дилея: ручки мельче на столько, чтобы и они поместились
        assert_eq!(dial_size(1, 140.0, 200.0, 10.0, 0.0), 64.0);
        assert_eq!(dial_size(1, 140.0, 200.0, 10.0, 64.0), 48.0);
        let snug = knob::height(48.0) + 10.0 + 64.0;
        assert_eq!(dial_size(1, 140.0, snug, 10.0, 64.0), 48.0);
        assert_eq!(dial_size(1, 140.0, snug - 1.0, 10.0, 64.0), DIAL_SMALL);
    }

    #[test]
    fn labels_in_units() {
        assert_eq!(hz(80.0), "80 Гц");
        assert_eq!(hz(1250.0), "1.25 кГц");
        assert_eq!(hz(12_500.0), "12.5 кГц");
        assert_eq!(ms(3.46), "3.5 мс");
        assert_eq!(ms(120.4), "120 мс");
        assert_eq!(ms(1250.0), "1.25 с");
        assert_eq!(ratio(None), "∞:1");
        assert_eq!(ratio(Some(2.5)), "2.50:1");
        assert_eq!(ratio(Some(4.0)), "4.0:1");
        assert_eq!(pan_text(0.0), "центр");
        assert_eq!(pan_text(-50.0), "L 50");
        assert_eq!(pan_text(30.0), "R 30");
        assert_eq!(flags(80.0, true, false, true, false), ["HPF", "EQ", "GATE"]);
        assert_eq!(flags(0.0, false, true, false, true), ["DS", "COMP"]);
        assert!(flags(0.0, false, false, false, false).is_empty());
    }
}
