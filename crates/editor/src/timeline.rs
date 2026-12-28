//! Лента: линейка времени, дорожки с элементами и волной, курсор и прокрутка. Запись на дорожку —
//! в `record`, галочки дорожек — в `ticks`, высота дорожек — в `height`, поле, которое двигают
//! зажатым колёсиком, — в `hand`, а двумя пальцами на трекпаде — в `swipe`, участок, который слушают
//! из чата, — в `listened`.

mod hand;
mod height;
mod listened;
mod record;
mod swipe;
mod ticks;

pub(crate) use height::Room;
pub use height::ENVELOPE_HEIGHT;
pub use listened::Listened;
pub(crate) use record::{arm_button, delay_item, input_choices, input_field};
pub(crate) use ticks::{panel_fill, pick_track};

use crate::anchor;
use crate::drag::{length_text, Grip, Held};
use crate::editor::{db_text, Editor, Heights};
use crate::media::{Spectrum, Wave};
use crate::meters::{self, peak_number, PeakOf};
use crate::mixer;
use crate::theme;
use crate::track_delay::DelayField;
use crate::view::{tick_label, ticks, TimeView};
use egui::containers::menu::SubMenuButton;
use egui::scroll_area::ScrollSource;
use egui::text::{LayoutJob, TextWrapping};
use egui::{
    pos2, vec2, Align, Align2, Button, Color32, CornerRadius, CursorIcon, DragValue, Event, FontId,
    InputState, Key, LayerId, Layout, Mesh, Modifiers, Order, Painter, PointerButton, Popup,
    PopupCloseBehavior, Pos2, Rangef, Rect, Response, RichText, Role, ScrollArea, Sense, SetOpenCommand,
    Shape, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo,
};
use egui::{ColorImage, Galley, TextureHandle, TextureId, TextureOptions};
use height::{ItemPlace, Strips};
use mixpilot_editor_audio::peaks::BASE;
use mixpilot_editor_audio::spectrogram::{byte_db, ROWS};
use mixpilot_editor_audio::{db_to_gain, MinMax, Peaks, Spectrogram, WavFile};
use mixpilot_editor_core::effect::hertz_text;
use mixpilot_editor_core::{
    envelope_db, format_clock, Action, ChainOf, Channels, Effect, EnvPoint, FadeShape, Item, ItemGain,
    ItemId, Marker, MarkerId, Master, Project, SourceId, Time, Track, TrackId, ENVELOPE_MAX_DB,
    ENVELOPE_MIN_DB,
};
use mixpilot_editor_lesson::ghost::{self, Ghost};
use mixpilot_editor_lesson::Anchor;
use mixpilot_ui::knob::wheel_steps;
use mixpilot_ui::os;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Подсказка у полосы прокрутки: чем ещё двигают ленту.
const MOVE_HINT: &str = if cfg!(target_os = "macos") {
    "Ещё ленту двигают двумя пальцами по трекпаду, зажатым колёсиком мыши или колесом с Shift"
} else {
    "Ещё ленту двигают зажатым колёсиком мыши или колесом с Shift"
};

/// Ширина панелей дорожек слева от ленты.
pub const HEADER_WIDTH: f32 = 260.0;
/// Полоска с номером дорожки у левого края её панели.
const NUMBER_STRIP: f32 = 22.0;
/// Где в этой полоске номер: на сколько его середина ниже верха. Над ним галочка (`ticks`), под ним
/// красная кнопка записи (`record`) и часы задержки (`track_delay`).
const NUMBER_DOWN: f32 = 37.0;
/// Полоса у правого края панели дорожки под её индикатор уровня.
const METER_STRIP: f32 = 16.0;
/// Строка кнопок в панели дорожки: имя и M, S, FX; громкость и панорама; огибающая.
const ROW: f32 = 22.0;
/// Высота линейки: сверху полоса маркеров, под ней время. Слева от линейки, над панелями
/// дорожек, на той же высоте стоит панель инструментов в две строки значков.
pub const RULER_HEIGHT: f32 = 62.0;
/// Высота полосы маркеров в линейке. У маркеров своя полоса, чтобы их флажки не закрывали
/// подписи времени.
const MARKER_BAND: f32 = 20.0;
/// Отступ шкалы огибающей от краёв её полосы: крайние точки видны целиком.
const ENVELOPE_PAD: f32 = 8.0;
/// Точку огибающей берёт указатель, который ближе стольких точек экрана; так же близко к линии
/// новая точка встаёт прямо на линию.
const POINT_PX: f32 = 6.0;
/// Строка под дорожками: полоса прокрутки и справа от неё кнопки масштаба.
const SCROLLBAR_HEIGHT: f32 = 20.0;
/// Место под кнопки масштаба справа от полосы прокрутки.
const ZOOM_WIDTH: f32 = 76.0;
/// Строка мастера над дорожками.
pub const MASTER_HEIGHT: f32 = 46.0;
/// Поле громкости числом в панели дорожки и в строке мастера.
const GAIN_FIELD: f32 = 62.0;
/// Ручка панорамы.
const KNOB: f32 = 22.0;
/// Полоса имени вдоль верхнего края элемента.
const TITLE_HEIGHT: f32 = 17.0;
/// Уже этого элемент на низкой дорожке своего имени не показывает: плашка закрыла бы волну.
const LOW_TITLE_FROM: f32 = 48.0;
/// Мельче этого числа кадров на столбец экрана волна рисуется по самим сэмплам записи, а не
/// по заранее посчитанным ячейкам: иначе были бы видны ступеньки.
const SAMPLES_BELOW: f64 = 64.0;
/// Громкость дорожки в заголовке: от тишины до +24 дБ.
pub(crate) const GAIN_RANGE: std::ops::RangeInclusive<f32> = -60.0..=24.0;
/// Ширина полосы у края элемента, за которую его подрезают.
const EDGE_PX: f32 = 6.0;
/// На каком расстоянии от ручки фейда указатель её берёт.
const HANDLE_PX: f32 = 7.0;
/// Ручка фейда не подходит к краю элемента ближе этого: её видно целиком, даже когда фейда нет.
const HANDLE_INSET: f32 = 7.0;
/// Правая кнопка открывает меню фейда не только на самом фейде, но и на таком расстоянии от его
/// края элемента: короткий фейд на мелком масштабе уже одной точки, и в него не попасть.
const FADE_MENU_PX: f32 = 14.0;
/// На сколько децибел меняет громкость элемента один щелчок колеса с Alt.
const WHEEL_GAIN_STEP: f32 = 1.0;
/// Сколько секунд колесо с Alt должно постоять, чтобы громкость элемента записалась.
const WHEEL_GAIN_PAUSE: f64 = 0.8;
/// Насколько указатель должен уйти от места нажатия, чтобы щелчок стал протяжкой.
const DRAG_START_PX: f32 = 6.0;
/// На каком расстоянии от края выделения времени линейка берёт этот край, а не начинает новое.
const SPAN_EDGE_PX: f32 = 5.0;
/// Ширина поля, в котором набирают имя маркера.
const NAME_FIELD_WIDTH: f32 = 170.0;
/// Сколько знаков в имени маркера можно набрать.
const NAME_LIMIT: usize = 40;
/// Сколько знаков имени помещается на флажке: имя длиннее обрезается многоточием.
const FLAG_CHARS: usize = 24;
/// Штрих и промежуток пунктира, которым на ленте нарисовано решение преподавателя.
const GHOST_DASH: f32 = 6.0;
const GHOST_GAP: f32 = 4.0;

/// Кусок записи в памяти: по нему рисуется волна на крупном масштабе.
struct SampleWindow {
    from: u64,
    to: u64,
    channels: usize,
    data: Vec<f32>,
}

impl SampleWindow {
    /// Наименьший и наибольший сэмпл канала на кадрах от `from` до `to`.
    fn range(&self, channel: usize, from: u64, to: u64) -> MinMax {
        let mut result = MinMax::EMPTY;
        let from = from.max(self.from);
        let to = to.min(self.to);
        for frame in from..to {
            result.add(self.data[(frame - self.from) as usize * self.channels + channel]);
        }
        result
    }

    fn sample(&self, channel: usize, frame: u64) -> Option<f32> {
        (self.from..self.to)
            .contains(&frame)
            .then(|| self.data[(frame - self.from) as usize * self.channels + channel])
    }
}

/// Состояние ленты между кадрами.
#[derive(Default)]
pub struct Timeline {
    samples: HashMap<SourceId, SampleWindow>,
    bytes: Vec<u8>,
    /// Тянут ползунок прокрутки: на каком расстоянии от его левого края его взяли.
    scroll_grab: Option<f32>,
    /// Поле двигают зажатым колёсиком.
    hand: Option<hand::Hand>,
    /// Зажатое колёсико ещё и повернулось: этот поворот масштаба не меняет.
    stray_wheel: bool,
    /// Поле ведут двумя пальцами на трекпаде.
    swipe: swipe::Swipe,
    /// В этом кадре колесо мыши или пальцы на трекпаде листают дорожки.
    leafing: bool,
    /// Как пролистаны дорожки.
    scrolled: hand::Scrolled,
    /// Чей Ctrl под колесом: человека или драйвера сенсорной панели.
    ctrl_wheel: height::CtrlWheel,
    /// Тянут нижний край панели дорожки: у неё меняется высота.
    edge: Option<height::EdgeDrag>,
    /// Тянут ползунок высоты дорожек: на каком расстоянии от середины его ручки её взяли.
    height_grab: Option<f32>,
    /// Высоты дорожек на прошлом кадре и когда они менялись в последний раз, секунды часов окна.
    heights_seen: Option<(Heights, f64)>,
    /// Высоту дорожек сейчас меняют: картинки спектрограмм растягиваются под неё, а не снимаются
    /// заново на каждом кадре.
    stretching: bool,
    /// Тянут громкость дорожки: значение, которое запишется с концом жеста.
    gain_drag: Option<(TrackId, f32)>,
    /// Тянут громкость мастера: значение, которое запишется с концом жеста.
    master_drag: Option<f32>,
    /// Тянут панораму дорожки: значение в процентах, которое запишется с концом жеста.
    pan_drag: Option<(TrackId, f32)>,
    /// Тянут ползунок громкости дорожки или мастера.
    slider: Option<SliderDrag>,
    /// Крутят ручку панорамы дорожки.
    knob: Option<KnobDrag>,
    /// Задержка дорожки, которую меняют в окошке у часов.
    delay: DelayField,
    /// Окошко задержки этой дорожки просят открыть из меню.
    delay_asked: Option<TrackId>,
    /// Меню, открытое правой кнопкой на ленте дорожки: над чем оно открыто.
    menu: Option<(TrackId, MenuOn)>,
    /// В меню элемента меняют его громкость: значение, которое запишется, когда число отпустят.
    item_gain: Option<(ItemId, f32)>,
    /// Меню элемента в этом кадре нарисовано.
    menu_shown: bool,
    /// Окошко задержки дорожки в этом кадре нарисовано.
    delay_shown: bool,
    /// Правую кнопку нажали в другом месте ленты этой дорожки, пока меню было открыто: в
    /// следующем кадре оно откроется там.
    menu_reopen: Option<TrackId>,
    /// В прошлом кадре звучащее место было видно: тогда лента перелистывается вслед за ним.
    playhead_was_visible: bool,
    /// На элемент или флажок маркера нажали. Жест начнётся, когда указатель сдвинется.
    grab: Option<Grab>,
    /// Имя маркера набирают прямо на линейке, имя элемента — на его полосе имени.
    naming: Option<Naming>,
    /// Решение преподавателя, как оно нарисовано в этом кадре поверх ленты ученика.
    ghost: Option<Ghost>,
    /// По линейке нажали: протяжка выделяет время.
    span: Option<Span>,
    /// В прошлом кадре было открыто меню, набирали текст или что-то тянули: Escape заканчивает это, а
    /// не снимает выделение.
    escape_was_taken: bool,
    /// Точку огибающей взяли мышью.
    point_drag: Option<PointDrag>,
    /// Меню полосы огибающей: на какой дорожке его открыли и над какой точкой.
    envelope_menu: Option<(TrackId, Option<usize>)>,
    /// Где по высоте стоят ряды дорожек: по ним перенос элемента узнаёт дорожку под указателем.
    rows: Vec<Row>,
    /// Громкость элемента крутят колесом с Alt.
    wheel_gain: Option<WheelGain>,
    /// Картинки спектрограмм записей: снимаются, когда спектрограмму впервые показали.
    spectra: HashMap<String, SpectrumTiles>,
    /// В проекте нет дорожек: место ленты под мастером, где окно рисует приглашение перетащить
    /// запись. Ставится заново на каждом кадре.
    empty: Option<Rect>,
    /// Участок, который сейчас слушают из чата.
    listened: Option<Listened>,
}

/// Ряд дорожки на экране.
#[derive(Clone, Copy)]
struct Row {
    /// Лента дорожки.
    lane: Rangef,
    /// Где кончаются и полосы под ней: вход и огибающая.
    bottom: f32,
}

/// Громкость элементов, которую крутят колесом с Alt: элемента под указателем, а если он
/// выделен, то всех выделенных. Её слышно сразу, а записывается она одним шагом, когда Alt
/// отпустят или колесо постоит.
struct WheelGain {
    /// Элементы и их громкость до того, как колесо тронули.
    items: Vec<(ItemId, f32)>,
    /// На сколько децибел колесо повернуло громкость, точно: трекпад крутит её мелкими долями.
    turned: f32,
    /// Когда колесо повернули в последний раз, секунды часов окна.
    last: f64,
}

impl WheelGain {
    /// На сколько громкость меняется: до десятой децибела.
    fn by(&self) -> f32 {
        (self.turned * 10.0).round() / 10.0
    }

    /// Громкость элемента, которая была `from`, после поворота.
    fn gain(&self, from: f32) -> f32 {
        (from + self.by()).clamp(*GAIN_RANGE.start(), *GAIN_RANGE.end())
    }

    /// Действие, которое запишет поворот: у одного элемента — его громкость, у нескольких —
    /// громкость всех одним шагом.
    fn action(&self) -> Action {
        match self.items[..] {
            [(item, from)] => Action::SetItemGain {
                item,
                gain_db: self.gain(from),
            },
            _ => Action::SetItemGains {
                gains: self
                    .items
                    .iter()
                    .map(|&(item, from)| ItemGain {
                        item,
                        gain_db: self.gain(from),
                    })
                    .collect(),
            },
        }
    }

    /// Подпись у указателя.
    fn readout(&self) -> String {
        let by = format!("{:.1}", self.by().abs()).replace('.', ",");
        match self.items[..] {
            [(_, from)] => format!("Громкость элемента: {} дБ", db_text(self.gain(from))),
            _ if self.by() > 0.0 => format!("Выделенные элементы громче на {by} дБ"),
            _ if self.by() < 0.0 => format!("Выделенные элементы тише на {by} дБ"),
            _ => "Громкость выделенных элементов прежняя".into(),
        }
    }
}

/// Точка огибающей, которую тянут.
struct PointDrag {
    track: TrackId,
    index: usize,
    /// Точка до жеста.
    from: EnvPoint,
    /// Точка экрана, где нажали.
    origin: Pos2,
    /// Где указатель видели в последний раз.
    last: Pos2,
    /// Где полоса огибающей стояла на экране, когда её рисовали в последний раз: по её высоте
    /// считается громкость под указателем.
    lane: Rect,
    /// Указатель ушёл от места нажатия: это перенос, а не щелчок.
    moved: bool,
    /// Жест бросили клавишей Escape: до отпускания кнопки ничего не происходит.
    cancelled: bool,
}

/// Выделение времени, которое тянут по линейке.
struct Span {
    /// Край, который стоит на месте: где нажали, а если взяли за край выделения, то другой край.
    anchor: Time,
    /// Точка экрана, где нажали.
    origin: Pos2,
    /// Указатель ушёл от места нажатия: это выделение, а не щелчок. За край тянут сразу.
    dragging: bool,
    /// Курсор стоит на месте: взяли за край готового выделения или нажали с Shift, и выделение
    /// идёт от курсора.
    keeps_cursor: bool,
    /// Место, к которому прилип край, который тянут.
    snapped: Option<Time>,
    /// Выделение до нажатия: Escape возвращает его.
    before: Option<(Time, Time)>,
    /// Жест бросили клавишей Escape: до отпускания кнопки ничего не происходит.
    cancelled: bool,
}

/// Нажатие на элемент или на флажок маркера, которое может стать жестом.
struct Grab {
    what: Grabbed,
    /// Момент под указателем при нажатии.
    at: Time,
    /// Точка экрана, где нажали.
    origin: Pos2,
    /// Где указатель видели в последний раз.
    last: Pos2,
    /// Где полоса, на которой нажали (лента дорожки или линейка), стояла на экране, когда её
    /// рисовали в последний раз: от её левого края считается время под указателем.
    lane: Rect,
    state: GrabState,
}

/// На что нажали.
#[derive(Clone, Copy)]
enum Grabbed {
    Item {
        /// Лента, на которой нажали: она ведёт жест, куда бы ни ушёл указатель.
        track: TrackId,
        item: ItemId,
        grip: Grip,
        /// Элемент был выделен вместе с другими: щелчок без протяжки оставит выделенным его одного.
        collapse: bool,
    },
    Marker(MarkerId),
}

/// Чему набирают имя.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Named {
    /// Маркеру или региону: поле стоит на линейке.
    Marker(MarkerId),
    /// Элементу: поле стоит на полосе его имени.
    Item(ItemId),
    /// Дорожке: поле стоит на месте её имени в панели дорожки.
    Track(TrackId),
}

/// Имя, которое сейчас набирают.
struct Naming {
    what: Named,
    text: String,
    /// Поле только что появилось: ему ещё нужно отдать клавиатуру.
    fresh: bool,
    /// Клавиши, которыми поле открыли (Shift+M) и которые с тех пор не отпускали.
    opened_with: HashSet<Key>,
}

/// Убрать из событий кадра повторы зажатых клавиш `held` вместе с буквами, которые они прислали
/// (буква приходит сразу за своей клавишей). Так клавиша, которой открыли поле имени и которую
/// держат чуть дольше обычного, не пишет в него «ммм».
fn drop_repeats(events: &mut Vec<egui::Event>, held: &HashSet<Key>) {
    let mut after_repeat = false;
    events.retain(|event| {
        let repeat = matches!(
            event,
            egui::Event::Key { key, pressed: true, repeat: true, .. } if held.contains(key)
        );
        let letter = after_repeat && matches!(event, egui::Event::Text(_));
        after_repeat = repeat;
        !(repeat || letter)
    });
}

/// Что попросили сделать с маркером или регионом на линейке.
enum Wish {
    Name(MarkerId),
    Remove(MarkerId),
    /// Курсор в начало региона.
    Start(MarkerId),
    /// Курсор в конец региона.
    End(MarkerId),
    /// Выделить время региона.
    Select(MarkerId),
    /// Выделить время от курсора до маркера (Shift+щелчок).
    SelectTo(MarkerId),
}

/// Имя маркера, как оно помещается на флажке: длинное обрезано многоточием.
fn short_name(name: &str) -> String {
    if name.chars().count() > FLAG_CHARS {
        let short: String = name.chars().take(FLAG_CHARS - 1).collect();
        format!("{short}…")
    } else {
        name.to_string()
    }
}

/// Что написано на флажке маркера: его имя, а у маркера без имени — номер по порядку на ленте.
fn flag_text(marker: &Marker, number: usize) -> String {
    if marker.name.is_empty() {
        format!("{}", number + 1)
    } else {
        short_name(&marker.name)
    }
}

/// Флажок региона правее флажков маркеров, на которые он лёг бы: `taken` — они, слева направо.
fn clear_of(mut flag: Rect, taken: &[Rect]) -> Rect {
    for other in taken {
        if other.left() < flag.right() && other.right() > flag.left() {
            flag = flag.translate(vec2(other.right() + 1.0 - flag.left(), 0.0));
        }
    }
    flag
}

/// Над чем открыто меню правой кнопки.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuOn {
    /// Над элементом: громкость, заглушение, разрез, удаление.
    Item(ItemId),
    /// Над фейдом в начале элемента: его форма.
    FadeIn(ItemId),
    /// Над фейдом в конце элемента.
    FadeOut(ItemId),
}

impl MenuOn {
    fn item(self) -> ItemId {
        match self {
            MenuOn::Item(item) | MenuOn::FadeIn(item) | MenuOn::FadeOut(item) => item,
        }
    }
}

/// Режимы каналов в меню элемента с английскими названиями для подсказки.
const CHANNEL_MODES: [(Channels, &str); 5] = [
    (Channels::Stereo, "Normal"),
    (Channels::Reverse, "Reverse stereo"),
    (Channels::Mono, "Mono (downmix)"),
    (Channels::MonoLeft, "Mono (left)"),
    (Channels::MonoRight, "Mono (right)"),
];

/// Что рисует одна полоса волны элемента: канал записи или оба канала вместе.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lane {
    Channel(usize),
    Both,
}

impl Lane {
    /// Размах на полосе по размаху каналов (`of` даёт размах канала). Сумма двух каналов
    /// вполовину не выходит за половину их размахов вместе: так она и рисуется. Пустой размах
    /// канала (бесконечности) оставляет пустой и сумму.
    fn range(self, of: impl Fn(usize) -> MinMax) -> MinMax {
        match self {
            Lane::Channel(channel) => of(channel),
            Lane::Both => {
                let (left, right) = (of(0), of(1));
                MinMax {
                    min: (left.min + right.min) * 0.5,
                    max: (left.max + right.max) * 0.5,
                }
            }
        }
    }

    /// Значение на полосе в кадре `frame`.
    fn sample(self, window: &SampleWindow, frame: u64) -> Option<f32> {
        let last = window.channels - 1;
        match self {
            Lane::Channel(channel) => window.sample(channel.min(last), frame),
            Lane::Both => Some((window.sample(0, frame)? + window.sample(last.min(1), frame)?) * 0.5),
        }
    }
}

/// Подпись на элементе: имя, а рядом режим каналов и громкость, если их меняли.
fn item_caption(item: &Item) -> String {
    let mode = (!item.channels.is_stereo()).then(|| item.channels.short().to_string());
    let gain = (item.gain_db != 0.0).then(|| format!("{} дБ", db_text(item.gain_db)));
    [
        Some(item.name.clone()).filter(|name| !name.is_empty()),
        mode,
        gain,
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("  ")
}

/// Полосы волны элемента: у стерео записи их две, а режим каналов показывает то, что звучит.
fn wave_lanes(source_channels: u16, mode: Channels) -> &'static [Lane] {
    if source_channels < 2 {
        return &[Lane::Channel(0)];
    }
    match mode {
        Channels::Stereo => &[Lane::Channel(0), Lane::Channel(1)],
        Channels::Reverse => &[Lane::Channel(1), Lane::Channel(0)],
        Channels::Mono => &[Lane::Both],
        Channels::MonoLeft => &[Lane::Channel(0)],
        Channels::MonoRight => &[Lane::Channel(1)],
    }
}

/// Высота на полосе огибающей для громкости `db`: сверху +12 дБ, снизу −24 дБ.
fn envelope_y(rect: Rect, db: f32) -> f32 {
    let (top, bottom) = (rect.top() + ENVELOPE_PAD, rect.bottom() - ENVELOPE_PAD);
    let share =
        (ENVELOPE_MAX_DB - db.clamp(ENVELOPE_MIN_DB, ENVELOPE_MAX_DB)) / (ENVELOPE_MAX_DB - ENVELOPE_MIN_DB);
    top + share * (bottom - top)
}

/// Громкость на высоте `y` полосы огибающей, с шагом в десятую долю децибела.
fn envelope_db_at(rect: Rect, y: f32) -> f32 {
    let (top, bottom) = (rect.top() + ENVELOPE_PAD, rect.bottom() - ENVELOPE_PAD);
    let share = ((y - top) / (bottom - top)).clamp(0.0, 1.0);
    let db = ENVELOPE_MAX_DB - share * (ENVELOPE_MAX_DB - ENVELOPE_MIN_DB);
    (db * 10.0).round() / 10.0
}

/// Точка огибающей под указателем: ближайшая из тех, что ближе `POINT_PX`.
fn point_at(rect: Rect, view: &TimeView, points: &[EnvPoint], pos: Pos2) -> Option<usize> {
    points
        .iter()
        .enumerate()
        .map(|(index, point)| {
            let at = pos2(screen_x(rect, view, point.pos), envelope_y(rect, point.gain_db));
            (index, at.distance(pos))
        })
        .filter(|(_, distance)| *distance <= POINT_PX)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(index, _)| index)
}

/// Громкость новой точки, поставленной в точке экрана `pos`: у самой линии огибающей — та, что
/// на линии (точка встаёт на неё, форма не меняется), дальше — та, что на этой высоте.
fn new_point_db(rect: Rect, points: &[EnvPoint], at: Time, pos: Pos2) -> f32 {
    let on_line = envelope_db(points, at);
    if (envelope_y(rect, on_line) - pos.y).abs() <= POINT_PX {
        on_line
    } else {
        envelope_db_at(rect, pos.y)
    }
}

/// Ломаная огибающей на полосе: от левого края через точки, что видны, до правого края. Без
/// точек — прямая на 0 дБ.
fn envelope_line(rect: Rect, view: &TimeView, points: &[EnvPoint]) -> Vec<Pos2> {
    let (from, to) = (view.time_at(0.0), view.time_at(rect.width() as f64));
    let mut line = vec![pos2(rect.left(), envelope_y(rect, envelope_db(points, from)))];
    line.extend(
        points
            .iter()
            .filter(|point| point.pos > from && point.pos < to)
            .map(|point| pos2(screen_x(rect, view, point.pos), envelope_y(rect, point.gain_db))),
    );
    line.push(pos2(rect.right(), envelope_y(rect, envelope_db(points, to))));
    line
}

/// Точка огибающей словами: «−6,0 дБ на 0:01.250».
fn point_text(point: &EnvPoint) -> String {
    format!("{} дБ на {}", db_text(point.gain_db), format_clock(point.pos))
}

/// Подпись шкалы огибающей: «+12», «0 дБ», «−24».
fn scale_text(db: f32) -> String {
    let db = db.round() as i32;
    match db.signum() {
        1 => format!("+{db}"),
        -1 => format!("−{}", -db),
        _ => "0 дБ".into(),
    }
}

/// Формы фейда в том порядке, в каком они стоят в меню, и общепринятое английское название
/// каждой для подсказки.
const FADE_SHAPES: [(FadeShape, &str); 5] = [
    (FadeShape::Linear, "Linear"),
    (FadeShape::Smooth, "S-curve"),
    (FadeShape::Slow, "Slow start"),
    (FadeShape::Fast, "Fast start"),
    (FadeShape::EqualPower, "Equal power"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum GrabState {
    /// Кнопка нажата, указатель ещё на месте.
    Pressed,
    /// Элемент тянут.
    Dragging,
    /// Жест бросили клавишей Escape: до отпускания кнопки ничего не происходит.
    Cancelled,
}

/// Как подсветить элемент на ленте.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    None,
    /// Указатель над элементом: видно, за что он его возьмёт.
    Hover(Grip),
    /// Элемент тянут за это место.
    Held(Grip),
}

/// Сколько места под дорожками остаётся кнопке новой дорожки, даже когда дорожки заняли всё окно.
const NEW_TRACK_STRIP: f32 = 44.0;

/// Окно в этом кадре ушло на задний план: снимок экрана, Alt+Tab. Мышь у него забрали, и
/// отпущенной кнопки оно может уже не увидеть.
fn window_left(input: &InputState) -> bool {
    let left = |event: &Event| matches!(event, Event::WindowFocused(false));
    input.events.iter().any(left)
}

/// Панорама словами: «центр», «30% Л», «100% П». Значение в процентах: −100 — только левая
/// колонка, 100 — только правая.
pub(crate) fn pan_text(value: f64) -> String {
    let percent = value.abs().round();
    if percent == 0.0 {
        "центр".into()
    } else if value < 0.0 {
        format!("{percent}% Л")
    } else {
        format!("{percent}% П")
    }
}

/// Прочитать набранную панораму: «центр», «30 л», «30% П», «-30» (минус — влево).
pub(crate) fn parse_pan(text: &str) -> Option<f64> {
    let text = text.trim().to_lowercase().replace(',', ".").replace('−', "-");
    if text.is_empty() {
        return None;
    }
    if "центр".starts_with(text.as_str()) {
        return Some(0.0);
    }
    let (number, sign) = if let Some(rest) = text.strip_suffix(['л', 'l']) {
        (rest, -1.0)
    } else if let Some(rest) = text.strip_suffix(['п', 'r']) {
        (rest, 1.0)
    } else {
        (text.as_str(), 1.0)
    };
    let number: f64 = number.trim().trim_end_matches('%').trim().parse().ok()?;
    Some(sign * number)
}

/// Прочитать набранную громкость: «-3», «−3,5», «+2 дБ».
pub(crate) fn parse_db(text: &str) -> Option<f64> {
    text.replace(',', ".")
        .replace('−', "-")
        .trim_end_matches(|c: char| c.is_alphabetic() || c == ' ')
        .trim()
        .parse()
        .ok()
}

/// Место на экране для момента времени. Далёкие значения прижаты, чтобы не терять точность.
fn screen_x(rect: Rect, view: &TimeView, time: Time) -> f32 {
    rect.left() + view.x_of(time).clamp(-1.0e6, 1.0e6) as f32
}

/// Столбцов спектрограммы в одной картинке.
const SPECTRUM_TILE: usize = 2048;
/// Уровни спектрограммы на экране, дБ: тише нижнего — темнота, громче верхнего — самый яркий цвет.
const SPECTRUM_LOW_DB: f32 = -100.0;
const SPECTRUM_HIGH_DB: f32 = -20.0;

/// Картинки спектрограммы одной записи, слоями: в каждом следующем столбцы вчетверо длиннее.
struct SpectrumTiles {
    /// Спектрограмма, с которой картинки сняты.
    of: Arc<Spectrogram>,
    /// Картинки слоёв, которые уже понадобились: ключ — слой и сколько в его картинках строк. Запись,
    /// которая лежит на дорожках разной высоты, снята для каждой из них.
    levels: HashMap<(usize, usize), LevelTiles>,
}

/// Картинки одного слоя спектрограммы: у каждой — с какого столбца слоя, сколько столбцов, картинка.
type LevelTiles = Vec<(usize, usize, TextureHandle)>;

/// Сколько секунд высоты дорожек должны постоять, чтобы картинки спектрограммы сняли под них заново:
/// пока их меняют, прежние растягиваются.
const HEIGHTS_REST: f64 = 0.15;

/// Сколько строк в картинке спектрограммы на такой ленте: по строке на точку экрана.
fn spectrum_rows(lane: Rangef, pixels_per_point: f32) -> usize {
    let rows = ItemPlace::on(lane).wave.span() * pixels_per_point;
    // место на экране — разность дробных чисел: у дорожек одной высоты строк всё равно поровну
    ((rows - 0.01).ceil() as usize).clamp(1, ROWS)
}

/// Ручка панорамы: её крутят, ведя указатель вверх или вправо (звук уходит вправо) и вниз или
/// влево (влево), с Shift — медленнее. Пока крутят, панораму уже слышно, а в проект она
/// записывается, когда ручку отпустили; Escape во время протяжки возвращает прежнюю, двойной
/// щелчок ставит центр. `held` — ручка, которую сейчас крутят (своя у ленты и у микшера),
/// `shown` — панорама в процентах, которую показать, `name` — имя для экранного диктора и тестов.
/// Возвращает панораму, которую ручка даёт сейчас.
pub(crate) fn pan_knob(
    ui: &mut Ui,
    editor: &mut Editor,
    held: &mut Option<KnobDrag>,
    track: &Track,
    shown: f32,
    name: String,
) -> f32 {
    let (rect, response) = ui.allocate_exact_size(vec2(KNOB, KNOB), Sense::click_and_drag());
    let response = response.on_hover_text(
        "Ручка панорамы: ведите указатель вверх или вправо — звук уходит вправо, вниз или влево — \
         влево; с Shift — точнее. Двойной щелчок — центр",
    );
    let finish = |editor: &mut Editor, value: f32| {
        let recorded = editor.project().track(track.id).map(|t| t.pan * 100.0);
        if recorded.is_some_and(|pan| pan != value) {
            editor.apply(Action::SetTrackPan {
                track: track.id,
                pan: value / 100.0,
            });
        } else {
            editor.end_preview();
        }
    };
    if response.double_clicked() {
        *held = None;
        finish(editor, 0.0);
    } else if response.drag_started() {
        *held = Some(KnobDrag {
            track: track.id,
            pan: shown,
        });
    }
    if let Some(mut drag) = held.filter(|drag| drag.track == track.id) {
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            *held = None;
            editor.end_preview();
        } else if !response.dragged() {
            *held = None;
            finish(editor, drag.pan);
        } else {
            let fine = if ui.input(|i| i.modifiers.shift) {
                FINE
            } else {
                1.0
            };
            let delta = response.drag_delta();
            let pan = (drag.pan + (delta.x - delta.y) * fine)
                .clamp(-100.0, 100.0)
                .round();
            if pan != drag.pan {
                drag.pan = pan;
                editor.preview(&Action::SetTrackPan {
                    track: track.id,
                    pan: pan / 100.0,
                });
            }
            *held = Some(drag);
        }
    }
    let turning = held.filter(|drag| drag.track == track.id);
    let value = turning.map_or(shown, |drag| drag.pan);
    response.widget_info(|| WidgetInfo::slider(true, f64::from(value), name.clone()));
    let painter = ui.painter_at(rect.expand(1.0));
    let center = rect.center();
    let radius = KNOB / 2.0 - 1.5;
    painter.circle(
        center,
        radius,
        theme::knob(),
        Stroke::new(
            1.5,
            if turning.is_some() || response.hovered() {
                theme::text_dim()
            } else {
                theme::knob_edge()
            },
        ),
    );
    // указатель ручки: вверх — центр, до упора — на 135° в сторону
    let angle = (value / 100.0 * 135.0 - 90.0).to_radians();
    let tip = center + vec2(angle.cos(), angle.sin()) * (radius - 2.0);
    painter.line_segment([center, tip], Stroke::new(2.0, theme::text()));
    value
}

/// Надпись кнопки M, S или FX: полужирная, а на горящей кнопке цвета `lit` — белая на красной
/// и зелёной, тёмная на жёлтой.
pub(crate) fn toggle_text(text: &str, on: bool, lit: Color32) -> RichText {
    let color = match (on, lit == theme::ink()) {
        (true, true) => theme::ink(),
        (true, false) => Color32::WHITE,
        (false, _) => theme::text(),
    };
    RichText::new(text).font(theme::strong(11.5)).color(color)
}

/// Кнопка M дорожки: заглушить её или включить снова. `name` — имя кнопки для экранного диктора
/// и тестов, если одной буквы мало: в микшере у кнопки своё имя.
pub(crate) fn mute_button(
    ui: &mut Ui,
    editor: &mut Editor,
    track: &Track,
    size: egui::Vec2,
    name: Option<String>,
) -> Response {
    let mut mute = Button::new(toggle_text("M", track.mute, theme::text())).min_size(size);
    if track.mute {
        mute = mute.fill(theme::mute_on());
    }
    let hint = if track.mute {
        "Дорожка заглушена. Нажмите, чтобы включить"
    } else {
        "Заглушить дорожку"
    };
    let response = ui.add(mute).on_hover_text(hint);
    if let Some(name) = name {
        response.widget_info(|| WidgetInfo::selected(Role::Button, true, track.mute, name.clone()));
    }
    if response.clicked() {
        editor.set_track_mute(track.id, !track.mute);
    }
    response
}

/// Кнопка S дорожки: соло. `name` — как у кнопки M.
pub(crate) fn solo_button(
    ui: &mut Ui,
    editor: &mut Editor,
    track: &Track,
    size: egui::Vec2,
    name: Option<String>,
) -> Response {
    let mut solo = Button::new(toggle_text("S", track.solo, theme::ink())).min_size(size);
    if track.solo {
        solo = solo.fill(theme::solo_on());
    }
    let hint = if track.solo {
        "Соло включено: слышны только дорожки с соло"
    } else {
        "Соло: слушать только эту дорожку"
    };
    let response = ui.add(solo).on_hover_text(hint);
    if let Some(name) = name {
        response.widget_info(|| WidgetInfo::selected(Role::Button, true, track.solo, name.clone()));
    }
    if response.clicked() {
        editor.set_track_solo(track.id, !track.solo);
    }
    response
}

/// Кнопка FX дорожки: её окно эффектов. `name` — имя кнопки для экранного диктора и тестов.
pub(crate) fn effects_button(
    ui: &mut Ui,
    editor: &mut Editor,
    track: &Track,
    size: egui::Vec2,
    name: String,
) -> Response {
    let hint = "Эффекты дорожки (FX, клавиша F): эквалайзер, шумоподавление, гейт, компрессор, \
                де-эссер, лимитер, ревербератор";
    fx_button(ui, editor, track.id.into(), &track.fx, size, name, hint)
}

/// Кнопка FX мастера: окно эффектов всего звука проекта.
pub(crate) fn master_effects_button(
    ui: &mut Ui,
    editor: &mut Editor,
    master: &Master,
    size: egui::Vec2,
    name: String,
) -> Response {
    let hint = "Эффекты мастера (FX, Shift+F): обработка всего звука проекта сразу, она слышна и в \
                готовом файле";
    fx_button(ui, editor, ChainOf::Master, &master.fx, size, name, hint)
}

/// Кнопка FX цепочки `of`, в которой стоят эффекты `fx`. Она подсвечена, когда среди них есть
/// включённые.
fn fx_button(
    ui: &mut Ui,
    editor: &mut Editor,
    of: ChainOf,
    fx: &[Effect],
    size: egui::Vec2,
    name: String,
    hint: &str,
) -> Response {
    let open = editor.effects_of() == Some(of);
    let active = fx.iter().any(|effect| effect.enabled);
    let mut button = Button::new(toggle_text("FX", active && !open, theme::text())).min_size(size);
    if open {
        button = button.selected(true);
    } else if active {
        button = button.fill(theme::fx_on());
    }
    let chain: Vec<String> = fx
        .iter()
        .map(|effect| {
            if effect.enabled {
                effect.title().to_string()
            } else {
                format!("{} (в обходе)", effect.title())
            }
        })
        .collect();
    let summary = if chain.is_empty() {
        "эффектов нет".to_string()
    } else {
        chain.join(", ")
    };
    let response = ui.add(button).on_hover_text(format!("{hint}. Сейчас: {summary}"));
    response.widget_info(|| {
        let mut info = WidgetInfo::selected(Role::Button, true, open, name.clone());
        info.current_text_value = Some(summary.clone());
        info
    });
    if response.clicked() {
        editor.toggle_effects(of);
    }
    response
}

/// Цвет каждого уровня спектрограммы: от тёмного фона через фиолетовый и красный к светло-жёлтому.
fn spectrum_palette() -> [Color32; 256] {
    const STOPS: [(f32, [u8; 3]); 6] = [
        (0.0, [14, 16, 26]),
        (0.3, [52, 32, 98]),
        (0.5, [126, 42, 122]),
        (0.68, [206, 72, 70]),
        (0.84, [242, 152, 52]),
        (1.0, [255, 241, 176]),
    ];
    std::array::from_fn(|level| {
        let db = byte_db(level as u8);
        let t = ((db - SPECTRUM_LOW_DB) / (SPECTRUM_HIGH_DB - SPECTRUM_LOW_DB)).clamp(0.0, 1.0);
        let upper = STOPS
            .iter()
            .position(|(at, _)| *at >= t)
            .unwrap_or(STOPS.len() - 1)
            .max(1);
        let ((a, low), (b, high)) = (STOPS[upper - 1], STOPS[upper]);
        let k = (t - a) / (b - a);
        let mix = |i: usize| (f32::from(low[i]) + (f32::from(high[i]) - f32::from(low[i])) * k).round() as u8;
        Color32::from_rgb(mix(0), mix(1), mix(2))
    })
}

/// Слой спектрограммы: по `group` столбцов подряд сведены в один, в клетке — самое громкое.
fn spectrum_level(spectrum: &Spectrogram, group: usize) -> Vec<u8> {
    let mut out = vec![0u8; spectrum.columns().div_ceil(group) * ROWS];
    for column in 0..spectrum.columns() {
        let cell = &mut out[column / group * ROWS..][..ROWS];
        for (slot, level) in cell.iter_mut().zip(spectrum.column(column)) {
            *slot = (*slot).max(*level);
        }
    }
    out
}

/// Пунктир по горизонтали от `from` до `to`. Штрихи отсчитываются от `from`, а рисуются только
/// те, что попали в `seen`: на крупном масштабе линия бывает длиной в миллион точек.
fn dashes(painter: &Painter, y: f32, from: f32, to: f32, seen: Rangef, stroke: Stroke) {
    let period = GHOST_DASH + GHOST_GAP;
    let skipped = ((seen.min - from - GHOST_DASH) / period).floor().max(0.0);
    let mut start = from + skipped * period;
    let stop = to.min(seen.max);
    while start < stop {
        painter.hline(Rangef::new(start, (start + GHOST_DASH).min(to)), y, stroke);
        start += period;
    }
}

/// Пунктир по вертикали в точке `x`.
fn dashed_vline(painter: &Painter, x: f32, y: Rangef, stroke: Stroke) {
    painter.extend(Shape::dashed_line(
        &[pos2(x, y.min), pos2(x, y.max)],
        stroke,
        GHOST_DASH,
        GHOST_GAP,
    ));
}

/// Момент под точкой экрана. В отличие от `TimeView::time_at`, левее начала проекта время
/// отрицательное: жесту важно, на сколько указатель ушёл, а не где он остановился.
fn time_under(rect: Rect, view: &TimeView, pos: Pos2) -> Time {
    Time::from_secs_f64(view.secs_at((pos.x - rect.left()) as f64))
}

/// Где элемент на ленте, целиком: и то, что ушло за её края.
fn item_rect(view: &TimeView, item: &Item, lane: Rect) -> Rect {
    let x = screen_x(lane, view, item.pos)..=screen_x(lane, view, item.end());
    Rect::from_x_y_ranges(x, ItemPlace::on(lane.y_range()).frame)
}

/// Ручки фейдов элемента: в начале и в конце. Каждая стоит там, где её фейд кончается, у верхнего
/// края элемента; у элемента без фейда — в его верхнем углу.
fn fade_handles(view: &TimeView, item: &Item, lane: Rect) -> (Pos2, Pos2) {
    let rect = item_rect(view, item, lane);
    let y = (rect.top() + ItemPlace::on(lane.y_range()).fades) / 2.0;
    // у совсем узкого элемента обе ручки сходятся в его середине
    let inset = HANDLE_INSET.min(rect.width() / 2.0);
    let fade_in = screen_x(lane, view, item.pos + item.fade_in.len).max(rect.left() + inset);
    let fade_out = screen_x(lane, view, item.end() - item.fade_out.len).min(rect.right() - inset);
    (pos2(fade_in, y), pos2(fade_out, y))
}

/// За что указатель возьмёт элемент, если нажать в точке `pos`: за ручку фейда (у верхнего края, где
/// стоит имя), за край или за середину.
fn grip_at(view: &TimeView, item: &Item, lane: Rect, pos: Pos2) -> Option<Grip> {
    let rect = item_rect(view, item, lane);
    if !rect.contains(pos) {
        return None;
    }
    // у узкого элемента полосы уже, чтобы осталось место и середине
    let third = rect.width() / 3.0;
    if pos.y <= ItemPlace::on(lane.y_range()).fades {
        let (fade_in, fade_out) = fade_handles(view, item, lane);
        let (to_in, to_out) = ((pos.x - fade_in.x).abs(), (pos.x - fade_out.x).abs());
        let reach = HANDLE_PX.min(third);
        if to_in <= reach && to_in <= to_out {
            return Some(Grip::FadeIn);
        }
        if to_out <= reach {
            return Some(Grip::FadeOut);
        }
    }
    let edge = EDGE_PX.min(third);
    Some(if pos.x <= rect.left() + edge {
        Grip::Start
    } else if pos.x >= rect.right() - edge {
        Grip::End
    } else {
        Grip::Body
    })
}

/// Кнопку мыши нажали над этим местом экрана. Быстрый щелчок (касание сенсорной панели)
/// приходит нажатием и отпусканием в одном кадре: кнопка в нём уже не нажата, но щелчок засчитан.
/// Пока поле двигают зажатым колёсиком, левая кнопка не нажимает ничего.
fn pressed_on(response: &Response, ui: &Ui) -> bool {
    !hand::is_holding(ui)
        && ui.input(|i| i.pointer.primary_pressed())
        && (response.is_pointer_button_down_on() || response.clicked())
}

/// Над чем откроется меню, если нажать правую кнопку в точке `pos`: над фейдом элемента (там,
/// где волна затемнена, но не уже `FADE_MENU_PX` от края) или над самим элементом.
fn menu_at(view: &TimeView, item: &Item, lane: Rect, pos: Pos2) -> Option<MenuOn> {
    let rect = item_rect(view, item, lane);
    if !rect.contains(pos) {
        return None;
    }
    let zone = |len: Time| {
        if len.is_zero() {
            0.0
        } else {
            ((len.as_secs_f64() * view.px_per_sec) as f32).max(FADE_MENU_PX)
        }
    };
    let (from_start, from_end) = (pos.x - rect.left(), rect.right() - pos.x);
    let on_in = from_start < zone(item.fade_in.len);
    let on_out = from_end < zone(item.fade_out.len);
    Some(match (on_in, on_out) {
        // фейды сошлись под указателем: берётся тот, чей край ближе
        (true, true) if from_start <= from_end => MenuOn::FadeIn(item.id),
        (true, false) => MenuOn::FadeIn(item.id),
        (_, true) => MenuOn::FadeOut(item.id),
        (false, false) => MenuOn::Item(item.id),
    })
}

/// Нажатие или протяжка по линейке либо ленте: куда поставить курсор.
fn press_or_scrub(response: &Response, ui: &Ui, playing: bool) -> Option<Pos2> {
    let moved = ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO);
    let press = pressed_on(response, ui);
    // во время звука курсор за мышью не тащим: каждый шаг был бы перескоком звука
    let scrub = !playing && moved && response.dragged_by(PointerButton::Primary);
    if press || scrub {
        response.interact_pointer_pos()
    } else {
        None
    }
}

/// Линия кривой фейда: светлая на тёмной теме, тёмная на светлой.
fn fade_line() -> Stroke {
    let color = if theme::is_light() {
        Color32::from_rgba_premultiplied(75, 76, 74, 204)
    } else {
        Color32::from_rgba_premultiplied(184, 190, 194, 204)
    };
    Stroke { width: 1.25, color }
}

/// Точки кривой фейда от `from` до `to` на ленте `lane`, в полосе `band` по высоте: внизу
/// полосы тишина, вверху полная громкость. `None`, если фейд уже точки или не виден.
fn fade_curve(
    view: &TimeView,
    lane: Rect,
    band: Rangef,
    from: Time,
    to: Time,
    rising: bool,
    shape: FadeShape,
) -> Option<Vec<Pos2>> {
    let (xa, xb) = (screen_x(lane, view, from), screen_x(lane, view, to));
    if xb - xa < 1.5 || xb < lane.left() || xa > lane.right() {
        return None;
    }
    let steps = (((xb - xa) / 4.0) as usize).clamp(2, 64);
    Some(
        (0..=steps)
            .map(|k| {
                let u = k as f32 / steps as f32;
                let gain = shape.gain(if rising { u as f64 } else { 1.0 - u as f64 }) as f32;
                pos2(xa + (xb - xa) * u, band.max - gain * band.span())
            })
            .collect(),
    )
}

/// Край выделения времени под точкой `x` линейки `rect`, если до него не дальше `SPAN_EDGE_PX`.
/// Возвращает другой край: он при протяжке стоит на месте.
fn edge_under(editor: &Editor, rect: Rect, x: f32) -> Option<Time> {
    let (from, to) = editor.time_selection()?;
    let distance = |time: Time| (screen_x(rect, &editor.view, time) - x).abs();
    let (to_from, to_to) = (distance(from), distance(to));
    if to_to <= SPAN_EDGE_PX && to_to <= to_from {
        Some(from)
    } else if to_from <= SPAN_EDGE_PX {
        Some(to)
    } else {
        None
    }
}

/// Где что лежит на ленте.
#[derive(Clone, Copy, Debug)]
pub struct Places {
    /// Угол над панелями дорожек, слева от линейки: там панель инструментов.
    pub corner: Rect,
    pub ruler: Rect,
    /// Строка мастера над дорожками.
    pub master: Rect,
    /// Дорожки.
    pub body: Rect,
    /// Полоса прокрутки ленты под дорожками.
    pub bar: Rect,
    /// Место под панелями дорожек слева от полосы прокрутки.
    pub bar_corner: Rect,
    /// Кнопки масштаба справа от полосы прокрутки.
    pub zoom: Rect,
}

/// Разложить ленту на месте `full`: сверху линейка и слева от неё угол с панелью инструментов,
/// под ними строка мастера, потом дорожки, внизу полоса прокрутки с кнопками масштаба.
pub fn places(full: Rect) -> Places {
    let ruler = Rect::from_min_max(
        pos2(full.left() + HEADER_WIDTH, full.top()),
        pos2(full.right(), full.top() + RULER_HEIGHT),
    );
    let corner = Rect::from_min_max(full.min, pos2(ruler.left(), ruler.bottom()));
    let bottom = full.bottom() - SCROLLBAR_HEIGHT;
    let zoom = Rect::from_min_max(
        pos2((full.right() - ZOOM_WIDTH).max(ruler.left()), bottom),
        full.max,
    );
    let bar = Rect::from_min_max(pos2(ruler.left(), bottom), pos2(zoom.left(), full.bottom()));
    let bar_corner = Rect::from_min_max(pos2(full.left(), bottom), pos2(bar.left(), full.bottom()));
    let master = Rect::from_min_max(
        pos2(full.left(), ruler.bottom()),
        pos2(full.right(), ruler.bottom() + MASTER_HEIGHT),
    );
    let body = Rect::from_min_max(pos2(full.left(), master.bottom()), pos2(full.right(), bottom));
    Places {
        corner,
        ruler,
        master,
        body,
        bar,
        bar_corner,
        zoom,
    }
}

/// Чья громкость на ползунке: дорожки или мастера.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GainOf {
    Track(TrackId),
    Master,
}

impl GainOf {
    fn action(self, gain_db: f32) -> Action {
        match self {
            GainOf::Track(track) => Action::SetTrackGain { track, gain_db },
            GainOf::Master => Action::SetMasterGain { gain_db },
        }
    }

    /// Громкость, записанная в проекте. `None` — дорожки больше нет.
    fn recorded(self, project: &Project) -> Option<f32> {
        match self {
            GainOf::Track(track) => project.track(track).map(|t| t.gain_db),
            GainOf::Master => Some(project.master.gain_db),
        }
    }

    /// Записать громкость `value`, если она не та, что уже записана; иначе на экране и в звуке
    /// снова записанная.
    fn finish(self, editor: &mut Editor, value: f32) {
        if self
            .recorded(editor.project())
            .is_some_and(|recorded| recorded != value)
        {
            // звук уже идёт с новой громкостью: возвращать прежнюю перед записью незачем
            editor.apply(self.action(value));
        } else {
            editor.end_preview();
        }
    }
}

/// Ползунок громкости, который сейчас тянут.
#[derive(Clone, Copy, Debug)]
struct SliderDrag {
    of: GainOf,
    /// Где ручка на ходе ползунка: 0 — левый край, 1 — правый. Указатель сдвигает её на столько
    /// же, на сколько сдвинулся сам: громкость не прыгает от нажатия.
    share: f32,
    /// Громкость, которую ползунок даёт; её уже слышно.
    db: f32,
}

/// Ручка панорамы, которую сейчас крутят.
#[derive(Clone, Copy, Debug)]
pub(crate) struct KnobDrag {
    pub(crate) track: TrackId,
    /// Панорама в процентах: −100 — влево до упора, 100 — вправо; её уже слышно.
    pan: f32,
}

/// С Shift ползунок и ручка идут за указателем во столько раз медленнее: так ставят точнее.
const FINE: f32 = 0.2;

/// Имя, урезанное многоточием до ширины `width`.
fn truncated(painter: &Painter, text: &str, font: FontId, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = TextWrapping::truncate_at_width(width);
    painter.layout_job(job)
}

impl Timeline {
    /// Нарисовать ленту на всё свободное место. `solution` — проект с решением преподавателя,
    /// когда урок его показывает: оно рисуется пунктиром поверх ленты ученика.
    /// Пустой проект без дорожек: где на последнем кадре было свободное место ленты. Окно
    /// рисует там приглашение импортировать запись или открыть проект.
    pub fn empty_place(&self) -> Option<Rect> {
        self.empty
    }

    pub fn show(&mut self, ui: &mut Ui, editor: &mut Editor, solution: Option<&Project>) {
        self.empty = None;
        let full = ui.available_rect_before_wrap();
        ui.allocate_rect(full, Sense::hover());
        let places = places(full);
        let Places {
            corner,
            ruler,
            master,
            body,
            bar,
            bar_corner,
            ..
        } = places;

        editor.lane_width = ruler.width().max(1.0) as f64;
        // места ленты для подсказок урока
        let ctx = ui.ctx().clone();
        anchor::mark(&ctx, Anchor::Ruler, ruler);
        anchor::mark(&ctx, Anchor::Master, master);
        anchor::mark(&ctx, Anchor::Tracks, body);
        anchor::mark(&ctx, Anchor::Scrollbar, bar);
        // дорожку, громкость или панораму которой тянут или набирают, удалили посреди жеста
        // (например, отменой): число бросается, иначе оно записалось бы, когда дорожка вернётся
        let project = editor.project();
        let gone = |held: Option<(TrackId, f32)>| held.is_some_and(|(id, _)| project.track(id).is_none());
        let (gain_gone, pan_gone) = (gone(self.gain_drag), gone(self.pan_drag));
        let slider_gone = self
            .slider
            .is_some_and(|drag| drag.of.recorded(project).is_none());
        let knob_gone = self.knob.is_some_and(|drag| project.track(drag.track).is_none());
        let delay_gone = self.delay.abandon_lost(project);
        if gain_gone {
            self.gain_drag = None;
        }
        if pan_gone {
            self.pan_drag = None;
        }
        if slider_gone {
            self.slider = None;
        }
        if knob_gone {
            self.knob = None;
        }
        if gain_gone || pan_gone || slider_gone || knob_gone || delay_gone {
            editor.end_preview();
        }
        if editor.spectrogram() {
            // картинки держатся, пока их запись в проекте и спектрограмма у неё та же
            let shown = editor.shown_snapshot();
            let alive: HashSet<*const Spectrogram> = shown
                .sources
                .iter()
                .filter_map(|source| match editor.spectrum_of(source.id) {
                    Some(Spectrum::Ready(spectrum)) => Some(Arc::as_ptr(spectrum)),
                    _ => None,
                })
                .collect();
            self.spectra
                .retain(|_, tiles| alive.contains(&Arc::as_ptr(&tiles.of)));
        } else {
            self.spectra.clear();
        }
        if editor.fit_pending {
            editor.zoom_fit();
        }
        // Escape снимает галочки с дорожек, а потом выделение времени, если клавиша не нужна ничему
        // другому: жесту, полю ввода, меню или окошку поверх ленты, которое она закрывает. Смотрим,
        // что было, до того, как Escape это закроет
        let escape_is_free = self.span.is_none()
            && self.grab.is_none()
            && self.point_drag.is_none()
            && self.wheel_gain.is_none()
            && self.edge.is_none()
            && self.naming.is_none()
            && !self.escape_was_taken
            && ui.memory(|memory| memory.is_above_modal_layer(ui.layer_id()));
        self.follow(editor);
        self.hand_gesture(ui, editor, &places);
        self.wheel(ui, editor, &places);
        // жест ведётся до того, как лента нарисована: элемент едет в том же кадре, что и указатель
        if self.grab.is_some() {
            if ui.input(|i| i.pointer.primary_down() || i.pointer.primary_released()) {
                self.gesture(ui, editor, false);
            } else {
                // кнопку отпустили в кадре, где ленту не рисовали: жест брошен
                self.grab = None;
                editor.cancel_drag();
            }
        }

        // точка огибающей тоже едет в том же кадре, что и указатель
        if self.point_drag.is_some() {
            self.point_gesture(ui, editor);
        }

        // выделение времени тоже ведётся до того, как нарисованы дорожки: заливка на них идёт за
        // указателем в том же кадре
        let ruler_response = ui.interact(ruler, ui.scope_id().with("ruler"), Sense::click_and_drag());
        self.span_gesture(ui, editor, &ruler_response, ruler);

        let project = editor.shown_snapshot();
        // решение считается от того, что сейчас на экране: пока элемент несут, оно едет с ним
        let ghost = solution.map(|reference| ghost::ghost(&project, reference));
        if self.ghost.is_none() {
            // решение только что показали: огибающую преподавателя видно на полосе огибающей,
            // и полоса открывается сама, если ученик её не открыл
            for envelope in ghost.iter().flat_map(|ghost| &ghost.envelopes) {
                if let Some(track) = project.tracks.get(envelope.track) {
                    editor.reveal_envelope(track.id);
                }
            }
        }
        self.ghost = ghost;
        self.menu_shown = false;
        self.delay_shown = false;
        self.tracks(ui, editor, &project, body);
        self.delay_asked = None;
        if !self.delay_shown {
            // окошко закрылось, пока в нём меняли число: его уже слышно, и оно записывается
            self.delay.commit(editor);
        }
        self.master(ui, editor, &project, master);
        if !self.menu_shown {
            // меню пропало, пока в нём меняли громкость: её уже слышно, и она записывается, чтобы
            // на экране и в звуке не осталось того, чего нет в проекте
            self.commit_item_gain(editor);
        }
        self.ruler(ui, editor, &project, ruler, &ruler_response);
        let painter = ui.painter_at(full);
        // в углу над панелями дорожек окно ставит панель инструментов
        painter.rect_filled(corner, 0.0, theme::bar());
        painter.hline(
            corner.x_range(),
            corner.bottom() - 0.5,
            Stroke::new(1.0, theme::panel_edge()),
        );
        painter.rect_filled(bar_corner, 0.0, theme::panel());
        painter.hline(
            bar_corner.x_range(),
            bar_corner.top() + 0.5,
            Stroke::new(1.0, theme::panel_edge()),
        );
        self.scrollbar(ui, editor, &project, bar);
        painter.vline(
            ruler.left() - 0.5,
            full.y_range(),
            Stroke::new(1.0, theme::panel_edge()),
        );

        self.samples.retain(|id, _| project.source(*id).is_some());
        self.readout(ui, editor, full);
        if self.hand.is_some() {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        }

        if escape_is_free && ui.input(|i| i.key_pressed(Key::Escape)) {
            if editor.any_ticked() {
                editor.clear_selection();
            } else if editor.time_selection().is_some() {
                editor.clear_time_selection();
                editor.info("Выделение времени снято");
            }
        }
        // поле, где набирают, и протяжку в другом окне Escape бросает ещё до кадра: спрашивать в самом
        // кадре поздно
        let ctx = ui.ctx();
        self.escape_was_taken =
            Popup::is_any_open(ctx) || ctx.text_edit_focused() || ctx.dragged_id().is_some();
    }

    /// Нажатие на линейку ставит курсор, протяжка выделяет время, с Shift — от курсора. За край
    /// готового выделения его растягивают и сужают. С привязкой курсор и края прилипают к
    /// маркерам, краям регионов и элементов, курсору и началу проекта; Alt меняет привязку.
    fn span_gesture(&mut self, ui: &Ui, editor: &mut Editor, response: &Response, rect: Rect) {
        let time_at = |editor: &Editor, x: f32| editor.view.time_at((x - rect.left()) as f64);
        if pressed_on(response, ui) {
            let pos = ui
                .input(|i| i.pointer.press_origin())
                .or(response.interact_pointer_pos())
                .unwrap_or(rect.center());
            let (free, shift) = ui.input(|i| (i.modifiers.alt, i.modifiers.shift));
            let before = editor.time_selection();
            let span = |anchor: Time, dragging: bool, keeps_cursor: bool| Span {
                anchor,
                origin: pos,
                dragging,
                keeps_cursor,
                snapped: None,
                before,
                cancelled: false,
            };
            self.span = Some(match edge_under(editor, rect, pos.x) {
                // за край: другой край стоит на месте, курсор тоже
                Some(anchor) => span(anchor, true, true),
                // с Shift выделение идёт от курсора до указателя
                None if shift => span(editor.cursor(), true, true),
                None => {
                    // щелчок ставит курсор, и он прилипает так же, как начало выделения
                    let anchor = editor.snap_time(time_at(editor, pos.x), editor.snapping(free)).0;
                    editor.set_cursor(anchor);
                    span(anchor, false, false)
                }
            });
        }
        let Some(span) = self.span.as_mut() else {
            return;
        };
        let (pointer, down, free, escape) = ui.input(|i| {
            (
                i.pointer.interact_pos(),
                i.pointer.primary_down(),
                i.modifiers.alt,
                i.key_pressed(Key::Escape),
            )
        });
        if span.cancelled {
            if !down {
                self.span = None;
            }
            return;
        }
        if escape {
            // жест брошен: выделение стоит, каким было до нажатия
            match span.before {
                Some((from, to)) => editor.select_time(from, to),
                None => editor.clear_time_selection(),
            }
            span.cancelled = true;
            span.snapped = None;
            return;
        }
        let pointer = pointer.unwrap_or(span.origin);
        if !span.dragging && (pointer - span.origin).length() > DRAG_START_PX {
            span.dragging = true;
        }
        if span.dragging {
            let (edge, snapped) = editor.snap_time(time_at(editor, pointer.x), editor.snapping(free));
            editor.select_time(span.anchor, edge);
            span.snapped = snapped.filter(|_| editor.time_selection().is_some());
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        }
        if !down {
            // новое выделение: курсор встаёт в его начало, оттуда пойдёт звук. Во время звука
            // курсор не трогаем: звук перескочил бы
            if span.dragging && !span.keeps_cursor && !editor.playing() {
                if let Some((from, _)) = editor.time_selection() {
                    editor.set_cursor(from);
                }
            }
            self.span = None;
        }
    }

    /// Решение преподавателя, как оно сейчас нарисовано на ленте.
    pub fn ghost(&self) -> Option<&Ghost> {
        self.ghost.as_ref()
    }

    /// Подпись возле указателя, пока идёт жест: где край, который тянут, и какой выходит длина,
    /// или что выделено по линейке.
    pub fn readout_text(&self, editor: &Editor) -> Option<String> {
        let span = self
            .span
            .as_ref()
            .filter(|span| span.dragging && !span.cancelled)
            .and_then(|_| editor.time_selection())
            .map(|(from, to)| {
                format!(
                    "Выделено {}–{}, длина {}",
                    format_clock(from),
                    format_clock(to),
                    length_text(to - from)
                )
            });
        let point = self
            .point_drag
            .as_ref()
            .filter(|drag| drag.moved && !drag.cancelled)
            .and_then(|drag| editor.shown().track(drag.track)?.volume_envelope.get(drag.index))
            .map(|point| format!("Точка огибающей: {}", point_text(point)));
        let wheel = self.wheel_gain.as_ref().map(WheelGain::readout);
        editor.drag_readout().or(span).or(point).or(wheel)
    }

    fn readout(&self, ui: &Ui, editor: &Editor, area: Rect) {
        let (Some(text), Some(pointer)) = (self.readout_text(editor), ui.input(|i| i.pointer.latest_pos()))
        else {
            return;
        };
        let painter = ui
            .ctx()
            .layer_painter(LayerId::new(Order::Tooltip, ui.scope_id().with("readout")));
        let galley = painter.layout_no_wrap(text, FontId::proportional(12.0), theme::text());
        let size = galley.size() + vec2(14.0, 8.0);
        // подпись не уходит за край окна и не закрывает место под указателем
        let left = (pointer.x + 14.0)
            .min(area.right() - size.x - 4.0)
            .max(area.left() + 4.0);
        let top = if pointer.y + 20.0 + size.y > area.bottom() {
            pointer.y - 12.0 - size.y
        } else {
            pointer.y + 20.0
        };
        let rect = Rect::from_min_size(pos2(left, top), size);
        painter.rect_filled(rect, 4.0, theme::panel());
        painter.rect_stroke(
            rect,
            4.0,
            Stroke::new(1.0, theme::panel_edge()),
            StrokeKind::Inside,
        );
        painter.galley(rect.min + vec2(7.0, 4.0), galley, theme::text());
    }

    /// Во время звука лента перелистывается, когда звучащее место уходит за правый край. Из-под
    /// руки она не уезжает: пока поле держат, лента стоит.
    fn follow(&mut self, editor: &mut Editor) {
        if let Some(playhead) = editor.playhead() {
            let width = editor.lane_width;
            if self.hand.is_none() && self.playhead_was_visible && editor.view.x_of(playhead) >= width {
                editor.view.left = (playhead.as_secs_f64() - 0.05 * width / editor.view.px_per_sec).max(0.0);
            }
        }
        self.note_playhead(editor);
    }

    /// Запомнить, видно ли звучащее место. После прокрутки рукой это нужно сразу: увели ленту от
    /// него — она остаётся там, куда её увели, а не прыгает обратно вслед за звуком.
    fn note_playhead(&mut self, editor: &Editor) {
        self.playhead_was_visible = editor
            .playhead()
            .is_some_and(|playhead| (0.0..editor.lane_width).contains(&editor.view.x_of(playhead)));
    }

    /// Колесо мыши над лентой: масштаб вокруг указателя; с Shift — прокрутка; с Alt над элементом
    /// — его громкость, по 1 дБ на щелчок колеса. Над панелями дорожек колесо листает дорожки.
    /// С Ctrl оно и там и там меняет высоту дорожек. Два пальца на трекпаде Mac ведут всё поле, а
    /// масштаб меняет щипок.
    fn wheel(&mut self, ui: &Ui, editor: &mut Editor, places: &Places) {
        let (scroll, pointer) = ui.input(|i| (i.smooth_scroll_delta, i.pointer.hover_pos()));
        ui.input(|i| self.swipe.watch(&i.events));
        let frame = ui.ctx().cumulative_frame_nr();
        let (zoom, mut taller) = ui.input(|i| self.ctrl_wheel.zooms(i, frame));
        if self.swipe.coasts() {
            taller = 1.0;
        }
        self.leafing = false;
        let (alt, now, pressed, escape) = ui.input(|i| {
            (
                i.modifiers.alt,
                i.time,
                i.pointer.any_pressed(),
                i.key_pressed(Key::Escape),
            )
        });
        // щелчки колеса этого кадра, как они пришли, без сглаживания: громкость меняется сразу
        let steps = wheel_steps(ui);
        let notches = steps.x + steps.y;
        if let Some(wheel) = &self.wheel_gain {
            if escape {
                // Escape бросает громкость, которую накрутили, как бросает любой жест
                self.wheel_gain = None;
                editor.end_preview();
            } else if !alt || pressed || now - wheel.last >= WHEEL_GAIN_PAUSE {
                self.commit_wheel_gain(editor);
            }
        }
        // колёсико, которое зажали, чтобы двигать поле, легко повернуть заодно, и сглаженный
        // поворот приходит ещё несколько кадров после того, как его отпустили
        let turning = scroll != Vec2::ZERO || zoom != 1.0 || taller != 1.0;
        self.stray_wheel = self.hand.is_some() || (self.stray_wheel && turning);
        if self.stray_wheel {
            return;
        }
        // над лентой или над панелями дорожек, а не над тем, что лежит поверх них: меню или окно
        // измерений
        let tape = Rect::from_min_max(places.ruler.min, places.zoom.max);
        let panels = Rect::from_min_max(places.master.min, places.bar_corner.max);
        let on_tape = ui.rect_contains_pointer(tape);
        let Some(pointer) = pointer.filter(|_| on_tape || ui.rect_contains_pointer(panels)) else {
            return;
        };
        let x = (pointer.x - tape.left()) as f64;
        if on_tape {
            let lanes = Rect::from_min_max(pos2(tape.left(), places.body.top()), places.body.max);
            let item = alt.then(|| self.item_under(editor, lanes, pointer)).flatten();
            if let Some(item) = item {
                if notches != 0.0 {
                    self.turn_item_gain(ui, editor, item, notches, now);
                }
                // колесо с Alt над элементом крутит его громкость, а масштаб стоит
                return;
            }
            if zoom != 1.0 {
                editor.view.zoom_around(x, zoom as f64);
            }
        } else if zoom != 1.0 {
            // щипок над панелями: времени под указателем нет, и масштаб меняется, как от клавиш
            editor.zoom(zoom as f64);
        }
        if taller != 1.0 {
            self.turn_heights(editor, pointer.y - places.body.top(), taller);
        }
        let on_tracks = ui.rect_contains_pointer(places.body);
        if self.swipe.on {
            if scroll != Vec2::ZERO {
                self.swipe_field(ui, editor, scroll, now, on_tracks);
            }
        } else if on_tape {
            if scroll.y != 0.0 {
                // один щелчок колеса — масштаб примерно в 1,25 раза
                editor.view.zoom_around(x, (scroll.y as f64 * 0.0045).exp());
            }
            if scroll.x != 0.0 {
                editor.view.scroll_px(-scroll.x as f64);
                self.note_playhead(editor);
            }
        } else {
            self.leafing = on_tracks;
        }
    }

    /// Пальцы прошли по трекпаду `by` точек: поле едет за ними, как лист на столе.
    fn swipe_field(&mut self, ui: &Ui, editor: &mut Editor, by: Vec2, now: f64, on_tracks: bool) {
        let by = self.swipe.lead(by, now);
        if by.x != 0.0 {
            editor.view.scroll_px(-by.x as f64);
            self.note_playhead(editor);
        }
        // дорожки листает их список: у края он пружинит, как всё на Mac. Над линейкой, строкой
        // мастера и полосой прокрутки он пальцев не видит, и дорожки двигает сама лента
        self.leafing = on_tracks;
        if !on_tracks {
            self.scrolled.by = (self.scrolled.by - by.y).clamp(0.0, self.scrolled.most);
        }
        ui.input_mut(|i| i.smooth_scroll_delta = vec2(0.0, if on_tracks { by.y } else { 0.0 }));
    }

    /// Элемент под указателем на ленте дорожки: верхний из тех, что под ним лежат. Над полосой
    /// огибающей элементов нет.
    fn item_under(&self, editor: &Editor, lanes: Rect, pointer: Pos2) -> Option<ItemId> {
        if !lanes.contains(pointer) {
            return None;
        }
        let index = self.rows.iter().position(|row| row.lane.contains(pointer.y))?;
        let at = editor.view.time_at((pointer.x - lanes.left()) as f64);
        editor
            .shown()
            .tracks
            .get(index)?
            .items
            .iter()
            .rev()
            .find(|item| item.pos <= at && at < item.end())
            .map(|item| item.id)
    }

    /// Повернуть колесом на `notches` щелчков громкость элемента под указателем, а если он
    /// выделен, то всех выделенных. Если только что крутили громкость других элементов, она
    /// сначала записывается.
    fn turn_item_gain(&mut self, ui: &Ui, editor: &mut Editor, item: ItemId, notches: f32, now: f64) {
        let project = editor.project();
        let items: Vec<(ItemId, f32)> = if editor.is_selected(item) {
            project
                .tracks
                .iter()
                .flat_map(|track| &track.items)
                .filter(|found| editor.is_selected(found.id))
                .map(|found| (found.id, found.gain_db))
                .collect()
        } else {
            project
                .item(item)
                .map(|found| vec![(item, found.gain_db)])
                .unwrap_or_default()
        };
        let same = |wheel: &WheelGain| {
            wheel
                .items
                .iter()
                .map(|(id, _)| id)
                .eq(items.iter().map(|(id, _)| id))
        };
        if self.wheel_gain.as_ref().is_some_and(|wheel| !same(wheel)) {
            self.commit_wheel_gain(editor);
        }
        if items.is_empty() {
            return;
        }
        let wheel = self.wheel_gain.get_or_insert(WheelGain {
            items,
            turned: 0.0,
            last: now,
        });
        wheel.turned += notches * WHEEL_GAIN_STEP;
        wheel.last = now;
        editor.preview(&wheel.action());
        // колесо встанет, и громкость запишется, даже если мышь больше не тронут
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(WHEEL_GAIN_PAUSE + 0.05));
    }

    /// Записать громкость, которую накрутили колесом. Слышно её уже было.
    fn commit_wheel_gain(&mut self, editor: &mut Editor) {
        let Some(wheel) = self.wheel_gain.take() else {
            return;
        };
        let action = wheel.action();
        if editor.project().applied(&action).is_ok() {
            editor.apply(action);
        } else {
            // повернули туда и обратно или упёрлись в предел: записывать нечего
            editor.end_preview();
        }
    }

    fn ruler(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        project: &Project,
        rect: Rect,
        response: &Response,
    ) {
        response.widget_info(|| WidgetInfo::labeled(Role::Group, true, "Линейка времени"));
        let view = editor.view;
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, theme::ruler());
        let band = Rect::from_min_max(rect.min, pos2(rect.right(), rect.top() + MARKER_BAND));
        painter.rect_filled(band, 0.0, theme::ruler_band());
        painter.hline(
            band.x_range(),
            band.bottom() - 0.5,
            Stroke::new(1.0, theme::panel_edge()),
        );

        let step = ticks(view.px_per_sec, 84.0);
        let minor = step.major / step.parts as f64;
        let mut k = (view.left / minor).floor() as i64;
        loop {
            let secs = k as f64 * minor;
            let x = rect.left() + ((secs - view.left) * view.px_per_sec) as f32;
            if x > rect.right() {
                break;
            }
            if x >= rect.left() - 1.0 {
                if k.rem_euclid(step.parts as i64) == 0 {
                    painter.vline(
                        x,
                        (band.bottom() + 2.0)..=rect.bottom(),
                        Stroke::new(1.0, theme::tick()),
                    );
                    painter.text(
                        pos2(x + 4.0, band.bottom() + 4.0),
                        Align2::LEFT_TOP,
                        tick_label(secs, step.decimals),
                        FontId::proportional(11.5),
                        theme::text_dim(),
                    );
                } else {
                    painter.vline(
                        x,
                        (rect.bottom() - 6.0)..=rect.bottom(),
                        Stroke::new(1.0, theme::text_faint()),
                    );
                }
            }
            k += 1;
        }

        self.listened_on_ruler(ui, &painter, editor, rect);
        // выделение времени: полоса под полосой маркеров (регион на выделенном времени виден
        // своим цветом), края — линии во всю высоту линейки
        if let Some((from, to)) = editor.time_selection() {
            let (x0, x1) = (screen_x(rect, &view, from), screen_x(rect, &view, to));
            if x1 >= rect.left() && x0 <= rect.right() {
                let fill = Rect::from_x_y_ranges(
                    x0.max(rect.left())..=x1.min(rect.right()),
                    band.bottom()..=rect.bottom(),
                );
                painter.rect_filled(fill, 0.0, theme::time_sel().gamma_multiply(0.3));
                for x in [x0, x1] {
                    if (rect.left() - 1.0..=rect.right() + 1.0).contains(&x) {
                        painter.vline(x, rect.y_range(), Stroke::new(1.0, theme::time_sel()));
                    }
                }
            }
            if self.span.is_none() {
                let near_edge = response
                    .hover_pos()
                    .is_some_and(|pos| edge_under(editor, rect, pos.x).is_some());
                if near_edge {
                    ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
                }
            }
        }
        response.context_menu(|ui| {
            let some = editor.time_selection().is_some();
            let region = ui
                .add_enabled(some, Button::new("Создать регион из выделения"))
                .on_hover_text("Регион ложится на выделенное время; имя ему даёт двойной щелчок")
                .on_disabled_hover_text("Сначала выделите время: протяните мышью по линейке");
            if region.clicked() {
                editor.add_region();
                ui.close();
            }
            let split = ui
                .add_enabled(some, Button::new("Разрезать по выделению"))
                .on_hover_text(
                    "Элементы режутся по обоим краям выделения, куски внутри становятся выделенными",
                )
                .on_disabled_hover_text("Сначала выделите время: протяните мышью по линейке");
            if split.clicked() {
                editor.split_at_time_selection();
                ui.close();
            }
            let delete = ui
                .add_enabled(some, Button::new("Удалить выделенную область"))
                .on_hover_text("Выделенное время уходит, всё правее подтягивается к его началу")
                .on_disabled_hover_text("Сначала выделите время: протяните мышью по линейке");
            if delete.clicked() {
                editor.delete_time_selection();
                ui.close();
            }
            if ui.add_enabled(some, Button::new("Снять выделение")).clicked() {
                editor.clear_time_selection();
                ui.close();
            }
        });

        // решение преподавателя: его маркеры и регионы, пунктиром
        if let Some(ghost) = &self.ghost {
            let stroke = Stroke::new(1.0, theme::ghost());
            let seen = Rangef::new(rect.left() - 1.0, rect.right() + 1.0);
            for marker in &ghost.markers {
                let x = screen_x(rect, &view, marker.pos);
                let x_end = marker.end.map(|end| screen_x(rect, &view, end));
                if let Some(x_end) = x_end {
                    // регион: пунктирная полоса во всю его длину
                    dashes(&painter, band.top() + 2.5, x, x_end, seen, stroke);
                    dashes(&painter, band.bottom() - 1.5, x, x_end, seen, stroke);
                    if seen.contains(x_end) {
                        dashed_vline(&painter, x_end, rect.y_range(), stroke);
                    }
                }
                if seen.contains(x) {
                    dashed_vline(&painter, x, rect.y_range(), stroke);
                }
                // флажок преподавателя стоит слева от линии маркера, а у региона — слева от его
                // конца, внутри неё. Флажок ученика стоит справа от своей линии: когда маркеры
                // совпали, видны оба
                let anchor = x_end.unwrap_or(x);
                if x > seen.max || anchor < seen.min {
                    continue;
                }
                let name = if marker.name.is_empty() {
                    "решение".to_string()
                } else {
                    short_name(&marker.name)
                };
                let galley = painter.layout_no_wrap(name, FontId::proportional(10.5), theme::ghost());
                let width = galley.size().x + 8.0;
                // флажок не уходит за края линейки: у начала ленты слева ему нет места, а конец
                // региона бывает правее окна
                let left = (anchor.min(rect.right()) - width).max(rect.left());
                let flag = Rect::from_min_size(pos2(left, band.top() + 2.0), vec2(width, MARKER_BAND - 3.0));
                let corners = CornerRadius {
                    nw: 3,
                    ne: 0,
                    sw: 3,
                    se: 0,
                };
                painter.rect_filled(flag, corners, theme::window());
                painter.rect_stroke(flag, corners, stroke, StrokeKind::Inside);
                painter.galley(
                    pos2(flag.left() + 4.0, flag.center().y - galley.size().y / 2.0),
                    galley,
                    theme::ghost(),
                );
            }
        }

        // маркеры и регионы. Флажок — ручка маркера: за него тянут, по нему щёлкают
        if let Some(grab) = self
            .grab
            .as_mut()
            .filter(|grab| matches!(grab.what, Grabbed::Marker(_)))
        {
            // линейка могла сдвинуться: жест считает от того места, где она сейчас
            grab.lane = rect;
        }
        let held = editor.drag().and_then(|drag| match drag.held() {
            Held::Marker(marker) => Some(marker),
            Held::Item(..) => None,
        });
        let mut wish = None;
        let flag_of = |x: f32, text: &Galley| {
            Rect::from_min_size(
                pos2(x, band.top() + 2.0),
                vec2(text.size().x + 8.0, MARKER_BAND - 3.0),
            )
        };
        // сначала регионы, потом маркеры: флажок маркера лежит поверх полосы региона, и щелчок
        // по нему достаётся маркеру, даже когда регион начинается там же, где маркер
        let (regions, plain): (Vec<_>, Vec<_>) = project
            .markers
            .iter()
            .enumerate()
            .partition(|(_, marker)| marker.is_region());
        // флажки маркеров, слева направо. Флажок региона, который лёг бы на них, стоит правее:
        // иначе подписи наползают друг на друга, а регион от маркера к маркеру — обычное дело
        let mut taken: Vec<Rect> = plain
            .iter()
            .map(|&(number, marker)| {
                let text = painter.layout_no_wrap(
                    flag_text(marker, number),
                    FontId::proportional(10.5),
                    theme::window(),
                );
                flag_of(screen_x(rect, &view, marker.pos), &text)
            })
            .collect();
        taken.sort_by(|a, b| a.left().total_cmp(&b.left()));
        for (number, marker) in regions.into_iter().chain(plain) {
            let x = screen_x(rect, &view, marker.pos);
            if let Some(end) = marker.end {
                // регион: полоса во всю свою длину
                let x_end = screen_x(rect, &view, end);
                let span = Rect::from_min_max(pos2(x, band.top() + 2.0), pos2(x_end, band.bottom() - 1.0));
                painter.rect_filled(span, 0.0, theme::marker().gamma_multiply(0.3));
                painter.vline(
                    x_end,
                    rect.y_range(),
                    Stroke::new(1.0, theme::marker().gamma_multiply(0.6)),
                );
            }
            if x > rect.right() {
                continue;
            }
            painter.vline(x, rect.y_range(), Stroke::new(1.0, theme::marker()));
            let galley = painter.layout_no_wrap(
                flag_text(marker, number),
                FontId::proportional(10.5),
                theme::window(),
            );
            let region = marker.is_region();
            let mut flag = flag_of(x, &galley);
            if region {
                flag = clear_of(flag, &taken);
            }
            // у региона ручка — вся его полоса вместе с флажком
            let grip = match marker.end {
                Some(end) => flag.union(Rect::from_min_max(
                    pos2(x, flag.top()),
                    pos2(screen_x(rect, &view, end), flag.bottom()),
                )),
                None => flag,
            };
            if grip.right() < rect.left() {
                continue;
            }
            let mut handle = ui.interact(
                grip.intersect(rect),
                ui.scope_id().with(("marker", marker.id.0)),
                Sense::click_and_drag(),
            );
            // пока что-то держат мышью, подсказки нет: она закрыла бы подпись жеста
            if self.grab.is_none() {
                handle = handle.on_hover_text(if region {
                    "Щелчок — курсор в начало региона, двойной щелчок — имя, правая кнопка — меню.\n\
                     Потяните, чтобы передвинуть."
                } else {
                    "Потяните, чтобы передвинуть.\nДвойной щелчок — имя, правая кнопка — меню."
                });
            }
            handle.widget_info(|| {
                // тому, кто читает экран на слух, имя называется целиком, даже если на флажке
                // оно обрезано
                let name = if marker.name.is_empty() {
                    format!("{}", number + 1)
                } else {
                    marker.name.clone()
                };
                let what = if region { "Регион" } else { "Маркер" };
                WidgetInfo::labeled(Role::Button, true, format!("{what} {name}"))
            });
            if pressed_on(&handle, ui) && ui.input(|i| i.modifiers.shift) {
                // Shift+щелчок выделяет время от курсора до маркера, а маркер не берёт
                wish = Some(Wish::SelectTo(marker.id));
            } else if pressed_on(&handle, ui) {
                let pos = ui
                    .input(|i| i.pointer.press_origin())
                    .or(handle.interact_pointer_pos())
                    .unwrap_or(flag.center());
                self.grab = Some(Grab {
                    what: Grabbed::Marker(marker.id),
                    at: time_under(rect, &view, pos),
                    origin: pos,
                    last: pos,
                    lane: rect,
                    state: GrabState::Pressed,
                });
                // отпустить могли в том же кадре: тогда это щелчок, и он уже весь здесь
                self.gesture(ui, editor, true);
            }
            if handle.double_clicked() {
                wish = Some(Wish::Name(marker.id));
            }
            handle.context_menu(|ui| {
                if region {
                    for (label, chosen) in [
                        ("Курсор в начало региона", Wish::Start(marker.id)),
                        ("Курсор в конец региона", Wish::End(marker.id)),
                        ("Выделить время региона", Wish::Select(marker.id)),
                    ] {
                        if ui.button(label).clicked() {
                            wish = Some(chosen);
                            ui.close();
                        }
                    }
                    ui.separator();
                }
                if ui.button("Переименовать").clicked() {
                    wish = Some(Wish::Name(marker.id));
                    ui.close();
                }
                if ui
                    .button(if region {
                        "Удалить регион"
                    } else {
                        "Удалить маркер"
                    })
                    .clicked()
                {
                    wish = Some(Wish::Remove(marker.id));
                    ui.close();
                }
            });
            let lit = match held {
                Some(id) => id == marker.id,
                None => handle.hovered(),
            };
            if lit {
                ui.ctx().set_cursor_icon(if held.is_some() {
                    CursorIcon::Grabbing
                } else {
                    CursorIcon::Grab
                });
            }
            let fill = if lit {
                theme::marker().lerp_to_gamma(Color32::WHITE, 0.3)
            } else {
                theme::marker()
            };
            painter.rect_filled(
                flag,
                CornerRadius {
                    nw: 0,
                    ne: 3,
                    sw: 0,
                    se: 3,
                },
                fill,
            );
            painter.galley(
                pos2(flag.left() + 4.0, flag.center().y - galley.size().y / 2.0),
                galley,
                theme::window(),
            );
        }
        match wish {
            Some(Wish::Name(marker)) => self.name_marker(editor, marker),
            Some(Wish::Remove(marker)) => editor.remove_marker(marker),
            Some(Wish::Start(region)) => editor.go_to_marker(region),
            Some(Wish::End(region)) => editor.go_to_region_end(region),
            Some(Wish::Select(region)) => editor.select_region(region),
            Some(Wish::SelectTo(marker)) => {
                if let Some(pos) = editor.project().marker(marker).map(|marker| marker.pos) {
                    editor.select_time(editor.cursor(), pos);
                }
            }
            None => {}
        }

        // курсор и звучащее место: треугольник на линейке
        let head = |x: f32, color: Color32| {
            let tip = pos2(x, rect.bottom());
            painter.add(Shape::convex_polygon(
                vec![tip, tip + vec2(-5.5, -8.0), tip + vec2(5.5, -8.0)],
                color,
                Stroke::NONE,
            ));
        };
        head(screen_x(rect, &view, editor.cursor()), theme::cursor());
        if let Some(playhead) = editor.playhead() {
            head(screen_x(rect, &view, playhead), theme::playhead());
        }
        painter.hline(
            rect.x_range(),
            rect.bottom() - 0.5,
            Stroke::new(1.0, theme::panel_edge()),
        );
        self.marker_name_field(ui, editor, rect);
    }

    /// Начать набирать имя маркера: на линейке у его флажка появляется поле с прежним именем.
    pub fn name_marker(&mut self, editor: &mut Editor, marker: MarkerId) {
        let Some(found) = editor.project().marker(marker) else {
            return;
        };
        let (pos, text) = (found.pos, found.name.clone());
        // маркер за краем окна: показать его, иначе поле окажется не у своего флажка
        editor.view.reveal(pos, editor.lane_width);
        self.start_naming(Named::Marker(marker), text);
    }

    /// Начать набирать имя элемента: на полосе его имени появляется поле с прежним именем.
    pub fn name_item(&mut self, editor: &mut Editor, item: ItemId) {
        let Some(found) = editor.project().item(item) else {
            return;
        };
        let (pos, end, text) = (found.pos, found.end(), found.name.clone());
        // элемент целиком за краем окна: показать его начало. Если видна хоть часть, поле
        // встанет на видимую часть полосы имени, как и само имя
        let view = editor.view;
        if view.x_of(end) <= 0.0 || view.x_of(pos) >= editor.lane_width {
            editor.view.reveal(pos, editor.lane_width);
        }
        self.start_naming(Named::Item(item), text);
    }

    fn start_naming(&mut self, what: Named, text: String) {
        self.naming = Some(Naming {
            what,
            text,
            fresh: true,
            opened_with: HashSet::new(),
        });
    }

    /// Имя какого маркера сейчас набирают.
    pub fn naming(&self) -> Option<MarkerId> {
        match self.naming.as_ref()?.what {
            Named::Marker(marker) => Some(marker),
            Named::Item(_) | Named::Track(_) => None,
        }
    }

    /// Имя какого элемента сейчас набирают.
    pub fn naming_item(&self) -> Option<ItemId> {
        match self.naming.as_ref()?.what {
            Named::Item(item) => Some(item),
            Named::Marker(_) | Named::Track(_) => None,
        }
    }

    /// Имя какой дорожки сейчас набирают.
    pub fn naming_track(&self) -> Option<TrackId> {
        match self.naming.as_ref()?.what {
            Named::Track(track) => Some(track),
            Named::Marker(_) | Named::Item(_) => None,
        }
    }

    /// Начать набирать имя дорожки: на месте имени в её панели появляется поле с прежним
    /// именем. Дорожка при этом становится выбранной.
    pub fn name_track(&mut self, editor: &mut Editor, track: TrackId) {
        let Some(text) = editor.project().track(track).map(|found| found.name.clone()) else {
            return;
        };
        editor.select_track(track);
        self.start_naming(Named::Track(track), text);
    }

    /// Открыть окошко, в котором ставят задержку дорожки: у часов в её панели. Дорожка при этом
    /// становится выбранной, а если её не видно, список дорожек прокручивается к ней.
    pub fn open_track_delay(&mut self, editor: &mut Editor, track: TrackId) {
        editor.select_track(track);
        editor.reveal_track = Some(track);
        self.delay_asked = Some(track);
    }

    /// Поле имени маркера на линейке, у его флажка.
    fn marker_name_field(&mut self, ui: &mut Ui, editor: &mut Editor, rect: Rect) {
        let Some(Named::Marker(marker)) = self.naming.as_ref().map(|naming| naming.what) else {
            return;
        };
        // маркера могло не стать (отмена, новый проект): набирать имя больше нечему
        let Some((pos, region)) = editor
            .project()
            .marker(marker)
            .map(|marker| (marker.pos, marker.is_region()))
        else {
            self.naming = None;
            return;
        };
        let width = NAME_FIELD_WIDTH.min(rect.width());
        let left = screen_x(rect, &editor.view, pos).clamp(rect.left(), rect.right() - width);
        let field = Rect::from_min_size(pos2(left, rect.top()), vec2(width, 20.0));
        let hint = if region {
            "имя региона"
        } else {
            "имя маркера"
        };
        if let Some(name) = self.name_field(ui, field, hint) {
            editor.rename_marker(marker, &name);
        }
    }

    /// Поле имени элемента на полосе его имени, если элемент лежит на этой дорожке. Когда
    /// начало элемента ушло за левый край, поле стоит у края, там же, где видно имя.
    fn item_name_field(&mut self, ui: &mut Ui, editor: &mut Editor, track: &Track, lane: Rect) {
        let Some(Named::Item(item)) = self.naming.as_ref().map(|naming| naming.what) else {
            return;
        };
        let Some(found) = track.items.iter().find(|found| found.id == item) else {
            return;
        };
        let width = NAME_FIELD_WIDTH.min(lane.width());
        let left = screen_x(lane, &editor.view, found.pos).clamp(lane.left(), lane.right() - width);
        let field = Rect::from_min_size(pos2(left, lane.top() + 4.0), vec2(width, 20.0));
        if let Some(name) = self.name_field(ui, field, "имя элемента") {
            editor.rename_item(item, &name);
        }
    }

    /// Поле, в котором набирают имя. Enter и щелчок мимо поля принимают имя: тогда поле
    /// закрывается и отдаёт набранное. Escape закрывает поле и оставляет прежнее имя.
    fn name_field(&mut self, ui: &mut Ui, field: Rect, hint: &'static str) -> Option<String> {
        let naming = self.naming.as_mut()?;
        if naming.fresh {
            naming.opened_with = ui.input(|i| i.keys_down.clone());
        }
        naming.opened_with.retain(|key| ui.input(|i| i.key_down(*key)));
        if !naming.opened_with.is_empty() {
            ui.input_mut(|i| drop_repeats(&mut i.events, &naming.opened_with));
        }
        // поле лежит поверх линейки или ленты и места в раскладке не занимает: иначе дорожки
        // под ним съехали бы вверх
        let mut child = ui.new_child(UiBuilder::new().id_salt("name-field").max_rect(field));
        let mut output = egui::TextEdit::singleline(&mut naming.text)
            .font(FontId::proportional(12.0))
            .hint_text(hint)
            .char_limit(NAME_LIMIT)
            .desired_width(field.width())
            .margin(vec2(4.0, 2.0))
            .show(&mut child);
        if naming.fresh {
            naming.fresh = false;
            output.response.request_focus();
            // прежнее имя выделено целиком: новое набирается поверх него
            let all = egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(naming.text.chars().count()),
            );
            output.state.cursor.set_char_range(Some(all));
            output.state.store(ui.ctx(), output.response.id);
        }
        if output.response.lost_focus() {
            let text = std::mem::take(&mut naming.text);
            self.naming = None;
            return (!ui.input(|i| i.key_pressed(Key::Escape))).then_some(text);
        }
        None
    }

    fn tracks(&mut self, ui: &mut Ui, editor: &mut Editor, project: &Arc<Project>, body: Rect) {
        // элемента или дорожки, которым набирают имя, могло не стать (отмена, удаление)
        let gone = match self.naming.as_ref().map(|naming| naming.what) {
            Some(Named::Item(item)) => project.item(item).is_none(),
            Some(Named::Track(track)) => project.track(track).is_none(),
            _ => false,
        };
        if gone {
            self.naming = None;
        }
        self.pull_edge(ui, editor);
        self.watch_heights(ui, editor);
        ui.painter_at(body).rect_filled(body, 0.0, theme::window());
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(body)
                .layout(Layout::top_down(Align::Min)),
        );
        child.set_clip_rect(body.intersect(ui.clip_rect()));
        // ползунок виден и без указателя над ним: ниже есть ещё дорожки, и это должно быть заметно
        child.spacing_mut().scroll.dormant_handle_opacity = 0.45;
        let list = ScrollArea::vertical()
            .id_salt("tracks")
            .auto_shrink([false, false])
            .vertical_scroll_offset(self.scrolled.by)
            // на ленте колесо мыши занято масштабом, а над панелями дорожек листает дорожки; пальцы
            // на трекпаде листают их везде
            .scroll_source(ScrollSource {
                mouse_wheel: self.leafing,
                ..ScrollSource::SCROLL_BAR
            })
            .show(&mut child, |ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, height::GAP);
                self.rows.clear();
                for (index, track) in project.tracks.iter().enumerate() {
                    let strips = Strips::of(editor, track.id);
                    let (row, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), strips.lane), Sense::hover());
                    if editor.reveal_track == Some(track.id) {
                        editor.reveal_track = None;
                        ui.scroll_to_rect(row, None);
                    }
                    let header = Rect::from_min_max(row.min, pos2(row.left() + HEADER_WIDTH, row.bottom()));
                    let lane = Rect::from_min_max(pos2(header.right(), row.top()), row.max);
                    if index == 0 {
                        anchor::mark_in(ui, Anchor::Track, header);
                        anchor::mark_in(ui, Anchor::Lane, lane);
                    }
                    self.lane(ui, editor, project, index, track, lane);
                    self.header(ui, editor, index, track, header);
                    self.track_edge(ui, editor, (index + 1, track.id), header);
                    let mut bottom = row.bottom();
                    if let Some(input) = strips.input {
                        let size = vec2(ui.available_width(), input);
                        let (row, _) = ui.allocate_exact_size(size, Sense::hover());
                        self.input_row(ui, editor, index, track, row);
                        bottom = row.bottom();
                    }
                    if let Some(envelope) = strips.envelope {
                        let size = vec2(ui.available_width(), envelope);
                        let (row, _) = ui.allocate_exact_size(size, Sense::hover());
                        let header =
                            Rect::from_min_max(row.min, pos2(row.left() + HEADER_WIDTH, row.bottom()));
                        let lane = Rect::from_min_max(pos2(header.right(), row.top()), row.max);
                        self.envelope_lane(ui, editor, project, index, track, lane);
                        self.envelope_header(ui, editor, index, track, header);
                        bottom = row.bottom();
                    }
                    self.rows.push(Row {
                        lane: row.y_range(),
                        bottom,
                    });
                }
                // пустое место под дорожками тоже ставит курсор и снимает выделение
                let mut free = ui.available_rect_before_wrap();
                if free.height() < NEW_TRACK_STRIP {
                    // дорожки заняли всё место: кнопке новой дорожки нужна своя полоса под ними
                    free = ui
                        .allocate_exact_size(vec2(ui.available_width(), NEW_TRACK_STRIP), Sense::hover())
                        .0;
                }
                let rest = Rect::from_min_max(pos2(free.left() + HEADER_WIDTH, free.top()), free.max);
                self.below_headers(
                    ui,
                    editor,
                    Rect::from_min_max(free.min, pos2(rest.left(), free.bottom())),
                );
                if rest.height() > 1.0 && rest.width() > 1.0 {
                    let response = ui.interact(rest, ui.scope_id().with("below"), Sense::click_and_drag());
                    if let Some(pos) = press_or_scrub(&response, ui, editor.playing()) {
                        if pressed_on(&response, ui) {
                            editor.clear_selection();
                        }
                        editor.set_cursor(editor.view.time_at((pos.x - rest.left()) as f64));
                    }
                    let painter = ui.painter_at(rest);
                    self.lines(&painter, editor, project, rest);
                    if project.tracks.is_empty() {
                        self.empty = Some(rest);
                    }
                }
            });
        self.scrolled = hand::Scrolled {
            by: list.state.unclamped_offset().y,
            most: (list.content_size.y - list.inner_rect.height()).max(0.0),
            room: list.inner_rect.height(),
        };
        self.drop_spare_spectra(ui.pixels_per_point());
    }

    /// Узнать, меняют ли сейчас высоту дорожек.
    fn watch_heights(&mut self, ui: &Ui, editor: &Editor) {
        let now = ui.input(|i| i.time);
        let heights = editor.heights();
        match &mut self.heights_seen {
            Some((seen, _)) if seen == heights => {}
            Some(seen) => *seen = (heights.clone(), now),
            None => self.heights_seen = Some((heights.clone(), f64::NEG_INFINITY)),
        }
        let left = self
            .heights_seen
            .as_ref()
            .map_or(0.0, |(_, since)| since + HEIGHTS_REST - now);
        self.stretching = left > 0.0;
        if self.stretching && editor.spectrogram() {
            // картинки снимутся заново, даже если мышь больше не тронут
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(left));
        }
    }

    /// Отпустить картинки спектрограмм, снятые под высоту, которой ни у одной дорожки больше нет.
    fn drop_spare_spectra(&mut self, pixels_per_point: f32) {
        if self.stretching {
            return;
        }
        let used: HashSet<usize> = self
            .rows
            .iter()
            .map(|row| spectrum_rows(row.lane, pixels_per_point))
            .collect();
        for tiles in self.spectra.values_mut() {
            tiles.levels.retain(|(_, rows), _| used.contains(rows));
        }
    }

    /// Пустое место под панелями дорожек: кнопка новой дорожки. Двойной щелчок по этому месту
    /// тоже добавляет дорожку, а щелчок снимает выбор дорожки и галочки.
    fn below_headers(&mut self, ui: &mut Ui, editor: &mut Editor, rect: Rect) {
        if rect.height() < 1.0 || rect.width() < 1.0 {
            return;
        }
        let response = ui.interact(rect, ui.scope_id().with("below-headers"), Sense::click());
        if response.double_clicked() {
            editor.add_track(true);
        } else if response.clicked() {
            editor.unselect_track();
            if editor.any_ticked() {
                editor.clear_selection();
            }
        }
        let mut child = ui.new_child(
            UiBuilder::new()
                .id_salt("new-track")
                .max_rect(rect.shrink2(vec2(12.0, 10.0)))
                .layout(Layout::top_down(Align::Min)),
        );
        let hint = "Новая пустая дорожка (Ctrl+T). Двойной щелчок по пустому месту под дорожками — тоже";
        let button = child
            .add(Button::new("+ Новая дорожка"))
            .on_hover_text(os::keys(hint));
        anchor::mark_in(&child, Anchor::NewTrack, button.rect);
        if button.clicked() {
            editor.add_track(true);
        }
    }

    /// Меню панели дорожки по правой кнопке.
    fn track_menu(&mut self, ui: &mut Ui, editor: &mut Editor, track: TrackId) {
        if ui.button("Переименовать дорожку…").clicked() {
            self.name_track(editor, track);
            ui.close();
        }
        if ui.button("Новая дорожка").clicked() {
            editor.select_track(track);
            editor.add_track(false);
            ui.close();
        }
        if ui.button("Эффекты дорожки (FX)…").clicked() {
            editor.open_effects(track);
            ui.close();
        }
        if ui.button("Задержка дорожки…").clicked() {
            self.open_track_delay(editor, track);
            ui.close();
        }
        if editor.heights().is_own(track) && ui.button("Высота как у остальных").clicked()
        {
            editor.heights.forget(track);
            ui.close();
        }
        let ready = if editor.armed(track).is_some() {
            "Убрать дорожку из записи"
        } else {
            "Подготовить дорожку к записи"
        };
        if ui.button(ready).clicked() {
            editor.toggle_arm(track);
            ui.close();
        }
        ui.separator();
        // у дорожки с галочкой меню удаляет все, на которых стоят галочки, у другой — её одну
        let ticked = editor.ticked(track);
        let remove = if ticked {
            editor.removal_label()
        } else {
            "Удалить дорожку".into()
        };
        if ui.button(remove).clicked() {
            if ticked {
                editor.remove_ticked_tracks();
            } else {
                editor.remove_track(track);
            }
            ui.close();
        }
    }

    /// Имя дорожки в её панели, в рамке поля. Щелчок выбирает дорожку, двойной щелчок открывает
    /// на месте имени поле: Enter принимает набранное имя, Escape оставляет прежнее.
    fn track_name(&mut self, ui: &mut Ui, editor: &mut Editor, index: usize, track: &Track, width: f32) {
        let (field, _) = ui.allocate_exact_size(vec2(width, ROW), Sense::hover());
        if self.naming.as_ref().map(|naming| naming.what) == Some(Named::Track(track.id)) {
            if let Some(name) = self.name_field(ui, field, "имя дорожки") {
                editor.rename_track(track.id, &name);
            }
            return;
        }
        let response = ui.interact(
            field,
            ui.scope_id().with(("track-name", track.id.0)),
            Sense::click(),
        );
        // экранный диктор и тесты зовут имя по номеру дорожки: имена у дорожек бывают одинаковые
        response.widget_info(|| {
            let mut info = WidgetInfo::labeled(Role::Button, true, format!("Имя дорожки {}", index + 1));
            info.current_text_value = Some(track.name.clone());
            info
        });
        let painter = ui.painter_at(field.expand(1.0));
        painter.rect(
            field,
            3.0,
            theme::field(),
            Stroke::new(
                1.0,
                if response.hovered() {
                    theme::text_faint()
                } else {
                    theme::field_edge()
                },
            ),
            StrokeKind::Inside,
        );
        let galley = truncated(
            &painter,
            &track.name,
            theme::strong(13.0),
            theme::text(),
            field.width() - 12.0,
        );
        painter.galley(
            pos2(field.left() + 6.0, field.center().y - galley.size().y / 2.0),
            galley,
            theme::text(),
        );
        let response =
            response.on_hover_text(format!("{}. Двойной щелчок — переименовать дорожку", track.name));
        // с Ctrl и Shift щелчки ставят галочки, даже если идут подряд
        if response.double_clicked() && !ui.input(|i| ticks::ticking(i.modifiers)) {
            self.name_track(editor, track.id);
        } else if response.clicked() {
            pick_track(ui, editor, track.id);
        }
    }

    /// Панель дорожки слева от её ленты, как в привычных звуковых редакторах: полоска с галочкой,
    /// номером, красной кнопкой записи и часами задержки, имя в рамке и кнопки M, S, FX; ползунок
    /// громкости, громкость числом и ручка панорамы; кнопка огибающей и панорама числом; справа
    /// индикатор уровня. На низкой дорожке остаётся то, что в неё помещается (`Room`).
    fn header(&mut self, ui: &mut Ui, editor: &mut Editor, index: usize, track: &Track, rect: Rect) {
        let selected = editor.selected_track() == Some(track.id);
        // щелчок по панели мимо кнопок и полей выбирает дорожку: импорт ляжет на неё
        let panel = ui.interact(
            rect,
            ui.scope_id().with(("track-panel", track.id.0)),
            Sense::click(),
        );
        panel.widget_info(|| {
            WidgetInfo::selected(
                Role::ListItem,
                true,
                selected,
                format!("Панель дорожки {}", index + 1),
            )
        });
        if panel.clicked() {
            pick_track(ui, editor, track.id);
        }
        panel.context_menu(|ui| self.track_menu(ui, editor, track.id));
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, panel_fill(editor, track.id));
        let room = Room::of(rect.height());
        let strip = Rect::from_min_size(rect.min, vec2(NUMBER_STRIP, rect.height()));
        painter.rect_filled(
            strip,
            0.0,
            if selected { theme::accent() } else { theme::strip() },
        );
        let number = match room {
            Room::Tiny => strip.center(),
            _ => strip.center_top() + vec2(0.0, NUMBER_DOWN),
        };
        painter.text(
            number,
            Align2::CENTER_CENTER,
            format!("{}", index + 1),
            theme::strong(12.0),
            if selected {
                theme::on_accent()
            } else {
                theme::text_dim()
            },
        );
        painter.hline(
            rect.x_range(),
            rect.bottom() - 0.5,
            Stroke::new(1.0, theme::panel_edge()),
        );
        // на самой низкой дорожке строка кнопок стоит посередине
        let down = ((rect.height() - ROW) / 2.0 - 1.0).floor().min(8.0);
        let inner = Rect::from_min_max(
            pos2(strip.right() + 7.0, rect.top() + down),
            pos2(rect.right() - METER_STRIP - 4.0, rect.bottom() - 6.0),
        );
        let row = |k: f32| {
            Rect::from_min_size(
                pos2(inner.left(), inner.top() + k * (ROW + 8.0)),
                vec2(inner.width(), ROW),
            )
        };
        let id = track.id.0;
        let child = |ui: &mut Ui, place: Rect, salt: &str| {
            let mut child = ui.new_child(
                UiBuilder::new()
                    .id_salt((salt, id))
                    .max_rect(place)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            child.spacing_mut().item_spacing = vec2(4.0, 0.0);
            // узкие кнопки M, S, FX: обычные поля кнопки шире самой буквы
            child.spacing_mut().button_padding = vec2(4.0, 2.0);
            child
        };

        // подсказки урока показывают на части панели первой дорожки, а на низкой, где этой части не
        // видно, — на всю панель
        let marked = index == 0;
        if marked && room < Room::Full {
            for hidden in [Anchor::Envelope, Anchor::Arm, Anchor::Volume, Anchor::Pan] {
                anchor::mark_in(ui, hidden, rect);
            }
        }
        let mut first_row = row(0.0);
        let tick = if room == Room::Tiny {
            // в полоске место только номеру: галочка стоит перед именем
            let place = Rect::from_min_size(first_row.min - vec2(5.0, 0.0), vec2(20.0, ROW));
            first_row.min.x += 17.0;
            ticks::tick_box(ui, editor, (index + 1, track.id), false, (place, place.center()))
        } else {
            let place = strip.with_max_y(strip.top() + ticks::TICK_PLACE);
            let center = strip.center_top() + vec2(0.0, ticks::TICK_DOWN);
            ticks::tick_box(ui, editor, (index + 1, track.id), selected, (place, center))
        };
        tick.context_menu(|ui| self.track_menu(ui, editor, track.id));
        if room >= Room::Middle {
            let arm = arm_button(
                ui,
                editor,
                track.id,
                strip.center_top() + vec2(0.0, record::ARM_DOWN),
                format!("Запись на дорожку {}", index + 1),
            );
            if marked {
                anchor::mark_in(ui, Anchor::Arm, arm.rect);
            }
        }
        let asked = self.delay_asked.take_if(|asked| *asked == track.id).is_some();
        let open = self
            .delay
            .clock(ui, editor, track, (index + 1, selected), strip, asked);
        self.delay_shown |= open;

        // имя и кнопки M, S, FX
        let mut first = child(ui, first_row, "header-name");
        let size = vec2(ROW, ROW);
        let buttons = 2.0 * ROW + 26.0 + 3.0 * 4.0;
        let width = first_row.width() - buttons;
        let name = Rect::from_min_size(first.cursor().min, vec2(width, ROW));
        self.track_name(&mut first, editor, index, track, width);
        let mute = mute_button(&mut first, editor, track, size, None);
        let solo = solo_button(&mut first, editor, track, size, None);
        let fx = effects_button(
            &mut first,
            editor,
            track,
            vec2(26.0, ROW),
            format!("Эффекты дорожки {}", index + 1),
        );
        if marked {
            anchor::mark_in(&first, Anchor::TrackName, name);
            anchor::mark_in(&first, Anchor::Mute, mute.rect);
            anchor::mark_in(&first, Anchor::Solo, solo.rect);
            anchor::mark_in(&first, Anchor::Fx, fx.rect);
        }
        self.settle_hidden(editor, track.id, room);
        if room >= Room::Middle {
            let pan = self.volume_row(child(ui, row(1.0), "header-gain"), editor, index, track);
            if room == Room::Full {
                self.envelope_row(child(ui, row(2.0), "header-envelope"), editor, index, track, pan);
            }
        }
        let last_row = (room == Room::Full).then(|| row(2.0));
        let meter = self.track_meter(ui, editor, index, track, rect, last_row);
        if marked {
            anchor::mark_in(ui, Anchor::Meter, meter);
        }
    }

    /// Вторая строка панели дорожки: ползунок громкости, громкость числом и ручка панорамы.
    /// Возвращает панораму, которую ручка даёт сейчас.
    fn volume_row(&mut self, mut ui: Ui, editor: &mut Editor, index: usize, track: &Track) -> f32 {
        ui.spacing_mut().item_spacing.x = 6.0;
        let typed = match self.gain_drag {
            Some((id, value)) if id == track.id => value,
            _ => track.gain_db,
        };
        let width = ui.max_rect().width() - GAIN_FIELD - KNOB - 2.0 * 6.0;
        let volume = Rect::from_min_size(ui.cursor().min, vec2(width + 6.0 + GAIN_FIELD, ROW));
        let gain = self.gain_slider(
            &mut ui,
            editor,
            GainOf::Track(track.id),
            typed,
            width,
            format!("Ползунок громкости дорожки {}", index + 1),
        );
        self.gain_field(&mut ui, editor, index, track, gain);
        let knob = Rect::from_min_size(ui.cursor().min, vec2(KNOB, KNOB));
        let pan = self.pan_knob(&mut ui, editor, index, track);
        if index == 0 {
            anchor::mark_in(&ui, Anchor::Volume, volume);
            anchor::mark_in(&ui, Anchor::Pan, knob);
        }
        pan
    }

    /// Нижняя строка панели дорожки: кнопка огибающей и панорама числом. `pan` — панорама, которую
    /// сейчас даёт ручка.
    fn envelope_row(&mut self, mut ui: Ui, editor: &mut Editor, index: usize, track: &Track, pan: f32) {
        ui.spacing_mut().item_spacing.x = 6.0;
        let shown = editor.envelope_shown(track.id);
        let points = track.volume_envelope.len();
        let text = if points == 0 {
            "Огибающая".to_string()
        } else {
            format!("Огибающая · {points}")
        };
        let response = ui
            .add(
                Button::new(RichText::new(text.as_str()).size(12.0).color(if shown {
                    theme::text()
                } else {
                    theme::envelope()
                }))
                .selected(shown)
                .min_size(vec2(0.0, ROW)),
            )
            .on_hover_text(
                "Огибающая громкости (V): линия под дорожкой, по которой её громкость меняется во \
                 времени. Число — сколько на ней точек",
            );
        response.widget_info(|| {
            let mut info = WidgetInfo::selected(
                Role::Button,
                true,
                shown,
                format!("Огибающая дорожки {}", index + 1),
            );
            // надпись с числом точек: её слышно и с экранным диктором
            info.current_text_value = Some(text.clone());
            info
        });
        if index == 0 {
            anchor::mark_in(&ui, Anchor::Envelope, response.rect);
        }
        if response.clicked() {
            editor.toggle_envelope(track.id);
        }
        self.track_pan(&mut ui, editor, index, track, pan);
    }

    /// Дорожка стала ниже, пока в её панели тянули или набирали число, и поле пропало. Звук уже идёт с
    /// этим числом: оно записывается, иначе на экране и в звуке осталось бы то, чего нет в проекте.
    fn settle_hidden(&mut self, editor: &mut Editor, track: TrackId, room: Room) {
        if room < Room::Middle {
            if let Some((_, value)) = self.gain_drag.take_if(|(id, _)| *id == track) {
                GainOf::Track(track).finish(editor, value);
            }
            if let Some(drag) = self.slider.take_if(|drag| drag.of == GainOf::Track(track)) {
                drag.of.finish(editor, drag.db);
            }
        }
        let turned = self
            .knob
            .take_if(|knob| room < Room::Middle && knob.track == track)
            .map(|knob| knob.pan);
        let typed = self
            .pan_drag
            .take_if(|(id, _)| room < Room::Full && *id == track)
            .map(|(_, pan)| pan);
        if let Some(pan) = turned.or(typed) {
            let recorded = editor.project().track(track).map(|t| t.pan * 100.0);
            if recorded.is_some_and(|recorded| recorded != pan) {
                editor.apply(Action::SetTrackPan {
                    track,
                    pan: pan / 100.0,
                });
            } else {
                editor.end_preview();
            }
        }
    }

    /// Громкость дорожки числом рядом с её ползунком. Его тянут в сторону или щёлкают и набирают
    /// число; двойной щелчок ставит 0 дБ. `shown` — громкость, которую сейчас даёт ползунок.
    fn gain_field(&mut self, ui: &mut Ui, editor: &mut Editor, index: usize, track: &Track, shown: f32) {
        let mut gain = shown;
        let response = ui
            .add_sized(
                vec2(GAIN_FIELD, ROW),
                DragValue::new(&mut gain)
                    .range(GAIN_RANGE)
                    .speed(0.1)
                    .custom_formatter(|value, _| format!("{} дБ", db_text(value as f32)))
                    .custom_parser(parse_db),
            )
            .on_hover_text(
                "Громкость дорожки. Потяните в сторону или щёлкните, чтобы ввести число; двойной \
                 щелчок — 0 дБ",
            );
        // экранный диктор и тесты отличают поле дорожки от поля мастера по имени
        response.widget_info(|| {
            let mut info = WidgetInfo::drag_value(true, f64::from(gain));
            info.label = Some(format!("Громкость дорожки {}", index + 1));
            info
        });
        if response.double_clicked() {
            // двойной щелчок — ровно 0 дБ, как у ручки в любом микшере
            self.gain_drag = None;
            response.surrender_focus();
            GainOf::Track(track.id).finish(editor, 0.0);
            return;
        }
        if response.changed() {
            self.gain_drag = Some((track.id, gain));
            editor.preview(&Action::SetTrackGain {
                track: track.id,
                gain_db: gain,
            });
        }
        let finished =
            response.drag_stopped() || response.lost_focus() || !(response.dragged() || response.has_focus());
        if finished {
            if let Some((id, value)) = self.gain_drag.filter(|(id, _)| *id == track.id) {
                self.gain_drag = None;
                // Escape бросает набранное число, как бросает имя маркера и протяжку на ленте
                let dropped = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape));
                if dropped {
                    editor.end_preview();
                } else {
                    GainOf::Track(id).finish(editor, value);
                }
            }
        }
    }

    /// Ползунок громкости: дорожки или мастера. Его тянут вбок, с Shift — медленнее; пока тянут,
    /// громкость уже слышно, а в проект она записывается, когда ползунок отпустили. Escape во
    /// время протяжки возвращает прежнюю, двойной щелчок ставит 0 дБ. Ход у него тот же, что у
    /// фейдера в микшере: растянут около нуля. Возвращает громкость, которую он даёт сейчас.
    fn gain_slider(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        of: GainOf,
        shown: f32,
        width: f32,
        name: String,
    ) -> f32 {
        let (rect, response) = ui.allocate_exact_size(vec2(width.max(24.0), ROW), Sense::click_and_drag());
        let response = response
            .on_hover_cursor(CursorIcon::ResizeHorizontal)
            .on_hover_text(
                "Ползунок громкости: тяните вбок, с Shift — точнее. Двойной щелчок — 0 дБ, Escape во \
                 время протяжки — вернуть как было",
            );
        let travel = rect.x_range().shrink(5.0);
        if response.double_clicked() {
            self.slider = None;
            of.finish(editor, 0.0);
        } else if response.drag_started() {
            self.slider = Some(SliderDrag {
                of,
                share: mixer::fader_share(shown),
                db: shown,
            });
        }
        if let Some(mut drag) = self.slider.filter(|drag| drag.of == of) {
            if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                // протяжка брошена: на экране и в звуке снова записанная громкость
                self.slider = None;
                editor.end_preview();
            } else if !response.dragged() {
                self.slider = None;
                of.finish(editor, drag.db);
            } else {
                let fine = if ui.input(|i| i.modifiers.shift) {
                    FINE
                } else {
                    1.0
                };
                let moved = response.drag_delta().x / travel.span() * fine;
                drag.share = (drag.share + moved).clamp(0.0, 1.0);
                let db = mixer::fader_db(drag.share);
                if db != drag.db {
                    drag.db = db;
                    editor.preview(&of.action(db));
                }
                self.slider = Some(drag);
            }
        }
        let held = self.slider.filter(|drag| drag.of == of);
        let value = held.map_or(shown, |drag| drag.db);
        response.widget_info(|| WidgetInfo::slider(true, f64::from(value), name.clone()));

        let painter = ui.painter_at(rect.expand(1.0));
        let y = rect.center().y;
        painter.rect_filled(
            Rect::from_x_y_ranges(rect.x_range(), y - 2.0..=y + 2.0),
            2.0,
            theme::well(),
        );
        // риска нуля: до неё ползунок не меняет громкость
        let zero = travel.min + mixer::fader_share(0.0) * travel.span();
        painter.vline(zero, y - 6.0..=y + 6.0, Stroke::new(1.0, theme::text_faint()));
        let share = held.map_or(mixer::fader_share(shown), |drag| drag.share);
        let x = travel.min + share * travel.span();
        let thumb = Rect::from_center_size(pos2(x, y), vec2(8.0, 14.0));
        let fill = if held.is_some() || response.hovered() {
            theme::thumb_hover()
        } else {
            theme::thumb()
        };
        painter.rect_filled(thumb, 2.0, fill);
        painter.rect_stroke(
            thumb,
            2.0,
            Stroke::new(1.0, theme::knob_edge()),
            StrokeKind::Inside,
        );
        value
    }

    /// Ручка панорамы дорожки в её панели.
    fn pan_knob(&mut self, ui: &mut Ui, editor: &mut Editor, index: usize, track: &Track) -> f32 {
        let shown = match self.pan_drag {
            Some((id, value)) if id == track.id => value,
            _ => track.pan * 100.0,
        };
        pan_knob(
            ui,
            editor,
            &mut self.knob,
            track,
            shown,
            format!("Ручка панорамы дорожки {}", index + 1),
        )
    }

    /// Индикатор уровня у правого края панели дорожки: два столбика, левый и правый канал, того,
    /// что дорожка даёт после своей громкости и панорамы. Цифра самого громкого пика с момента
    /// сброса стоит в нижней строке панели, у правого края (`row`, на низкой дорожке такой строки
    /// нет); красная — был перегруз. Щелчок по цифре её сбрасывает.
    fn track_meter(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        index: usize,
        track: &Track,
        rect: Rect,
        row: Option<Rect>,
    ) -> Rect {
        let channels = editor.track_level(track.id);
        let (top, bottom) = if Room::of(rect.height()) < Room::Middle {
            (4.0, 4.0)
        } else {
            (8.0, 7.0)
        };
        let column = Rect::from_min_max(
            pos2(rect.right() - METER_STRIP + 3.0, rect.top() + top),
            pos2(rect.right() - 5.0, rect.bottom() - bottom),
        );
        let painter = ui.painter_at(rect);
        meters::draw(&painter, column, channels, true);
        let Some(row) = row else {
            return column;
        };
        let number = Rect::from_min_max(pos2(row.right() - 40.0, row.top()), row.max);
        peak_number(
            ui,
            editor,
            number,
            &channels,
            PeakOf::Track(track.id),
            format!("Пик дорожки {}", index + 1),
            Align2::RIGHT_CENTER,
        );
        // столбики и цифра пика: так индикатор и показывает подсказка урока
        column.union(number)
    }

    /// Панорама дорожки числом рядом с кнопкой огибающей: куда в стерео уходит её звук. Её
    /// тянут или набирают, как громкость; двойной щелчок ставит её в центр. `shown` — панорама,
    /// которую сейчас даёт ручка.
    fn track_pan(&mut self, ui: &mut Ui, editor: &mut Editor, index: usize, track: &Track, shown: f32) {
        let mut pan = shown;
        let response = ui
            .add_sized(
                vec2(56.0, ROW),
                DragValue::new(&mut pan)
                    .range(-100.0..=100.0)
                    .speed(0.5)
                    .custom_formatter(|value, _| pan_text(value))
                    .custom_parser(parse_pan),
            )
            .on_hover_text(
                "Панорама: влево или вправо в стерео. Потяните в сторону или щёлкните, чтобы ввести \
                 число («30 л», «30 п»); двойной щелчок — центр",
            );
        response.widget_info(|| {
            let mut info = WidgetInfo::drag_value(true, f64::from(pan));
            info.label = Some(format!("Панорама дорожки {}", index + 1));
            info
        });
        let recorded = editor.project().track(track.id).map(|t| t.pan * 100.0);
        if response.double_clicked() {
            self.pan_drag = None;
            response.surrender_focus();
            if recorded.is_some_and(|pan| pan != 0.0) {
                editor.apply(Action::SetTrackPan {
                    track: track.id,
                    pan: 0.0,
                });
            } else {
                editor.end_preview();
            }
            return;
        }
        if response.changed() {
            self.pan_drag = Some((track.id, pan));
            editor.preview(&Action::SetTrackPan {
                track: track.id,
                pan: pan / 100.0,
            });
        }
        let finished =
            response.drag_stopped() || response.lost_focus() || !(response.dragged() || response.has_focus());
        if finished {
            if let Some((id, value)) = self.pan_drag.filter(|(id, _)| *id == track.id) {
                self.pan_drag = None;
                // Escape бросает набранное число, как у громкости
                let dropped = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape));
                if !dropped && Some(value) != recorded {
                    editor.apply(Action::SetTrackPan {
                        track: id,
                        pan: value / 100.0,
                    });
                } else {
                    editor.end_preview();
                }
            }
        }
    }

    /// Панель слева от полосы огибающей: что это за линия, сколько на ней точек и шкала громкости.
    /// Щелчок выбирает дорожку, правая кнопка открывает меню огибающей.
    fn envelope_header(&mut self, ui: &mut Ui, editor: &mut Editor, index: usize, track: &Track, rect: Rect) {
        let selected = editor.selected_track() == Some(track.id);
        let panel = ui.interact(
            rect,
            ui.scope_id().with(("envelope-panel", track.id.0)),
            Sense::click(),
        );
        panel.widget_info(|| {
            WidgetInfo::labeled(
                Role::Group,
                true,
                format!("Панель огибающей дорожки {}", index + 1),
            )
        });
        if panel.clicked() {
            pick_track(ui, editor, track.id);
        }
        if panel.secondary_clicked() {
            self.envelope_menu = Some((track.id, None));
        }
        panel.context_menu(|ui| self.envelope_menu_rows(ui, editor, track.id));
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, panel_fill(editor, track.id));
        // полоска с номером тянется и вдоль огибающей: видно, чья это полоса
        painter.rect_filled(
            Rect::from_min_size(rect.min, vec2(NUMBER_STRIP, rect.height())),
            0.0,
            if selected { theme::accent() } else { theme::strip() },
        );
        painter.hline(
            rect.x_range(),
            rect.bottom() - 0.5,
            Stroke::new(1.0, theme::panel_edge()),
        );
        // шкала у правого края: на той же высоте, что и линии на полосе
        for db in [ENVELOPE_MAX_DB, 0.0, -12.0, ENVELOPE_MIN_DB] {
            painter.text(
                pos2(rect.right() - 8.0, envelope_y(rect, db)),
                Align2::RIGHT_CENTER,
                scale_text(db),
                FontId::proportional(10.5),
                theme::text_faint(),
            );
        }
        painter.text(
            rect.left_top() + vec2(NUMBER_STRIP + 8.0, 10.0),
            Align2::LEFT_TOP,
            "Огибающая громкости",
            FontId::proportional(12.5),
            theme::envelope(),
        );
        let points = track.volume_envelope.len();
        let hint = if points == 0 && rect.height() < 64.0 {
            // двум строкам в низкой полосе тесно
            "двойной щелчок — точка".to_string()
        } else if points == 0 {
            "двойной щелчок по линии\nставит точку".to_string()
        } else {
            mixpilot_editor_lesson::fmt::count(points, "точка", "точки", "точек")
        };
        painter.text(
            rect.left_top() + vec2(NUMBER_STRIP + 8.0, 30.0),
            Align2::LEFT_TOP,
            hint,
            FontId::proportional(11.0),
            theme::text_dim(),
        );
    }

    /// Полоса огибающей громкости под дорожкой. Двойной щелчок или щелчок с Shift ставит точку,
    /// точку тянут мышью по времени и по громкости, правая кнопка открывает меню точки. Мимо
    /// точек нажатие ставит курсор, как на ленте дорожки.
    fn envelope_lane(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        project: &Project,
        index: usize,
        track: &Track,
        rect: Rect,
    ) {
        let response = ui.interact(
            rect,
            ui.scope_id().with(("envelope", track.id.0)),
            Sense::click_and_drag(),
        );
        response.widget_info(|| {
            WidgetInfo::labeled(
                Role::Group,
                true,
                format!("Полоса огибающей дорожки {}", index + 1),
            )
        });
        let view = editor.view;
        let points = &track.volume_envelope;
        let shift = ui.input(|i| i.modifiers.shift);
        // берётся точка, где кнопку нажали: к этому кадру указатель мог уже уйти дальше
        let press = pressed_on(&response, ui)
            .then(|| {
                ui.input(|i| i.pointer.press_origin())
                    .or(response.interact_pointer_pos())
            })
            .flatten();
        let mut taken = false;
        if let Some(pos) = press {
            let grabbed = match point_at(rect, &view, points, pos) {
                Some(point) => Some((point, points[point])),
                // с Shift нажатие ставит точку, и её можно сразу тянуть
                None if shift => self.add_point(editor, track, rect, pos),
                None => None,
            };
            if let Some((point, from)) = grabbed {
                taken = true;
                self.point_drag = Some(PointDrag {
                    track: track.id,
                    index: point,
                    from,
                    origin: pos,
                    last: pos,
                    lane: rect,
                    moved: false,
                    cancelled: false,
                });
                // отпустить могли в том же кадре: тогда это щелчок, и он уже весь здесь
                self.point_gesture(ui, editor);
            }
        }
        if response.double_clicked() {
            let pos = response.interact_pointer_pos();
            if let Some(pos) = pos.filter(|pos| point_at(rect, &view, points, *pos).is_none()) {
                self.add_point(editor, track, rect, pos);
            }
        }
        let held = match self.point_drag.as_mut() {
            Some(drag) if drag.track == track.id => {
                // полоса могла сдвинуться (дорожки прокрутили): жест считает от того места, где она сейчас
                drag.lane = rect;
                taken = true;
                (!drag.cancelled).then_some(drag.index)
            }
            _ => None,
        };
        if !taken {
            if let Some(pos) = press_or_scrub(&response, ui, editor.playing()) {
                editor.set_cursor(view.time_at((pos.x - rect.left()) as f64));
            }
        }
        if response.secondary_clicked() {
            let point = response
                .interact_pointer_pos()
                .and_then(|pos| point_at(rect, &view, points, pos));
            self.envelope_menu = Some((track.id, point));
        }
        response.context_menu(|ui| self.envelope_menu_rows(ui, editor, track.id));
        let hovered = match held {
            Some(_) => None,
            None => response
                .hover_pos()
                .and_then(|pos| point_at(rect, &view, points, pos)),
        };
        if held.is_some() {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        } else if hovered.is_some() {
            ui.ctx().set_cursor_icon(CursorIcon::Grab);
        }

        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, theme::envelope_lane());
        painter.hline(
            rect.x_range(),
            rect.bottom() - 0.5,
            Stroke::new(1.0, theme::lane_line()),
        );
        for db in [6.0, -6.0, -12.0, -18.0] {
            painter.hline(
                rect.x_range(),
                envelope_y(rect, db),
                Stroke::new(1.0, theme::lane_line()),
            );
        }
        painter.hline(
            rect.x_range(),
            envelope_y(rect, 0.0),
            Stroke::new(1.0, theme::panel_edge()),
        );
        // решение преподавателя: его огибающая пунктиром
        if let Some(ghost) = &self.ghost {
            for envelope in ghost.envelopes.iter().filter(|envelope| envelope.track == index) {
                painter.extend(Shape::dashed_line(
                    &envelope_line(rect, &view, &envelope.points),
                    Stroke::new(1.5, theme::ghost()),
                    GHOST_DASH,
                    GHOST_GAP,
                ));
            }
        }
        // без точек линия бледная: громкость она не меняет
        let color = if points.is_empty() {
            theme::envelope().gamma_multiply(0.45)
        } else {
            theme::envelope()
        };
        painter.add(Shape::line(
            envelope_line(rect, &view, points),
            Stroke::new(1.5, color),
        ));
        let seen = Rangef::new(rect.left() - 8.0, rect.right() + 8.0);
        for (k, point) in points.iter().enumerate() {
            let center = pos2(screen_x(rect, &view, point.pos), envelope_y(rect, point.gain_db));
            if !seen.contains(center.x) {
                continue;
            }
            if held == Some(k) || hovered == Some(k) {
                painter.circle(center, 5.0, theme::envelope(), Stroke::new(1.5, theme::text()));
            } else {
                painter.circle_filled(center, 3.5, theme::envelope());
            }
        }
        // под указателем точка: подпись с её громкостью и местом. Пока её тянут, то же пишет
        // подпись у указателя
        if let Some(point) = hovered.and_then(|k| points.get(k)) {
            let center = pos2(screen_x(rect, &view, point.pos), envelope_y(rect, point.gain_db));
            let galley = painter.layout_no_wrap(point_text(point), FontId::proportional(11.0), theme::text());
            let size = galley.size() + vec2(8.0, 4.0);
            let mut min = pos2(center.x - size.x / 2.0, center.y - 9.0 - size.y);
            if min.y < rect.top() + 1.0 {
                min.y = center.y + 9.0;
            }
            min.x = min.x.min(rect.right() - size.x - 2.0).max(rect.left() + 2.0);
            let tag = Rect::from_min_size(min, size);
            painter.rect_filled(tag, 3.0, theme::panel());
            painter.galley(tag.min + vec2(4.0, 2.0), galley, theme::text());
        }
        self.lines(&painter, editor, project, rect);
    }

    /// Поставить точку огибающей там, где нажали: у самой линии — на линию, выше или ниже — на
    /// громкость этой высоты. Возвращает номер новой точки и её саму.
    fn add_point(
        &mut self,
        editor: &mut Editor,
        track: &Track,
        rect: Rect,
        pos: Pos2,
    ) -> Option<(usize, EnvPoint)> {
        let rate = editor.project().sample_rate;
        let at = editor
            .view
            .time_at((pos.x - rect.left()) as f64)
            .snap_to_frames(rate);
        let gain_db = new_point_db(rect, &track.volume_envelope, at, pos);
        editor.apply(Action::AddEnvelopePoint {
            track: track.id,
            pos: at,
            gain_db,
        })?;
        // новая точка встала последней из тех, что не правее её
        let points = &editor.project().track(track.id)?.volume_envelope;
        let index = points.partition_point(|point| point.pos <= at).checked_sub(1)?;
        Some((index, points[index]))
    }

    /// Точку огибающей, которую взяли, тянут: по времени (не дальше соседних точек) и по
    /// громкости. Escape бросает жест, отпускание записывает его одним шагом отмены.
    fn point_gesture(&mut self, ui: &Ui, editor: &mut Editor) {
        let Some(drag) = self.point_drag.as_mut() else {
            return;
        };
        if !editor.envelope_shown(drag.track) {
            // полосу, на которой тянули точку, скрыли или убрали вместе с дорожкой: жест брошен
            self.point_drag = None;
            editor.end_preview();
            return;
        }
        let (pointer, down, escape) = ui.input(|i| {
            (
                i.pointer.interact_pos(),
                i.pointer.primary_down() && !window_left(i),
                i.key_pressed(Key::Escape),
            )
        });
        if drag.cancelled {
            if !down {
                self.point_drag = None;
            }
            return;
        }
        if escape {
            // жест брошен: точка стоит, где стояла
            drag.cancelled = true;
            editor.end_preview();
            return;
        }
        // над чужим окном указателя не видно: точка ждёт его там, куда её довели
        let pointer = pointer.unwrap_or(drag.last);
        drag.last = pointer;
        let delta = pointer - drag.origin;
        if !drag.moved && delta.length() > DRAG_START_PX {
            drag.moved = true;
        }
        let (track, index) = (drag.track, drag.index);
        if drag.moved {
            let rate = editor.project().sample_rate;
            let shift = Time::from_secs_f64(f64::from(delta.x) / editor.view.px_per_sec);
            let pos = (drag.from.pos + shift).snap_to_frames(rate).max(Time::ZERO);
            let gain_db = envelope_db_at(drag.lane, envelope_y(drag.lane, drag.from.gain_db) + delta.y);
            editor.preview(&Action::MoveEnvelopePoint {
                track,
                index,
                pos,
                gain_db,
            });
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        }
        if !down {
            let moved = drag.moved;
            self.point_drag = None;
            let point = |project: &Project| project.track(track)?.volume_envelope.get(index).copied();
            // точка уже показана и слышна там, куда её притянули: соседи её ограничили, если надо
            match (moved, point(editor.shown()), point(editor.project())) {
                (true, Some(shown), recorded) if Some(shown) != recorded => {
                    editor.apply(Action::MoveEnvelopePoint {
                        track,
                        index,
                        pos: shown.pos,
                        gain_db: shown.gain_db,
                    });
                }
                _ => editor.end_preview(),
            }
        }
    }

    /// Меню огибающей: точка под указателем, если меню открыли на ней, все точки сразу и сама
    /// полоса.
    fn envelope_menu_rows(&mut self, ui: &mut Ui, editor: &mut Editor, track: TrackId) {
        // точки — как они записаны сейчас: пока меню было открыто, могли отменить шаг
        let points = editor
            .project()
            .track(track)
            .map(|found| found.volume_envelope.clone())
            .unwrap_or_default();
        let point = self
            .envelope_menu
            .filter(|(owner, _)| *owner == track)
            .and_then(|(_, point)| point)
            .filter(|&index| index < points.len());
        ui.set_min_width(200.0);
        if let Some(index) = point {
            ui.label(
                RichText::new(format!("Точка {}: {}", index + 1, point_text(&points[index])))
                    .color(theme::text_dim()),
            );
            if ui.button("Удалить точку").clicked() {
                editor.apply(Action::RemoveEnvelopePoint { track, index });
                ui.close();
            }
            ui.separator();
        }
        if ui
            .add_enabled(!points.is_empty(), Button::new("Удалить все точки"))
            .clicked()
        {
            editor.apply(Action::ClearEnvelope { track });
            ui.close();
        }
        if ui
            .button("Скрыть огибающую")
            .on_hover_text("Огибающая звучит и скрытой: убрана только её полоса. Показать снова — V")
            .clicked()
        {
            editor.toggle_envelope(track);
            ui.close();
        }
    }

    /// Строка мастера над дорожками: M, эффекты и громкость всего звука проекта, справа
    /// индикатор мастера с цифрами пиков.
    fn master(&mut self, ui: &mut Ui, editor: &mut Editor, project: &Project, rect: Rect) {
        let master = &project.master;
        let painter = ui.painter_at(rect);
        let header = Rect::from_min_max(rect.min, pos2(rect.left() + HEADER_WIDTH, rect.bottom()));
        painter.rect_filled(rect, 0.0, theme::lane());
        painter.rect_filled(header, 0.0, theme::master_panel());
        // от дорожек мастер отделён двойным швом, как в привычных редакторах
        painter.rect_filled(
            Rect::from_min_max(pos2(rect.left(), rect.bottom() - 2.0), rect.max),
            0.0,
            theme::panel_edge(),
        );
        painter.vline(
            header.right() - 0.5,
            rect.y_range(),
            Stroke::new(1.0, theme::panel_edge()),
        );
        // слова о мастере: целиком, а где тесно (рядом с панелью урока на ноутбуке) — коротко
        let (notes, color) = if master.mute {
            (
                [
                    "Мастер заглушён: не слышно ничего, и готовый файл выйдет тихим",
                    "Мастер заглушён",
                ],
                theme::error(),
            )
        } else {
            (
                [
                    "Общий звук проекта: всё, что слышно и что уходит в готовый файл",
                    "Общий звук проекта",
                ],
                theme::text_faint(),
            )
        };
        // справа индикатор мастера: два столбика, левый и правый канал, и цифры их пиков; в
        // узкой полосе он не шире, чем в ней есть места
        let lane_width = rect.right() - header.right();
        let meter_width = (lane_width * 0.4)
            .clamp(120.0, 320.0)
            .min(lane_width - 52.0 - 8.0 - 16.0)
            .max(0.0);
        let numbers = Rect::from_min_max(
            pos2(rect.right() - 52.0, rect.top() + 4.0),
            pos2(rect.right() - 10.0, rect.bottom() - 5.0),
        );
        let meter = Rect::from_min_max(
            pos2(numbers.left() - 8.0 - meter_width, rect.top() + 18.0),
            pos2(numbers.left() - 8.0, rect.bottom() - 8.0),
        );
        let channels = editor.meters().master();
        meters::draw(&painter, meter, channels, false);
        // цифры шкалы справа налево, от 0 дБ: та, что зашла бы на соседнюю, пропускается
        let mut free_left = f32::INFINITY;
        for mark in meters::MARKS {
            let x = meter.left() + meters::share(mark) * meter.width();
            let galley = painter.layout_no_wrap(
                meters::mark_text(mark),
                FontId::proportional(9.5),
                theme::text_faint(),
            );
            let half = galley.size().x / 2.0;
            if x + half > free_left - 3.0 {
                continue;
            }
            free_left = x - half;
            painter.galley(
                pos2(x - half, meter.top() - 2.0 - galley.size().y),
                galley,
                theme::text_faint(),
            );
        }
        for (k, (channel, name)) in channels.iter().zip(["левого", "правого"]).enumerate() {
            let row = if k == 0 {
                Rect::from_min_max(numbers.min, pos2(numbers.right(), numbers.center().y))
            } else {
                Rect::from_min_max(pos2(numbers.left(), numbers.center().y), numbers.max)
            };
            peak_number(
                ui,
                editor,
                row,
                std::slice::from_ref(channel),
                PeakOf::Master,
                format!("Пик {name} канала мастера"),
                Align2::RIGHT_CENTER,
            );
        }
        // слова о мастере переносятся, чтобы не зайти на индикатор и его шкалу; не влезли и
        // короткие — их нет, они есть в подсказке над словом «МАСТЕР»
        let room = meter.left() - 24.0 - header.right() - 12.0;
        let fits = notes.iter().find_map(|note| {
            let galley = painter.layout(note.to_string(), FontId::proportional(11.5), color, room.max(1.0));
            (room >= 40.0
                && galley.size().x <= room + 0.5
                && galley.rows.len() <= 3
                && galley.size().y <= rect.height() - 8.0)
                .then_some(galley)
        });
        if let Some(galley) = fits {
            painter.galley(
                pos2(
                    header.right() + 12.0,
                    rect.center().y - 1.0 - galley.size().y / 2.0,
                ),
                galley,
                color,
            );
        }

        let row = Rect::from_center_size(
            pos2(header.center().x, rect.center().y - 1.0),
            vec2(header.width() - 20.0, ROW),
        );
        let mut child = ui.new_child(
            UiBuilder::new()
                .id_salt("master")
                .max_rect(row)
                .layout(Layout::left_to_right(Align::Center)),
        );
        child.spacing_mut().item_spacing = vec2(6.0, 0.0);
        // узкие кнопки M и FX, как у дорожек
        child.spacing_mut().button_padding = vec2(4.0, 2.0);
        let (title, about) = child.allocate_exact_size(vec2(56.0, ROW), Sense::hover());
        // те же слова о мастере, что справа от него: в узкой полосе их там может не быть
        about.on_hover_text(notes[0]);
        painter.text(
            title.left_center(),
            Align2::LEFT_CENTER,
            "МАСТЕР",
            theme::strong(12.0),
            if master.mute {
                theme::error()
            } else {
                theme::text()
            },
        );
        let mut mute = Button::new(toggle_text("M", master.mute, theme::text())).min_size(vec2(ROW, ROW));
        if master.mute {
            mute = mute.fill(theme::mute_on());
        }
        let hint = if master.mute {
            "Мастер заглушён. Нажмите, чтобы включить"
        } else {
            "Заглушить мастер: весь звук проекта"
        };
        let response = child.add(mute).on_hover_text(hint);
        anchor::mark(ui.ctx(), Anchor::MasterMute, response.rect);
        anchor::mark(ui.ctx(), Anchor::MasterMeter, meter.union(numbers));
        // у каждой дорожки своя кнопка M: эту экранный диктор и тесты зовут по имени мастера
        response.widget_info(|| WidgetInfo::selected(Role::Button, true, master.mute, "M мастера"));
        if response.clicked() {
            editor.set_master_mute(!master.mute);
        }
        let fx = master_effects_button(&mut child, editor, master, vec2(26.0, ROW), "FX мастера".into());
        anchor::mark(ui.ctx(), Anchor::MasterFx, fx.rect);

        let typed = self.master_drag.unwrap_or(master.gain_db);
        let width = child.available_width() - GAIN_FIELD - 6.0;
        anchor::mark(
            ui.ctx(),
            Anchor::MasterVolume,
            Rect::from_min_size(child.cursor().min, vec2(width.max(24.0) + 6.0 + GAIN_FIELD, ROW)),
        );
        let gain = self.gain_slider(
            &mut child,
            editor,
            GainOf::Master,
            typed,
            width,
            "Ползунок громкости мастера".into(),
        );
        let mut gain = gain;
        let response = child
            .add_sized(
                vec2(GAIN_FIELD, ROW),
                DragValue::new(&mut gain)
                    .range(GAIN_RANGE)
                    .speed(0.1)
                    .custom_formatter(|value, _| format!("{} дБ", db_text(value as f32)))
                    .custom_parser(parse_db),
            )
            .on_hover_text(
                "Громкость мастера: всего звука проекта сразу. Потяните в сторону или щёлкните, чтобы \
                 ввести число; двойной щелчок — 0 дБ",
            );
        response.widget_info(|| {
            let mut info = WidgetInfo::drag_value(true, f64::from(gain));
            info.label = Some("Громкость мастера".into());
            info
        });
        if response.double_clicked() {
            // двойной щелчок — ровно 0 дБ, как у дорожки
            self.master_drag = None;
            response.surrender_focus();
            GainOf::Master.finish(editor, 0.0);
            return;
        }
        if response.changed() {
            self.master_drag = Some(gain);
            editor.preview(&Action::SetMasterGain { gain_db: gain });
        }
        let finished =
            response.drag_stopped() || response.lost_focus() || !(response.dragged() || response.has_focus());
        if finished {
            if let Some(value) = self.master_drag.take() {
                // Escape бросает набранное число, как у дорожки
                let dropped = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape));
                if dropped {
                    editor.end_preview();
                } else {
                    GainOf::Master.finish(editor, value);
                }
            }
        }
    }

    fn lane(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        project: &Arc<Project>,
        index: usize,
        track: &Track,
        rect: Rect,
    ) {
        let response = ui.interact(
            rect,
            ui.scope_id().with(("lane", track.id.0)),
            Sense::click_and_drag(),
        );
        response
            .widget_info(|| WidgetInfo::labeled(Role::Group, true, format!("Лента дорожки {}", index + 1)));
        let view = editor.view;
        // верхний из элементов под указателем (при наложении он нарисован последним) и то, за
        // что указатель его возьмёт
        let hit = |pos: Pos2| {
            track
                .items
                .iter()
                .rev()
                .find_map(|item| grip_at(&view, item, rect, pos).map(|grip| (item.id, grip)))
        };
        let add = ui.input(|i| i.modifiers.command || i.modifiers.shift);

        // правая кнопка: меню элемента или его фейда. Курсор при этом не двигается
        let was_open = Popup::is_id_open(ui.ctx(), Popup::default_response_id(&response));
        let command = if response.secondary_clicked() {
            let target = response.interact_pointer_pos().and_then(|pos| {
                track
                    .items
                    .iter()
                    .rev()
                    .find_map(|item| menu_at(&view, item, rect, pos))
            });
            if let Some(target) = target {
                // меню принадлежит одному элементу: он и остаётся выделенным, чтобы было видно,
                // к чему относятся его строки
                editor.click_item(target.item(), false);
            }
            self.commit_item_gain(editor);
            self.menu = target.map(|target| (track.id, target));
            if was_open && target.is_some() {
                // щелчок мимо открытого меню его закрывает, каким бы он ни был: на новом месте
                // меню откроется следующим кадром
                self.menu_reopen = Some(track.id);
                ui.ctx().request_repaint();
            }
            // мимо элементов меню нет: открытое закрывается
            Some(SetOpenCommand::Bool(target.is_some()))
        } else if self.menu_reopen == Some(track.id) {
            self.menu_reopen = None;
            Some(SetOpenCommand::Bool(true))
        } else {
            // щелчок мимо меню и Escape закрывают его сами
            None
        };
        let target = self
            .menu
            .filter(|(owner, _)| *owner == track.id)
            .map(|(_, target)| target);
        Popup::context_menu(&response)
            .open_memory(command)
            // число громкости тянут и набирают: меню при этом остаётся открытым
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| match target {
                Some(target) => self.item_menu(ui, editor, target),
                None => ui.close(),
            });

        // нажатие: на элементе — выделить его и приготовиться тянуть, мимо — снять выделение.
        // Берётся точка, где кнопку нажали: к этому кадру указатель мог уже уйти дальше
        let press = pressed_on(&response, ui)
            .then(|| {
                ui.input(|i| i.pointer.press_origin())
                    .or(response.interact_pointer_pos())
            })
            .flatten();
        let mut on_item = false;
        if let Some(pos) = press {
            match hit(pos) {
                Some((item, grip)) if !add => {
                    on_item = true;
                    let collapse = editor.is_selected(item);
                    if collapse {
                        // тянуть будут всё выделенное, а галочки с дорожек снимаются, как при
                        // любом нажатии на ленту
                        editor.untick();
                    } else {
                        editor.click_item(item, false);
                    }
                    self.grab = Some(Grab {
                        what: Grabbed::Item {
                            track: track.id,
                            item,
                            grip,
                            collapse,
                        },
                        at: time_under(rect, &view, pos),
                        origin: pos,
                        last: pos,
                        lane: rect,
                        state: GrabState::Pressed,
                    });
                    // отпустить могли в том же кадре: тогда это щелчок, и он уже весь здесь
                    self.gesture(ui, editor, true);
                }
                Some((item, _)) => editor.click_item(item, true),
                None if !add => editor.clear_selection(),
                None => {}
            }
        }
        // двойной щелчок по элементу открывает поле его имени
        if response.double_clicked() {
            if let Some((item, _)) = response.interact_pointer_pos().and_then(hit) {
                self.name_item(editor, item);
            }
        }

        let mut hovered = None;
        match self.grab.as_mut() {
            // лента могла сдвинуться (дорожки прокрутили): жест считает от того места, где она сейчас
            Some(grab) => {
                if matches!(grab.what, Grabbed::Item { track: held, .. } if held == track.id) {
                    grab.lane = rect;
                }
            }
            None if on_item => {}
            None => {
                // мимо элементов (или с клавишей выделения) курсор встаёт под указатель и ходит за ним
                if let Some(pos) = press_or_scrub(&response, ui, editor.playing()) {
                    editor.set_cursor(view.time_at((pos.x - rect.left()) as f64));
                }
                // под указателем край или ручка: видно, за что он возьмёт
                hovered = response.hover_pos().and_then(hit);
                if matches!(hovered, Some((_, grip)) if grip != Grip::Body) {
                    ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
                }
            }
        }
        let held = editor.drag().and_then(|drag| match drag.held() {
            Held::Item(item, grip) => Some((item, grip)),
            Held::Marker(_) => None,
        });

        let painter = ui.painter_at(rect);
        // полоса выбранной дорожки чуть светлее: видно, куда ляжет импорт. А при галочках — полосы
        // отмеченных: видно, что с ними удалится
        let lane = if editor.highlighted(track.id) {
            theme::lane_selected()
        } else {
            theme::lane()
        };
        painter.rect_filled(rect, 0.0, lane);
        painter.hline(
            rect.x_range(),
            rect.bottom() - 0.5,
            Stroke::new(1.0, theme::lane_line()),
        );
        // элемент, который тянут, рисуется последним: его края и ручки не закрыты соседями
        let in_hand = |item: &&Item| held.is_some_and(|(id, _)| id == item.id);
        let below = track.items.iter().filter(|item| !in_hand(item));
        for item in below.chain(track.items.iter().filter(in_hand)) {
            let mark = match (held, hovered) {
                (Some((id, grip)), _) if id == item.id => Mark::Held(grip),
                (None, Some((id, grip))) if id == item.id => Mark::Hover(grip),
                _ => Mark::None,
            };
            self.item(&painter, editor, project, track, item, rect, mark);
        }
        self.crossfades(&painter, &view, track, rect);
        self.live_take(&painter, editor, track.id, rect);
        self.solution(&painter, &view, index, rect);
        self.lines(&painter, editor, project, rect);
        self.item_name_field(ui, editor, track, rect);
    }

    /// Решение преподавателя на ленте дорожки: пунктиром рамки его элементов и кривые его
    /// фейдов. Рамка чуть выше элемента ученика: её видно и там, где края совпали.
    fn solution(&self, painter: &Painter, view: &TimeView, track: usize, lane: Rect) {
        let Some(ghost) = &self.ghost else {
            return;
        };
        let stroke = Stroke::new(1.5, theme::ghost());
        let seen = Rangef::new(lane.left() - 8.0, lane.right() + 8.0);
        let place = ItemPlace::on(lane.y_range());
        let frame = place.frame.expand(if place.low { 1.5 } else { 2.5 });
        // кривые фейдов идут там же, где у элемента ученика: их можно сравнить глазами
        let band = place.wave;
        for item in ghost.items.iter().filter(|item| item.track == track) {
            let (xa, xb) = (screen_x(lane, view, item.pos), screen_x(lane, view, item.end()));
            if xb < seen.min || xa > seen.max {
                continue;
            }
            dashes(painter, frame.min, xa, xb, seen, stroke);
            dashes(painter, frame.max, xa, xb, seen, stroke);
            for x in [xa, xb] {
                if seen.contains(x) {
                    dashed_vline(painter, x, frame, stroke);
                }
            }
            let curve = |from: Time, to: Time, rising: bool, shape: FadeShape| {
                // в точках от левого края ленты и без прижатия: по ним считается ход кривой
                let (fa, fb) = (view.x_of(from), view.x_of(to));
                let (sa, sb) = (
                    f64::from(seen.min - lane.left()),
                    f64::from(seen.max - lane.left()),
                );
                if fb - fa < 1.5 || fb < sa || fa > sb {
                    return;
                }
                // только видимая часть: на крупном масштабе фейд шире экрана во много раз
                let (va, vb) = (fa.max(sa), fb.min(sb));
                let steps = (((vb - va) / 4.0) as usize).clamp(2, 64);
                let points: Vec<Pos2> = (0..=steps)
                    .map(|k| {
                        let x = va + (vb - va) * k as f64 / steps as f64;
                        let u = (x - fa) / (fb - fa);
                        let gain = shape.gain(if rising { u } else { 1.0 - u }) as f32;
                        pos2(lane.left() + x as f32, band.max - gain * band.span())
                    })
                    .collect();
                painter.extend(Shape::dashed_line(&points, stroke, GHOST_DASH, GHOST_GAP));
            };
            if !item.fade_in.len.is_zero() {
                curve(item.pos, item.pos + item.fade_in.len, true, item.fade_in.shape);
            }
            if !item.fade_out.len.is_zero() {
                curve(
                    item.end() - item.fade_out.len,
                    item.end(),
                    false,
                    item.fade_out.shape,
                );
            }
            // подпись в полосе имени, посередине видимой части: имя элемента ученика стоит слева
            let (la, lb) = (xa.max(lane.left()), xb.min(lane.right()));
            let texts: &[&str] = if item.mapped {
                &["решение"]
            } else {
                &["решение: этой части записи на дорожке нет", "решение"]
            };
            for text in texts {
                let galley =
                    painter.layout_no_wrap(text.to_string(), FontId::proportional(10.5), theme::ghost());
                if lb - la < galley.size().x + 16.0 {
                    continue;
                }
                let center = pos2((la + lb) / 2.0, place.title.center());
                let tag = Rect::from_center_size(center, galley.size() + vec2(8.0, 2.0));
                painter.rect_filled(tag, 3.0, theme::window().gamma_multiply(0.85));
                painter.galley(tag.min + vec2(4.0, 1.0), galley, theme::ghost());
                break;
            }
        }
    }

    /// Меню элемента или его фейда.
    fn item_menu(&mut self, ui: &mut Ui, editor: &mut Editor, target: MenuOn) {
        let id = target.item();
        let Some(item) = editor.shown().item(id).cloned() else {
            // элемента больше нет (отмена, удаление клавишей): меню не о чем
            ui.close();
            return;
        };
        self.menu_shown = true;
        ui.set_min_width(190.0);
        let rising = match target {
            MenuOn::Item(_) => {
                self.item_menu_rows(ui, editor, &item);
                return;
            }
            MenuOn::FadeIn(_) => true,
            MenuOn::FadeOut(_) => false,
        };
        let fade = if rising { item.fade_in } else { item.fade_out };
        ui.label(
            RichText::new(if rising {
                "Форма фейда в начале"
            } else {
                "Форма фейда в конце"
            })
            .size(11.5)
            .color(theme::text_dim()),
        );
        for (shape, english) in FADE_SHAPES {
            if ui
                .radio(fade.shape == shape, shape.title())
                .on_hover_text(english)
                .clicked()
            {
                if fade.shape != shape {
                    editor.apply(if rising {
                        Action::SetFadeIn {
                            item: id,
                            len: fade.len,
                            shape,
                        }
                    } else {
                        Action::SetFadeOut {
                            item: id,
                            len: fade.len,
                            shape,
                        }
                    });
                }
                ui.close();
            }
        }
    }

    fn item_menu_rows(&mut self, ui: &mut Ui, editor: &mut Editor, item: &Item) {
        let id = item.id;
        ui.horizontal(|ui| {
            ui.label("Громкость");
            // у кнопок в меню фона нет, а число должно выглядеть полем, которое тянут и набирают
            let field = ui.ctx().global_style().visuals.widgets.inactive.weak_bg_fill;
            ui.visuals_mut().button_frame = true;
            ui.visuals_mut().widgets.inactive.weak_bg_fill = field;
            let mut gain = match self.item_gain {
                Some((held, value)) if held == id => value,
                _ => item.gain_db,
            };
            let response = ui
                .add(
                    DragValue::new(&mut gain)
                        .range(GAIN_RANGE)
                        .speed(0.1)
                        .custom_formatter(|value, _| format!("{} дБ", db_text(value as f32)))
                        .custom_parser(parse_db),
                )
                .on_hover_text("Громкость элемента. Потяните в сторону или щёлкните, чтобы ввести число");
            if response.changed() {
                self.item_gain = Some((id, gain));
                editor.preview(&Action::SetItemGain {
                    item: id,
                    gain_db: gain,
                });
            }
            let finished = response.drag_stopped()
                || response.lost_focus()
                || !(response.dragged() || response.has_focus());
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                // Escape закрывает меню и бросает число, которое не успели принять
                self.item_gain = None;
                editor.end_preview();
            } else if finished {
                self.commit_item_gain(editor);
            }
        });
        let mut mute = item.mute;
        if ui.checkbox(&mut mute, "Заглушить элемент").clicked() {
            editor.apply(Action::SetItemMute { item: id, mute });
            ui.close();
        }
        self.channels_menu(ui, editor, item);
        if ui
            .button("Нормализовать")
            .on_hover_text(
                "Громкость элемента станет такой, что его пик встанет на −1 дБFS. Несколько \
                 элементов сразу: выделите их, «Элемент» → «Нормализовать»",
            )
            .clicked()
        {
            // громкость, которую только что набрали в этом меню, записывается раньше
            self.commit_item_gain(editor);
            editor.click_item(id, false);
            editor.normalize(&[id]);
            ui.close();
        }
        if ui
            .add(Button::new("Переименовать элемент…").shortcut_text(os::keys("F2")))
            .clicked()
        {
            editor.click_item(id, false);
            self.name_item(editor, id);
            ui.close();
        }
        ui.separator();
        let at = editor.now();
        let under_cursor = item.pos < at && at < item.end();
        if ui
            .add_enabled(under_cursor, Button::new("Разрезать по курсору"))
            .on_disabled_hover_text("Разрез проходит по курсору: поставьте его на этот элемент")
            .clicked()
        {
            // пока меню открыто, выделение могли поменять клавишами: строки меню всё равно
            // относятся к его элементу
            editor.click_item(id, false);
            editor.split();
            ui.close();
        }
        let placed = item.pos == at;
        if ui
            .add_enabled(!placed, Button::new("Переместить элемент к курсору"))
            .on_hover_text("Элемент начнётся там, где стоит курсор")
            .on_disabled_hover_text("Элемент уже начинается у курсора")
            .clicked()
        {
            editor.click_item(id, false);
            editor.move_to_cursor();
            ui.close();
        }
        if ui.button("Удалить элемент").clicked() {
            editor.click_item(id, false);
            editor.delete(false);
            ui.close();
        }
    }

    /// Подменю «Режим каналов»: какие каналы записи звучат у элемента. У одноканальной записи
    /// выбирать нечего, и строка меню погашена.
    fn channels_menu(&mut self, ui: &mut Ui, editor: &mut Editor, item: &Item) {
        let stereo = editor
            .project()
            .source(item.source)
            .is_some_and(|source| source.channels > 1);
        if !stereo {
            ui.add_enabled(
                false,
                Button::new("Режим каналов").right_text(SubMenuButton::arrow_atom(None)),
            )
            .on_disabled_hover_text("Запись одноканальная: она и так звучит одинаково слева и справа");
            return;
        }
        ui.menu_button("Режим каналов", |ui| {
            for (mode, english) in CHANNEL_MODES {
                if ui
                    .radio(item.channels == mode, mode.title())
                    .on_hover_text(english)
                    .clicked()
                {
                    if item.channels != mode {
                        editor.apply(Action::SetItemChannels {
                            item: item.id,
                            channels: mode,
                        });
                    }
                    ui.close();
                }
            }
        });
    }

    /// Записать громкость элемента, которую набрали или накрутили в меню. Слышно её уже было:
    /// возвращать прежнюю перед записью незачем.
    fn commit_item_gain(&mut self, editor: &mut Editor) {
        let Some((id, value)) = self.item_gain.take() else {
            return;
        };
        match editor.project().item(id).map(|item| item.gain_db) {
            Some(recorded) if recorded != value => {
                editor.apply(Action::SetItemGain {
                    item: id,
                    gain_db: value,
                });
            }
            _ => editor.end_preview(),
        }
    }

    /// Жест над элементом или маркером, на который нажали: протяжка, отпускание, отмена.
    ///
    /// Где щелчок, а где протяжка, лента решает сама, по пути указателя: так медленный щелчок
    /// остаётся щелчком, а быстрый рывок, который уложился в один кадр, не теряется.
    ///
    /// `fresh` — нажали в этом же кадре.
    fn gesture(&mut self, ui: &Ui, editor: &mut Editor, fresh: bool) {
        // ряд дорожки под высотой `y`: выше первого — первая, ниже последнего — последняя
        let rows = &self.rows;
        let row_at = |y: f32| {
            rows.iter()
                .position(|row| y < row.bottom)
                .unwrap_or(rows.len().saturating_sub(1))
        };
        let Some(grab) = self.grab.as_mut() else {
            return;
        };
        let (pointer, down, released, free, escape, left) = ui.input(|i| {
            (
                i.pointer.interact_pos(),
                i.pointer.primary_down(),
                i.pointer.primary_released(),
                i.modifiers.alt,
                i.key_pressed(Key::Escape),
                window_left(i),
            )
        });
        // в кадр нажатия могло попасть и отпускание прежнего нажатия (двойной щелчок, пока окно
        // было занято): если кнопка к концу кадра нажата, это нажатие ещё не отпускали
        let released = released && !(fresh && down);
        // над чужим окном указателя не видно: элемент ждёт его там, куда его довели
        let pointer = pointer.unwrap_or(grab.last);
        grab.last = pointer;
        let lane = grab.lane;
        if grab.state == GrabState::Pressed && (pointer - grab.origin).length() > DRAG_START_PX {
            let begun = match grab.what {
                Grabbed::Item { item, grip, .. } => editor.begin_drag(item, grip, grab.at),
                Grabbed::Marker(marker) => editor.begin_marker_drag(marker, grab.at),
            };
            grab.state = if begun {
                GrabState::Dragging
            } else {
                GrabState::Cancelled
            };
        }
        if grab.state == GrabState::Dragging {
            if escape {
                editor.cancel_drag();
            }
            if editor.drag().is_none() {
                // жест бросили клавишей, или проект переменился под ним (отмена, разрез)
                grab.state = GrabState::Cancelled;
            } else {
                // на сколько дорожек указатель ушёл вниз от той, на которой нажали: под дорожкой
                // может стоять полоса её огибающей, поэтому дорожка ищется по рядам
                let lanes = match grab.what {
                    Grabbed::Item {
                        grip: Grip::Body,
                        track,
                        ..
                    } => match editor.shown().track_index(track) {
                        Some(from) if !rows.is_empty() => row_at(pointer.y) as i32 - from as i32,
                        _ => ((pointer.y - lane.top()) / (lane.height() + height::GAP)).floor() as i32,
                    },
                    _ => 0,
                };
                let snap = editor.snapping(free);
                editor.drag_to(time_under(lane, &editor.view, pointer), lanes, snap);
                ui.ctx().set_cursor_icon(match grab.what {
                    Grabbed::Item { grip: Grip::Body, .. } | Grabbed::Marker(_) => CursorIcon::Grabbing,
                    Grabbed::Item { .. } => CursorIcon::ResizeHorizontal,
                });
            }
        }
        if released {
            match (grab.state, grab.what) {
                // щелчок без протяжки: выделенным остаётся этот элемент, курсор встаёт под указатель
                (GrabState::Pressed, Grabbed::Item { item, collapse, .. }) => {
                    if collapse {
                        editor.click_item(item, false);
                    }
                    editor.set_cursor(editor.view.time_at((pointer.x - lane.left()) as f64));
                }
                // щелчок по флажку: курсор встаёт точно на маркер
                (GrabState::Pressed, Grabbed::Marker(marker)) => editor.go_to_marker(marker),
                (GrabState::Dragging, _) => editor.end_drag(),
                (GrabState::Cancelled, _) => {}
            }
            self.grab = None;
        } else if left {
            // правка записывается там, где она сейчас: дальше вести её нечему
            editor.end_drag();
            self.grab = None;
        }
    }

    /// Вертикальные линии поверх дорожки: маркеры, курсор, звучащее место.
    fn lines(&self, painter: &Painter, editor: &Editor, project: &Project, rect: Rect) {
        let view = editor.view;
        let visible = |x: f32| x >= rect.left() - 1.0 && x <= rect.right() + 1.0;
        self.listened_on_lane(painter, editor, rect);
        // выделение времени: лёгкая заливка поверх волны, чтобы её было видно сквозь неё
        if let Some((from, to)) = editor.time_selection() {
            let (x0, x1) = (screen_x(rect, &view, from), screen_x(rect, &view, to));
            if x1 >= rect.left() && x0 <= rect.right() {
                let band = Rect::from_x_y_ranges(x0.max(rect.left())..=x1.min(rect.right()), rect.y_range());
                painter.rect_filled(band, 0.0, theme::time_sel().gamma_multiply(0.16));
                for x in [x0, x1] {
                    if visible(x) {
                        painter.vline(
                            x,
                            rect.y_range(),
                            Stroke::new(1.0, theme::time_sel().gamma_multiply(0.7)),
                        );
                    }
                }
            }
        }
        for marker in &project.markers {
            let x = screen_x(rect, &view, marker.pos);
            if visible(x) {
                painter.vline(
                    x,
                    rect.y_range(),
                    Stroke::new(1.0, theme::marker().gamma_multiply(0.45)),
                );
            }
        }
        // решение преподавателя: его маркеры и концы его регионов
        if let Some(ghost) = &self.ghost {
            let stroke = Stroke::new(1.0, theme::ghost().gamma_multiply(0.8));
            let times = ghost
                .markers
                .iter()
                .flat_map(|marker| std::iter::once(marker.pos).chain(marker.end));
            for time in times {
                let x = screen_x(rect, &view, time);
                if visible(x) {
                    dashed_vline(painter, x, rect.y_range(), stroke);
                }
            }
        }
        let x = screen_x(rect, &view, editor.cursor());
        if visible(x) {
            painter.vline(x, rect.y_range(), Stroke::new(1.0, theme::cursor()));
        }
        // место, к которому прилип край, который сейчас тянут
        let snapped = editor
            .drag()
            .and_then(|drag| drag.snapped())
            .or(self.span.as_ref().and_then(|span| span.snapped));
        if let Some(snapped) = snapped {
            let x = screen_x(rect, &view, snapped);
            if visible(x) {
                painter.vline(x, rect.y_range(), Stroke::new(1.5, theme::accent()));
            }
        }
        if let Some(playhead) = editor.playhead() {
            let x = screen_x(rect, &view, playhead);
            if visible(x) {
                painter.vline(x, rect.y_range(), Stroke::new(1.5, theme::playhead()));
            }
        }
    }

    /// `mark` — за что элемент сейчас держат или возьмут: это место подсвечено.
    #[allow(clippy::too_many_arguments)]
    fn item(
        &mut self,
        painter: &Painter,
        editor: &Editor,
        project: &Project,
        track: &Track,
        item: &Item,
        lane: Rect,
        mark: Mark,
    ) {
        let view = editor.view;
        let width = lane.width() as f64;
        let (x0, x1) = (view.x_of(item.pos), view.x_of(item.end()));
        if x1 < 0.0 || x0 > width {
            return;
        }
        let left = lane.left() + x0.max(-8.0) as f32;
        let right = lane.left() + x1.min(width + 8.0) as f32;
        let place = ItemPlace::on(lane.y_range());
        let rect = Rect::from_x_y_ranges(left..=right.max(left + 1.0), place.frame);
        let selected = editor.is_selected(item.id);
        let silent = item.mute || track.mute;
        let (fill, title_fill) = match (silent, selected) {
            (true, _) => (theme::item_muted(), theme::item_muted()),
            (false, true) => (theme::item_selected(), theme::item_title_selected()),
            (false, false) => (theme::item(), theme::item_title()),
        };
        let edge = if selected {
            theme::item_edge_selected()
        } else {
            theme::item_edge()
        };
        painter.rect_filled(rect, 4.0, fill);
        let title = Rect::from_x_y_ranges(rect.x_range(), place.title);
        if !place.low {
            painter.rect_filled(
                title,
                CornerRadius {
                    nw: 4,
                    ne: 4,
                    sw: 0,
                    se: 0,
                },
                title_fill,
            );
        }
        // имя остаётся на виду, даже когда начало элемента ушло за левый край
        let from = title.left().max(lane.left());
        let ink = if silent { theme::text_dim() } else { theme::text() };
        let named = rect.width() > if place.low { LOW_TITLE_FROM } else { 20.0 };
        let caption =
            named.then(|| painter.layout_no_wrap(item_caption(item), FontId::proportional(11.0), ink));
        let write = |caption: Arc<Galley>| {
            let at = pos2(from + 6.0, title.center().y - caption.size().y / 2.0);
            let clip = title.shrink2(vec2(4.0, 0.0));
            painter.with_clip_rect(clip).galley(at, caption, ink);
        };
        let area = Rect::from_x_y_ranges(rect.x_range(), place.wave);
        let color = if silent {
            theme::wave_muted()
        } else {
            theme::wave()
        };
        if place.low {
            // имя лежит на волне: под ним плашка, а слова о записи встают правее неё
            let plate = caption
                .as_ref()
                .map_or(from, |caption| from + caption.size().x + 9.0);
            let words = Rect::from_x_y_ranges(plate..=rect.right(), place.wave);
            self.wave(painter, editor, project, item, (area, words), lane, color);
            self.fades(painter, &view, item, area, lane);
            if let Some(caption) = caption.filter(|caption| !caption.is_empty()) {
                let plate = title
                    .with_min_x(from + 2.0)
                    .with_max_x(plate.min(rect.right() - 2.0));
                painter.rect_filled(plate, 3.0, title_fill.gamma_multiply(0.86));
                write(caption);
            }
        } else {
            if let Some(caption) = caption {
                write(caption);
            }
            self.wave(painter, editor, project, item, (area, area), lane, color);
            self.fades(painter, &view, item, area, lane);
        }
        let stroke = Stroke::new(if selected { 1.5 } else { 1.0 }, edge);
        painter.rect_stroke(rect, 4.0, stroke, StrokeKind::Inside);

        let (grip, held) = match mark {
            Mark::None => return,
            Mark::Hover(grip) => (grip, false),
            Mark::Held(grip) => (grip, true),
        };
        let bright = Stroke::new(2.5, theme::text());
        match grip {
            // край, за который возьмут или уже тянут
            Grip::Start => {
                painter.vline(rect.left() + 1.0, rect.y_range(), bright);
            }
            Grip::End => {
                painter.vline(rect.right() - 1.0, rect.y_range(), bright);
            }
            // элемент несут: видно, который
            Grip::Body if held => {
                painter.rect_stroke(rect, 4.0, Stroke::new(2.0, theme::text()), StrokeKind::Inside);
            }
            _ => {}
        }
        // ручки фейдов видны под указателем и пока тянут одну из них; узкому элементу они ни к чему
        let fading = matches!(grip, Grip::FadeIn | Grip::FadeOut);
        if (held && !fading) || rect.width() < 4.0 * HANDLE_INSET {
            return;
        }
        // ручка — язычок под верхним краем элемента: имя элемента он не закрывает
        let (fade_in, fade_out) = fade_handles(&view, item, lane);
        for (center, handle) in [(fade_in, Grip::FadeIn), (fade_out, Grip::FadeOut)] {
            let (size, fill) = if grip == handle {
                (vec2(12.0, 6.0), theme::text())
            } else {
                (vec2(10.0, 5.0), theme::text_dim())
            };
            let tab = Rect::from_min_size(pos2(center.x - size.x / 2.0, rect.top()), size);
            let corners = CornerRadius {
                nw: 0,
                ne: 0,
                sw: 2,
                se: 2,
            };
            painter.rect_filled(tab, corners, fill);
        }
    }

    /// Затемнение над кривой фейда: видно, где и как звук нарастает и затухает.
    fn fades(&self, painter: &Painter, view: &TimeView, item: &Item, area: Rect, lane: Rect) {
        // на светлой теме тень мягче: светлый элемент и так виден
        let shade = Color32::from_black_alpha(if theme::is_light() { 55 } else { 110 });
        let draw = |from: Time, to: Time, rising: bool, shape: FadeShape| {
            let Some(curve) = fade_curve(view, lane, area.y_range(), from, to, rising, shape) else {
                return;
            };
            // над кривой волна затемнена: там звук тише
            let mut mesh = Mesh::default();
            for (k, point) in curve.iter().enumerate() {
                mesh.colored_vertex(pos2(point.x, area.top()), shade);
                mesh.colored_vertex(*point, shade);
                if k > 0 {
                    let i = (k as u32 - 1) * 2;
                    mesh.add_triangle(i, i + 1, i + 2);
                    mesh.add_triangle(i + 1, i + 3, i + 2);
                }
            }
            painter.add(Shape::mesh(mesh));
            painter.line(curve, fade_line());
        };
        if !item.fade_in.len.is_zero() {
            draw(item.pos, item.pos + item.fade_in.len, true, item.fade_in.shape);
        }
        if !item.fade_out.len.is_zero() {
            draw(
                item.end() - item.fade_out.len,
                item.end(),
                false,
                item.fade_out.shape,
            );
        }
    }

    /// Кроссфейды дорожки. Элемент, который начался раньше, нарисован под следующим, и его
    /// затухание закрыто: кривая затухания рисуется ещё раз поверх, и на стыке видны обе кривые.
    fn crossfades(&self, painter: &Painter, view: &TimeView, track: &Track, lane: Rect) {
        for (k, item) in track.items.iter().enumerate() {
            if item.fade_out.len.is_zero() {
                continue;
            }
            let from = item.end() - item.fade_out.len;
            let covered = track.items[k + 1..]
                .iter()
                .any(|next| next.pos < item.end() && next.end() > from);
            if !covered {
                continue;
            }
            let band = ItemPlace::on(lane.y_range()).wave;
            if let Some(curve) = fade_curve(view, lane, band, from, item.end(), false, item.fade_out.shape) {
                painter.line(curve, fade_line());
            }
        }
    }

    /// Прочитать кусок записи для крупного масштаба. Берётся с запасом в полэкрана с каждой
    /// стороны, чтобы при прокрутке не читать диск на каждом кадре.
    fn window(&mut self, source: SourceId, file: &WavFile, from: u64, to: u64) -> Option<&SampleWindow> {
        let fresh = self
            .samples
            .get(&source)
            .is_some_and(|w| w.from <= from && to <= w.to);
        if !fresh {
            let info = file.info();
            let margin = (to - from) / 2 + 16;
            let read_from = from.saturating_sub(margin);
            let read_to = (to + margin).min(info.frames);
            if read_to <= read_from {
                return None;
            }
            let channels = info.channels as usize;
            let mut data = vec![0.0f32; (read_to - read_from) as usize * channels];
            file.read(read_from, &mut data, &mut self.bytes).ok()?;
            self.samples.insert(
                source,
                SampleWindow {
                    from: read_from,
                    to: read_to,
                    channels,
                    data,
                },
            );
        }
        self.samples.get(&source)
    }

    /// Волна элемента на месте `area`. Если её ещё нет, на месте `words` словами написано почему.
    #[allow(clippy::too_many_arguments)]
    fn wave(
        &mut self,
        painter: &Painter,
        editor: &Editor,
        project: &Project,
        item: &Item,
        (area, words): (Rect, Rect),
        lane: Rect,
        color: Color32,
    ) {
        let Some(source) = project.source(item.source) else {
            return;
        };
        let note = |text: &str| {
            painter.with_clip_rect(words.intersect(lane)).text(
                pos2(words.left().max(lane.left()) + 8.0, words.center().y),
                Align2::LEFT_CENTER,
                text,
                FontId::proportional(11.5),
                theme::text_dim(),
            );
        };
        if let Some(why) = editor.missing(item.source) {
            note(&format!("запись не открылась: {why}"));
            return;
        }
        if let Some(share) = editor.preparing(item.source) {
            note(&format!("распаковываю запись: {:.0}%", share * 100.0));
            return;
        }
        if editor.spectrogram()
            && self.spectrum(
                painter,
                editor,
                &source.path,
                item,
                area,
                lane,
                color != theme::wave(),
            )
        {
            return;
        }
        let view = editor.view;
        let rate = source.sample_rate as f64;
        let lanes = wave_lanes(source.channels, item.channels);
        let shown_channels = lanes.len();
        let step = 1.0 / painter.pixels_per_point();
        let frames_per_column = rate / view.px_per_sec * step as f64;
        let x_from = area.left().max(lane.left());
        let x_to = area.right().min(lane.right());
        if x_to <= x_from || area.height() < 6.0 {
            return;
        }
        // кадр записи (дробный) под точкой экрана
        let item_x0 = lane.left() as f64 + view.x_of(item.pos);
        let offset = item.offset.as_secs_f64() * rate;
        let frame_at = |x: f32| (x as f64 - item_x0) / view.px_per_sec * rate + offset;
        let x_of_frame = |frame: f64| (item_x0 + (frame - offset) / rate * view.px_per_sec) as f32;
        // громкость элемента и фейды видны на волне так же, как слышны
        let gain = db_to_gain(item.gain_db);
        let len = item.len.as_secs_f64();
        let (fade_in, fade_out) = (item.fade_in.len.as_secs_f64(), item.fade_out.len.as_secs_f64());
        let envelope = |x: f32| -> f32 {
            let rel = (x as f64 - item_x0) / view.px_per_sec;
            let mut g = 1.0;
            if fade_in > 0.0 && rel < fade_in {
                g *= item.fade_in.shape.gain(rel / fade_in);
            }
            if fade_out > 0.0 && rel > len - fade_out {
                g *= item.fade_out.shape.gain((len - rel) / fade_out);
            }
            g as f32 * gain
        };
        let lane_height = area.height() / shown_channels as f32;
        let middle = |channel: usize| area.top() + lane_height * (channel as f32 + 0.5);
        let half = (lane_height / 2.0 - 1.0).max(1.0);

        let first_frame = frame_at(x_from).floor().max(0.0) as u64;
        let last_frame = (frame_at(x_to).ceil().max(0.0) as u64 + 2).min(source.frames);
        let peaks: Option<Arc<Peaks>> = match editor.wave_of(item.source) {
            Some(Wave::Ready(peaks)) => Some(peaks.clone()),
            _ => None,
        };
        let use_samples = frames_per_column < SAMPLES_BELOW.min(BASE as f64);
        if !use_samples && peaks.is_none() {
            match editor.wave_of(item.source) {
                Some(Wave::Building(progress)) => {
                    let percent = progress.load(std::sync::atomic::Ordering::Relaxed) / 10;
                    note(&format!("читаю запись: {percent}%"));
                }
                Some(Wave::Failed(why)) => note(&format!("запись не читается: {why}")),
                _ => {}
            }
            for channel in 0..shown_channels {
                painter.hline(
                    x_from..=x_to,
                    middle(channel),
                    Stroke::new(1.0, color.gamma_multiply(0.4)),
                );
            }
            return;
        }
        let window = if use_samples {
            let Some(file) = editor.file_of(item.source).cloned() else {
                return;
            };
            match self.window(item.source, &file, first_frame, last_frame) {
                Some(window) => Some(window),
                None => return,
            }
        } else {
            None
        };

        if frames_per_column < 1.0 {
            // крупнее сэмпла на столбец: ломаная через сэмплы, а совсем крупно — и сами точки
            let Some(window) = window else {
                return;
            };
            let px_per_frame = view.px_per_sec / rate;
            for (row, shown) in lanes.iter().enumerate() {
                let mut points = Vec::new();
                for frame in first_frame.saturating_sub(1)..last_frame {
                    let Some(sample) = shown.sample(window, frame) else {
                        continue;
                    };
                    let x = x_of_frame(frame as f64);
                    let y = middle(row) - (sample * envelope(x)).clamp(-1.0, 1.0) * half;
                    points.push(pos2(x, y));
                }
                if px_per_frame >= 5.0 {
                    for point in &points {
                        painter.circle_filled(*point, 2.0, color);
                    }
                }
                painter
                    .with_clip_rect(area.intersect(lane))
                    .line(points, Stroke::new(1.25, color));
            }
            return;
        }

        let columns = ((x_to - x_from) / step).ceil() as usize;
        let mut mesh = Mesh::default();
        mesh.reserve_vertices(columns * 4 * shown_channels);
        mesh.reserve_triangles(columns * 2 * shown_channels);
        // столбцы стоят на сетке точек экрана
        let x_start = (x_from / step).floor() * step;
        for (row, shown) in lanes.iter().enumerate() {
            let center = middle(row);
            for column in 0..=columns {
                let x = x_start + column as f32 * step;
                let (fa, fb) = (frame_at(x), frame_at(x + step));
                if fb <= 0.0 {
                    continue;
                }
                // кадр слева добавлен, чтобы соседние столбцы смыкались по высоте
                let from = (fa.floor().max(0.0) as u64).saturating_sub(1);
                let to = (fb.ceil().max(0.0) as u64).max(from + 1).min(source.frames);
                let range = shown.range(|channel| match (&window, &peaks) {
                    (Some(window), _) => window.range(channel.min(window.channels - 1), from, to),
                    (None, Some(peaks)) => peaks.range(channel, from, to),
                    (None, None) => MinMax::EMPTY,
                });
                if range.is_empty() {
                    continue;
                }
                let g = envelope(x + step * 0.5);
                let mut top = center - (range.max * g).clamp(-1.0, 1.0) * half;
                let mut bottom = center - (range.min * g).clamp(-1.0, 1.0) * half;
                if bottom - top < step {
                    // тишина тоже видна: линия в одну точку экрана
                    let mid = (top + bottom) * 0.5;
                    top = mid - step * 0.5;
                    bottom = mid + step * 0.5;
                }
                mesh.add_colored_rect(Rect::from_min_max(pos2(x, top), pos2(x + step, bottom)), color);
            }
        }
        painter
            .with_clip_rect(area.intersect(lane))
            .add(Shape::mesh(mesh));
    }

    /// Спектрограмма элемента вместо волны. `false` — её ещё нет: тогда рисуется волна, а в углу
    /// — сколько спектрограммы уже готово.
    #[allow(clippy::too_many_arguments)]
    fn spectrum(
        &mut self,
        painter: &Painter,
        editor: &Editor,
        path: &str,
        item: &Item,
        area: Rect,
        lane: Rect,
        dim: bool,
    ) -> bool {
        let clip = area.intersect(lane);
        let corner = |text: String| {
            painter.with_clip_rect(clip).text(
                pos2(clip.right() - 6.0, area.top() + 2.0),
                Align2::RIGHT_TOP,
                text,
                FontId::proportional(11.0),
                theme::text_dim(),
            );
        };
        let spectrum = match editor.spectrum_of(item.source) {
            Some(Spectrum::Ready(spectrum)) => spectrum.clone(),
            Some(Spectrum::Building(progress)) => {
                let percent = progress.load(std::sync::atomic::Ordering::Relaxed) / 10;
                corner(format!("спектрограмма: {percent}%"));
                return false;
            }
            Some(Spectrum::Failed(why)) => {
                corner(format!("спектрограмма не построилась: {why}"));
                return false;
            }
            None => return false,
        };
        if spectrum.columns() == 0 || clip.width() <= 0.0 || area.height() < 6.0 {
            return true;
        }
        let view = editor.view;
        let rate = f64::from(spectrum.rate());
        // столбцы мельче точки экрана берутся из слоя погрубее: в его столбце самое громкое из
        // четырёх, и узкий свист не пропадает между точками
        let per_point = rate / view.px_per_sec / spectrum.hop() as f64;
        let mut level = 0;
        while per_point / 4f64.powi(level as i32) > 2.0 && 4usize.pow(level as u32 + 1) < spectrum.columns() {
            level += 1;
        }
        let column_frames = spectrum.hop() as f64 * 4f64.powi(level as i32);
        let item_x0 = lane.left() as f64 + view.x_of(item.pos);
        let offset = item.offset.as_secs_f64() * rate;
        let x_of_column = |column: usize| {
            (item_x0 + (column as f64 * column_frames - offset) / rate * view.px_per_sec) as f32
        };
        let clipped = painter.with_clip_rect(clip);
        // заглушённый элемент виден тусклее, как и его волна
        let tint = if dim {
            Color32::from_gray(120)
        } else {
            Color32::WHITE
        };
        let whole = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        let rows = spectrum_rows(lane.y_range(), painter.ctx().pixels_per_point());
        for (first, count, texture) in self.spectrum_tiles(painter.ctx(), path, &spectrum, level, rows) {
            let (x0, x1) = (x_of_column(first), x_of_column(first + count));
            if x1 < clip.left() || x0 > clip.right() {
                continue;
            }
            clipped.image(
                texture,
                Rect::from_x_y_ranges(x0..=x1, area.y_range()),
                whole,
                tint,
            );
        }
        // шкала частот у левого края того, что видно
        let y_of = |hz: f64| area.bottom() - spectrum.share_of(hz) as f32 * area.height();
        if area.height() >= 40.0 && !ItemPlace::on(lane.y_range()).low {
            for (hz, label) in [(100.0, "100"), (1000.0, "1к"), (10_000.0, "10к")] {
                if hz >= spectrum.high() {
                    continue;
                }
                let y = y_of(hz);
                clipped.hline(
                    clip.left()..=clip.left() + 4.0,
                    y,
                    Stroke::new(1.0, theme::text_dim()),
                );
                clipped.text(
                    pos2(clip.left() + 6.0, y),
                    Align2::LEFT_CENTER,
                    label,
                    FontId::proportional(10.0),
                    theme::text_dim(),
                );
            }
        }
        // частота под указателем: по ней ищут звон
        if let Some(pointer) = painter
            .ctx()
            .pointer_hover_pos()
            .filter(|pos| clip.contains(*pos))
        {
            let share = f64::from((area.bottom() - pointer.y) / area.height());
            let text = hertz_text(spectrum.freq_at(share) as f32);
            // высота отмечена у краёв, а не линией поперёк: линия закрыла бы ту самую черту, на
            // которую указывают
            for edge in [clip.left()..=clip.left() + 8.0, clip.right() - 8.0..=clip.right()] {
                clipped.hline(edge, pointer.y, Stroke::new(1.0, theme::text()));
            }
            // подпись на тёмной подложке, чтобы читалась и над ярким, и у правого края
            let galley = painter.layout_no_wrap(text, FontId::proportional(12.0), theme::text());
            let size = galley.size();
            let mut at = pointer + vec2(12.0, -8.0 - size.y);
            if at.x + size.x > clip.right() - 4.0 {
                at.x = pointer.x - 12.0 - size.x;
            }
            clipped.rect_filled(Rect::from_min_size(at, size).expand(3.0), 3.0, theme::panel());
            clipped.galley(at, galley, theme::text());
        }
        true
    }

    /// Картинки слоя `level` спектрограммы записи `path`, в каждой `rows` строк: с какого столбца
    /// слоя, сколько столбцов, картинка. Снимаются, когда впервые нужны.
    fn spectrum_tiles(
        &mut self,
        ctx: &egui::Context,
        path: &str,
        spectrum: &Arc<Spectrogram>,
        level: usize,
        rows: usize,
    ) -> Vec<(usize, usize, TextureId)> {
        let fresh = self
            .spectra
            .get(path)
            .is_some_and(|tiles| Arc::ptr_eq(&tiles.of, spectrum));
        if !fresh {
            self.spectra.insert(
                path.to_string(),
                SpectrumTiles {
                    of: spectrum.clone(),
                    levels: HashMap::new(),
                },
            );
        }
        let Some(entry) = self.spectra.get_mut(path) else {
            return Vec::new();
        };
        // пока высоту дорожек меняют, годятся и картинки под прежнюю: берутся самые близкие
        let made = |entry: &SpectrumTiles| {
            let of_level = entry.levels.keys().filter(|(made, _)| *made == level);
            of_level
                .map(|(_, made)| *made)
                .min_by_key(|made| made.abs_diff(rows))
        };
        let rows = made(entry).filter(|_| self.stretching).unwrap_or(rows);
        let tiles = entry.levels.entry((level, rows)).or_insert_with(|| {
            let data = spectrum_level(spectrum, 4usize.pow(level as u32));
            let columns = data.len() / ROWS;
            let palette = spectrum_palette();
            (0..columns)
                .step_by(SPECTRUM_TILE)
                .map(|first| {
                    let count = SPECTRUM_TILE.min(columns - first);
                    let mut pixels = vec![Color32::BLACK; count * rows];
                    for x in 0..count {
                        let column = &data[(first + x) * ROWS..][..ROWS];
                        for row in 0..rows {
                            // в строке картинки самое громкое из её полос: в низкой полосе узкий
                            // свист не тускнеет между строками
                            let bands = row * ROWS / rows..((row + 1) * ROWS).div_ceil(rows);
                            let value = column[bands].iter().copied().max().unwrap_or(0);
                            // верхняя строка картинки — самые высокие частоты
                            pixels[(rows - 1 - row) * count + x] = palette[usize::from(value)];
                        }
                    }
                    let texture = ctx.load_texture(
                        format!("spectrum {path} {level} {rows} {first}"),
                        ColorImage::new([count, rows], pixels),
                        TextureOptions::LINEAR,
                    );
                    (first, count, texture)
                })
                .collect()
        });
        tiles
            .iter()
            .map(|(first, count, texture)| (*first, *count, texture.id()))
            .collect()
    }

    fn scrollbar(&mut self, ui: &mut Ui, editor: &mut Editor, project: &Project, rect: Rect) {
        let response = ui
            .interact(rect, ui.scope_id().with("hscroll"), Sense::click_and_drag())
            .on_hover_text_at_pointer(MOVE_HINT);
        response.widget_info(|| WidgetInfo::labeled(Role::ScrollBar, true, "Прокрутка ленты"));
        let width = rect.width().max(1.0) as f64;
        let view = editor.view;
        let visible = width / view.px_per_sec;
        // полоса охватывает проект с запасом и всё, что сейчас видно
        let total = (project.end().as_secs_f64() * 1.05)
            .max(view.left + visible)
            .max(1e-9);
        let thumb_width = (visible / total * width).clamp(24.0_f64.min(width), width);
        let thumb_left = (view.left / total * width).min(width - thumb_width);

        if let Some(pos) = response.interact_pointer_pos() {
            let x = (pos.x - rect.left()) as f64;
            if response.drag_started() || (response.is_pointer_button_down_on() && self.scroll_grab.is_none())
            {
                let inside = x >= thumb_left && x <= thumb_left + thumb_width;
                // щелчок мимо ползунка ставит его серединой под указатель
                self.scroll_grab = Some(if inside {
                    (x - thumb_left) as f32
                } else {
                    thumb_width as f32 / 2.0
                });
            }
            if let Some(grab) = self.scroll_grab {
                let wanted = (x - grab as f64).clamp(0.0, (width - thumb_width).max(0.0));
                editor.view.left = (wanted / width * total).max(0.0);
                self.note_playhead(editor);
            }
        }
        if !response.is_pointer_button_down_on() {
            self.scroll_grab = None;
        }

        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, theme::panel());
        painter.hline(
            rect.x_range(),
            rect.top() + 0.5,
            Stroke::new(1.0, theme::panel_edge()),
        );
        painter.rect_filled(rect.shrink2(vec2(2.0, 4.0)), 5.0, theme::well());
        let view = editor.view;
        let thumb_left = (view.left / total * width).min(width - thumb_width);
        let thumb = Rect::from_min_size(
            pos2(rect.left() + thumb_left as f32, rect.top() + 4.0),
            vec2(thumb_width as f32, rect.height() - 8.0),
        );
        let color = if response.is_pointer_button_down_on() {
            theme::text_dim()
        } else if response.hovered() {
            theme::text_faint()
        } else {
            theme::button()
        };
        // рамка, как у кнопок, — ради светлой темы: ползунок там белый на белой панели
        let edge = ui.visuals().widgets.inactive.bg_stroke;
        painter.rect(thumb, 5.0, color, edge, StrokeKind::Inside);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_region_flag_stands_after_the_marker_flags_it_would_cover() {
        let flag = |left: f32, width: f32| Rect::from_min_size(pos2(left, 2.0), vec2(width, 17.0));
        // регион начинается на маркере: его флажок сразу за флажком маркера
        assert_eq!(
            clear_of(flag(100.0, 60.0), &[flag(100.0, 90.0)]),
            flag(191.0, 60.0)
        );
        // за ним вплотную другой маркер: флажок региона уходит и за него
        assert_eq!(
            clear_of(flag(100.0, 60.0), &[flag(100.0, 90.0), flag(200.0, 40.0)]),
            flag(241.0, 60.0)
        );
        // маркеры в стороне флажок региона не двигают
        assert_eq!(
            clear_of(flag(100.0, 60.0), &[flag(20.0, 70.0), flag(170.0, 40.0)]),
            flag(100.0, 60.0)
        );
        assert_eq!(clear_of(flag(100.0, 60.0), &[]), flag(100.0, 60.0));
    }

    /// Полоса огибающей в 84 точки высотой: шкала от +12 до −24 дБ занимает 68 точек между
    /// отступами, 100 точек экрана на секунду.
    fn envelope_strip() -> (Rect, TimeView) {
        let rect = Rect::from_min_size(pos2(200.0, 100.0), vec2(1000.0, ENVELOPE_HEIGHT));
        let view = TimeView {
            px_per_sec: 100.0,
            left: 0.0,
        };
        (rect, view)
    }

    fn point(secs: f64, gain_db: f32) -> EnvPoint {
        EnvPoint {
            pos: Time::from_secs_f64(secs),
            gain_db,
        }
    }

    #[test]
    fn the_envelope_scale_runs_from_plus_twelve_at_the_top_to_minus_twenty_four_at_the_bottom() {
        let (rect, _) = envelope_strip();
        assert_eq!(envelope_y(rect, ENVELOPE_MAX_DB), rect.top() + ENVELOPE_PAD);
        assert_eq!(envelope_y(rect, ENVELOPE_MIN_DB), rect.bottom() - ENVELOPE_PAD);
        // 36 дБ на 68 точек: 0 дБ на трети шкалы сверху
        assert!((envelope_y(rect, 0.0) - (rect.top() + 8.0 + 68.0 / 3.0)).abs() < 1e-3);
        // за пределами шкалы громкость прижата к её краям
        assert_eq!(envelope_y(rect, 40.0), envelope_y(rect, ENVELOPE_MAX_DB));
        assert_eq!(envelope_y(rect, -90.0), envelope_y(rect, ENVELOPE_MIN_DB));
        // и обратно, с шагом в десятую долю децибела
        for db in [12.0, 6.0, 0.0, -3.5, -6.0, -12.0, -24.0] {
            assert_eq!(envelope_db_at(rect, envelope_y(rect, db)), db, "{db} дБ");
        }
        assert_eq!(envelope_db_at(rect, rect.top() - 50.0), ENVELOPE_MAX_DB);
        assert_eq!(envelope_db_at(rect, rect.bottom() + 50.0), ENVELOPE_MIN_DB);
        assert_eq!(envelope_db_at(rect, envelope_y(rect, -6.04)), -6.0);
        assert_eq!(scale_text(12.0), "+12");
        assert_eq!(scale_text(0.0), "0 дБ");
        assert_eq!(scale_text(-24.0), "−24");
        assert_eq!(point_text(&point(1.25, -6.0)), "−6,0 дБ на 0:01.250");
    }

    #[test]
    fn the_pointer_takes_the_nearest_point_within_reach() {
        let (rect, view) = envelope_strip();
        let points = [point(1.0, 0.0), point(1.08, 0.0), point(3.0, -12.0)];
        let at = |secs: f64, db: f32| pos2(rect.left() + (secs * 100.0) as f32, envelope_y(rect, db));
        assert_eq!(point_at(rect, &view, &points, at(1.0, 0.0)), Some(0));
        // две точки в восьми точках экрана друг от друга: берётся ближняя
        assert_eq!(point_at(rect, &view, &points, at(1.05, 0.0)), Some(1));
        assert_eq!(point_at(rect, &view, &points, at(1.03, 0.0)), Some(0));
        assert_eq!(
            point_at(rect, &view, &points, at(3.0, -12.0) + vec2(4.0, 4.0)),
            Some(2)
        );
        // дальше шести точек — мимо
        assert_eq!(
            point_at(rect, &view, &points, at(3.0, -12.0) + vec2(0.0, 6.5)),
            None
        );
        assert_eq!(point_at(rect, &view, &[], at(1.0, 0.0)), None);
    }

    #[test]
    fn a_new_point_near_the_line_lands_on_it_and_elsewhere_at_the_height_of_the_pointer() {
        let (rect, _) = envelope_strip();
        let points = [point(1.0, 0.0), point(2.0, -12.0)];
        let at = Time::from_secs_f64(1.5);
        let line = envelope_y(rect, -6.0);
        assert_eq!(new_point_db(rect, &points, at, pos2(0.0, line + 5.0)), -6.0);
        assert_eq!(new_point_db(rect, &points, at, pos2(0.0, line - 5.0)), -6.0);
        assert_eq!(
            new_point_db(rect, &points, at, pos2(0.0, envelope_y(rect, 3.0))),
            3.0
        );
        // без точек линия стоит на 0 дБ
        assert_eq!(
            new_point_db(rect, &[], at, pos2(0.0, envelope_y(rect, 0.0) + 3.0)),
            0.0
        );
    }

    #[test]
    fn the_envelope_line_goes_edge_to_edge_through_the_points_that_are_seen() {
        let (rect, view) = envelope_strip();
        // без точек — прямая на 0 дБ от края до края
        let zero = envelope_y(rect, 0.0);
        assert_eq!(
            envelope_line(rect, &view, &[]),
            [pos2(rect.left(), zero), pos2(rect.right(), zero)]
        );
        // на экране от 2 до 12 с; точки за краями не рисуются, а линия у краёв идёт так, как
        // огибающая звучит в этот момент
        let view = TimeView { left: 2.0, ..view };
        let points = [
            point(0.0, 0.0),
            point(4.0, -12.0),
            point(6.0, 0.0),
            point(16.0, -24.0),
        ];
        let line = envelope_line(rect, &view, &points);
        let at = |secs: f64, db: f32| pos2(rect.left() + ((secs - 2.0) * 100.0) as f32, envelope_y(rect, db));
        assert_eq!(line.len(), 4, "{line:?}");
        assert_eq!(line[0], pos2(rect.left(), envelope_y(rect, -6.0)));
        assert_eq!(&line[1..3], [at(4.0, -12.0), at(6.0, 0.0)]);
        assert_eq!(line[3], pos2(rect.right(), envelope_y(rect, -14.4)));
    }

    #[test]
    fn the_wave_shows_what_the_channel_mode_plays() {
        use Lane::{Both, Channel};
        for mode in Channels::ALL {
            assert_eq!(
                wave_lanes(1, mode),
                [Channel(0)],
                "одноканальная запись, {mode:?}"
            );
        }
        for (mode, lanes) in [
            (Channels::Stereo, &[Channel(0), Channel(1)][..]),
            (Channels::Reverse, &[Channel(1), Channel(0)]),
            (Channels::Mono, &[Both]),
            (Channels::MonoLeft, &[Channel(0)]),
            (Channels::MonoRight, &[Channel(1)]),
        ] {
            assert_eq!(wave_lanes(2, mode), lanes, "{mode:?}");
        }
        // сумма вполовину: размах между размахами каналов
        let range = |channel: usize| match channel {
            0 => MinMax { min: -0.8, max: 0.6 },
            _ => MinMax { min: -0.2, max: 0.0 },
        };
        assert_eq!(Both.range(range), MinMax { min: -0.5, max: 0.3 });
        assert_eq!(Channel(1).range(range), MinMax { min: -0.2, max: 0.0 });
        let silent = |channel: usize| if channel == 0 { MinMax::EMPTY } else { range(1) };
        assert!(Both.range(silent).is_empty());

        // крупно, по сэмплам: два кадра стерео и кадр одноканальной записи
        let stereo = SampleWindow {
            from: 10,
            to: 12,
            channels: 2,
            data: vec![0.5, -0.25, 0.1, 0.3],
        };
        assert_eq!(Both.sample(&stereo, 10), Some(0.125));
        assert_eq!(Channel(1).sample(&stereo, 11), Some(0.3));
        assert_eq!(Channel(0).sample(&stereo, 11), Some(0.1));
        assert_eq!(Both.sample(&stereo, 12), None, "за краем куска");
        let mono = SampleWindow {
            from: 0,
            to: 1,
            channels: 1,
            data: vec![0.4],
        };
        assert_eq!(Both.sample(&mono, 0), Some(0.4));
        assert_eq!(Channel(1).sample(&mono, 0), Some(0.4));
    }

    #[test]
    fn the_item_caption_names_the_channel_mode_and_the_volume() {
        let mut item: Item = serde_json::from_str(
            r#"{"id": 1, "source": 1, "name": "интервью", "pos": 0, "len": 1, "offset": 0}"#,
        )
        .unwrap();
        assert_eq!(item_caption(&item), "интервью");
        item.channels = Channels::MonoLeft;
        assert_eq!(item_caption(&item), "интервью  моно L");
        item.gain_db = -6.0;
        assert_eq!(item_caption(&item), "интервью  моно L  −6,0 дБ");
        item.channels = Channels::Stereo;
        assert_eq!(item_caption(&item), "интервью  −6,0 дБ");
        item.name.clear();
        assert_eq!(item_caption(&item), "−6,0 дБ");
    }

    #[test]
    fn the_pan_is_written_in_words() {
        assert_eq!(pan_text(0.0), "центр");
        assert_eq!(pan_text(0.4), "центр", "меньше процента — ещё центр");
        assert_eq!(pan_text(-30.0), "30% Л");
        assert_eq!(pan_text(12.5), "13% П");
        assert_eq!(pan_text(100.0), "100% П");
    }

    #[test]
    fn a_typed_pan_is_understood() {
        for (text, value) in [
            ("центр", 0.0),
            ("Ц", 0.0),
            ("30 л", -30.0),
            ("30% Л", -30.0),
            ("30L", -30.0),
            ("25,5 п", 25.5),
            ("40 R", 40.0),
            ("-30", -30.0),
            ("−30%", -30.0),
            ("15", 15.0),
        ] {
            assert_eq!(parse_pan(text), Some(value), "{text}");
        }
        for text in ["", "  ", "влево", "п", "30 x"] {
            assert_eq!(parse_pan(text), None, "{text}");
        }
    }
}
