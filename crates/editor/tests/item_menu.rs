//! Меню правой кнопки на ленте: громкость элемента, заглушение, разрез, удаление и форма фейдов.

mod common;

use common::window::{
    add_recording, click, down, key, move_to, press, right_click, settle, stroke, type_text, up, window,
    window_with_recording, Window, CTRL,
};
use common::{scratch, secs, tone, RATE};
use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers, Pos2, Rect};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_editor_core::{Action, Channels, FadeShape, Item, ItemId, Time};

fn lane(harness: &Window) -> Rect {
    harness.get_by_label("Лента дорожки 1").rect()
}

/// Точка на ленте первой дорожки под моментом времени, посередине высоты элемента.
fn at(harness: &Window, time: Time) -> Pos2 {
    let lane = lane(harness);
    Pos2::new(
        lane.left() + harness.state().editor.view.x_of(time) as f32,
        lane.center().y,
    )
}

/// Правая кнопка на ленте под моментом времени.
fn right_click_at(harness: &mut Window, time: Time) {
    let pos = at(harness, time);
    right_click(harness, pos);
}

fn items(harness: &Window) -> Vec<Item> {
    harness.state().editor.project().tracks[0].items.clone()
}

fn recorded(harness: &Window, id: ItemId) -> Item {
    harness
        .state()
        .editor
        .project()
        .item(id)
        .expect("элемент в проекте")
        .clone()
}

fn shown(harness: &Window, id: ItemId) -> Item {
    harness
        .state()
        .editor
        .shown()
        .item(id)
        .expect("элемент на ленте")
        .clone()
}

fn selection(harness: &Window) -> Vec<ItemId> {
    harness.state().editor.selection().iter().copied().collect()
}

fn steps(harness: &Window) -> u64 {
    harness.state().editor.session().serial()
}

fn undo_label(harness: &Window) -> Option<&str> {
    harness.state().editor.session().undo_label()
}

fn menu_is_open(harness: &Window) -> bool {
    harness.query_by_label("Заглушить элемент").is_some()
}

fn fade_menu_is_open(harness: &Window) -> bool {
    harness.query_by_label("Плавная").is_some()
}

/// Поле громкости в меню элемента. Такое же поле есть в заголовке дорожки, слева от ленты.
fn gain_field(harness: &Window) -> Rect {
    let lane = lane(harness);
    let fields: Vec<Rect> = harness
        .get_all_by_role(Role::SpinButton)
        .map(|node| node.rect())
        .filter(|rect| rect.left() >= lane.left())
        .collect();
    assert_eq!(fields.len(), 1, "в меню одно поле громкости");
    fields[0]
}

#[test]
fn the_right_button_opens_the_item_menu_without_moving_anything() {
    let (mut harness, _) = window_with_recording("item-menu-open", 2.0, vec![]);
    harness.state_mut().editor.clear_selection();
    harness.state_mut().editor.set_cursor(secs(0.5));
    harness.run_steps(2);
    let id = items(&harness)[0].id;
    let before = steps(&harness);
    assert!(!menu_is_open(&harness));

    right_click_at(&mut harness, secs(1.2));

    assert!(menu_is_open(&harness));
    for row in ["Громкость", "Разрезать по курсору", "Удалить элемент"]
    {
        assert!(harness.query_by_label(row).is_some(), "в меню есть «{row}»");
    }
    assert!(
        !fade_menu_is_open(&harness),
        "у элемента без фейдов меню формы нет"
    );
    let editor = &harness.state().editor;
    assert_eq!(editor.cursor(), secs(0.5), "курсор остался на месте");
    assert_eq!(selection(&harness), [id], "элемент под указателем выделен");
    assert!(editor.drag().is_none());
    assert_eq!(steps(&harness), before, "само меню проект не меняет");

    // щелчок мимо меню закрывает его
    let ruler = harness.get_by_label("Линейка времени").rect();
    press(
        &mut harness,
        Pos2::new(ruler.right() - 30.0, ruler.bottom() - 6.0),
        Modifiers::NONE,
    );
    harness.run_steps(2);
    assert!(!menu_is_open(&harness));
    assert_eq!(steps(&harness), before);
}

#[test]
fn the_volume_of_an_item_is_typed_or_dragged_in_its_menu() {
    let (mut harness, _) = window_with_recording("item-menu-gain", 2.0, vec![]);
    let id = items(&harness)[0].id;
    let before = steps(&harness);
    right_click_at(&mut harness, secs(1.0));

    // число набирают: пока оно набирается, клавиши пишут текст, а не командуют редактором
    let field = gain_field(&harness).center();
    press(&mut harness, field, Modifiers::NONE);
    stroke(&mut harness, CTRL, Key::A, "");
    type_text(&mut harness, "-4,5");
    assert_eq!(shown(&harness, id).gain_db, -4.5, "набранное уже слышно");
    assert_eq!(recorded(&harness, id).gain_db, 0.0, "но ещё не записано");
    assert_eq!(steps(&harness), before);
    key(&mut harness, Modifiers::NONE, Key::Enter);
    assert_eq!(recorded(&harness, id).gain_db, -4.5);
    assert_eq!(steps(&harness), before + 1);
    assert_eq!(undo_label(&harness), Some("Громкость элемента"));
    assert!(
        menu_is_open(&harness),
        "меню осталось: громкость можно поправить ещё"
    );
    assert_eq!(
        selection(&harness),
        [id],
        "Ctrl+A выделил текст в поле, а не элементы"
    );

    // число тянут в сторону: звук меняется на ходу, в историю попадает один шаг
    let field = gain_field(&harness).center();
    down(&mut harness, field, Modifiers::NONE);
    move_to(&mut harness, field + egui::vec2(15.0, 0.0));
    move_to(&mut harness, field + egui::vec2(30.0, 0.0));
    let dragged = shown(&harness, id).gain_db;
    assert!(dragged > -4.5, "громкость выросла: {dragged}");
    assert_eq!(recorded(&harness, id).gain_db, -4.5);
    up(&mut harness, field + egui::vec2(30.0, 0.0));
    assert_eq!(recorded(&harness, id).gain_db, dragged);
    assert_eq!(steps(&harness), before + 2);

    // отмена возвращает по шагу
    key(&mut harness, Modifiers::NONE, Key::Escape);
    harness.run_steps(2);
    key(&mut harness, CTRL, Key::Z);
    assert_eq!(recorded(&harness, id).gain_db, -4.5);
    key(&mut harness, CTRL, Key::Z);
    assert_eq!(recorded(&harness, id).gain_db, 0.0);
}

#[test]
fn a_volume_typed_but_not_confirmed_is_kept_when_the_menu_closes() {
    let (mut harness, _) = window_with_recording("item-menu-gain-close", 2.0, vec![]);
    let id = items(&harness)[0].id;
    let before = steps(&harness);
    right_click_at(&mut harness, secs(1.0));
    let field = gain_field(&harness).center();
    press(&mut harness, field, Modifiers::NONE);
    stroke(&mut harness, CTRL, Key::A, "");
    type_text(&mut harness, "-3");
    assert_eq!(recorded(&harness, id).gain_db, 0.0);

    // щёлкнули мимо меню, не нажав Enter
    let ruler = harness.get_by_label("Линейка времени").rect();
    press(
        &mut harness,
        Pos2::new(ruler.right() - 30.0, ruler.bottom() - 6.0),
        Modifiers::NONE,
    );
    harness.run_steps(3);

    assert!(!menu_is_open(&harness));
    assert_eq!(recorded(&harness, id).gain_db, -3.0, "набранное записано");
    assert_eq!(shown(&harness, id).gain_db, -3.0);
    assert_eq!(steps(&harness), before + 1);
}

#[test]
fn escape_closes_the_menu_and_drops_a_volume_that_was_not_confirmed() {
    let (mut harness, _) = window_with_recording("item-menu-gain-escape", 2.0, vec![]);
    let id = items(&harness)[0].id;
    let before = steps(&harness);
    right_click_at(&mut harness, secs(1.0));
    let field = gain_field(&harness).center();
    press(&mut harness, field, Modifiers::NONE);
    stroke(&mut harness, CTRL, Key::A, "");
    type_text(&mut harness, "-3");
    assert_eq!(shown(&harness, id).gain_db, -3.0);

    key(&mut harness, Modifiers::NONE, Key::Escape);
    harness.run_steps(2);

    assert!(!menu_is_open(&harness));
    assert_eq!(
        shown(&harness, id).gain_db,
        0.0,
        "на ленте и в звуке прежняя громкость"
    );
    assert_eq!(recorded(&harness, id).gain_db, 0.0);
    assert_eq!(steps(&harness), before, "в истории ничего не появилось");

    // а принятое клавишей Enter число Escape уже не трогает
    right_click_at(&mut harness, secs(1.0));
    let field = gain_field(&harness).center();
    press(&mut harness, field, Modifiers::NONE);
    stroke(&mut harness, CTRL, Key::A, "");
    type_text(&mut harness, "-2");
    key(&mut harness, Modifiers::NONE, Key::Enter);
    key(&mut harness, Modifiers::NONE, Key::Escape);
    harness.run_steps(2);
    assert!(!menu_is_open(&harness));
    assert_eq!(recorded(&harness, id).gain_db, -2.0);
    assert_eq!(steps(&harness), before + 1);
}

#[test]
fn whatever_closes_the_menu_the_volume_on_screen_is_the_volume_in_the_project() {
    let (mut harness, _) = window_with_recording("item-menu-gain-gone", 2.0, vec![]);
    let id = items(&harness)[0].id;
    let before = steps(&harness);
    right_click_at(&mut harness, secs(1.0));
    let field = gain_field(&harness).center();
    press(&mut harness, field, Modifiers::NONE);
    stroke(&mut harness, CTRL, Key::A, "");
    type_text(&mut harness, "-3");
    assert_eq!(recorded(&harness, id).gain_db, 0.0);

    // меню закрыл не ученик, а само окно (так бывает, когда открывается другое меню)
    egui::Popup::close_all(&harness.ctx);
    harness.run_steps(3);

    assert!(!menu_is_open(&harness));
    assert_eq!(shown(&harness, id).gain_db, -3.0);
    assert_eq!(recorded(&harness, id).gain_db, -3.0, "то, что слышно, записано");
    assert_eq!(steps(&harness), before + 1);
}

#[test]
fn the_menu_mutes_splits_and_deletes_the_item() {
    let (mut harness, _) = window_with_recording("item-menu-rows", 2.0, vec![]);
    let id = items(&harness)[0].id;
    harness.state_mut().editor.set_cursor(Time::ZERO);
    harness.run_steps(2);

    // курсор стоит на краю элемента: резать нечего
    right_click_at(&mut harness, secs(1.0));
    assert!(harness
        .get_by_role_and_label(Role::Button, "Разрезать по курсору")
        .accesskit_node()
        .is_disabled());
    click(&mut harness, "Заглушить элемент");
    assert!(recorded(&harness, id).mute);
    assert!(!menu_is_open(&harness), "меню закрылось");
    assert_eq!(undo_label(&harness), Some("Заглушить элемент"));

    // галочка в меню показывает, что элемент заглушён, и снимает заглушение
    right_click_at(&mut harness, secs(1.0));
    click(&mut harness, "Заглушить элемент");
    assert!(!recorded(&harness, id).mute);

    // разрез по курсору, который стоит внутри элемента
    harness.state_mut().editor.set_cursor(secs(0.8));
    harness.run_steps(2);
    right_click_at(&mut harness, secs(1.0));
    click(&mut harness, "Разрезать по курсору");
    let pieces = items(&harness);
    assert_eq!(pieces.len(), 2);
    assert_eq!(pieces[1].pos, secs(0.8));

    // «Удалить элемент» убирает тот, на котором открыли меню, а не тот, что был выделен
    harness.state_mut().editor.click_item(pieces[0].id, false);
    harness.run_steps(2);
    right_click_at(&mut harness, secs(1.5));
    assert_eq!(selection(&harness), [pieces[1].id]);
    click(&mut harness, "Удалить элемент");
    let left = items(&harness);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].id, pieces[0].id);

    // мимо элементов меню нет
    right_click_at(&mut harness, secs(1.5));
    assert!(!menu_is_open(&harness) && !fade_menu_is_open(&harness));
}

#[test]
fn the_menu_moves_its_item_to_the_cursor() {
    let (mut harness, _) = window_with_recording("item-menu-move", 2.0, vec![]);
    let id = items(&harness)[0].id;
    harness.state_mut().editor.set_cursor(Time::ZERO);
    harness.run_steps(2);

    // элемент и так начинается у курсора: переносить некуда
    right_click_at(&mut harness, secs(1.0));
    assert!(harness
        .get_by_role_and_label(Role::Button, "Переместить элемент к курсору")
        .accesskit_node()
        .is_disabled());
    harness.key_press(Key::Escape);
    harness.run_steps(2);

    // курсор правее начала: элемент встаёт к нему одним шагом отмены
    harness.state_mut().editor.set_cursor(secs(0.5));
    harness.run_steps(2);
    let before = steps(&harness);
    right_click_at(&mut harness, secs(1.0));
    click(&mut harness, "Переместить элемент к курсору");
    assert!(!menu_is_open(&harness), "меню закрылось");
    assert_eq!(recorded(&harness, id).pos, secs(0.5));
    assert_eq!(steps(&harness), before + 1);
    assert_eq!(undo_label(&harness), Some("Передвинуть"));
}

/// Сколько элементов на каждой дорожке.
fn counts(harness: &Window) -> Vec<usize> {
    let project = harness.state().editor.project();
    project.tracks.iter().map(|track| track.items.len()).collect()
}

#[test]
fn the_menu_belongs_to_one_item_whatever_else_is_selected() {
    let (mut harness, _) = window_with_recording("item-menu-own", 2.0, vec![]);
    harness.state_mut().editor.set_cursor(Time::ZERO);
    add_recording(&mut harness, "item-menu-own-second", 2.0);
    assert_eq!(counts(&harness), [1, 1], "две дорожки, записи одна под другой");
    let first = items(&harness)[0].id;
    let editor = &mut harness.state_mut().editor;
    editor.set_cursor(secs(0.8));
    editor.select_all();
    harness.run_steps(2);
    assert_eq!(selection(&harness).len(), 2);

    // правая кнопка на элементе первой дорожки: выделенным остаётся он один
    right_click_at(&mut harness, secs(1.5));
    assert_eq!(selection(&harness), [first]);

    // пока меню открыто, клавишами выделили всё: «Разрезать по курсору» режет только свой
    // элемент, хотя под курсором и выделены оба
    key(&mut harness, CTRL, Key::A);
    assert_eq!(selection(&harness).len(), 2);
    assert!(menu_is_open(&harness), "меню на месте");
    click(&mut harness, "Разрезать по курсору");
    assert_eq!(counts(&harness), [2, 1]);

    // и «Удалить элемент» убирает один, свой
    right_click_at(&mut harness, secs(1.5));
    key(&mut harness, CTRL, Key::A);
    assert_eq!(selection(&harness).len(), 3);
    click(&mut harness, "Удалить элемент");
    assert_eq!(counts(&harness), [1, 1]);
    assert_eq!(items(&harness)[0].id, first, "осталась левая половина");

    // и «Переместить элемент к курсору» двигает один, свой: второй остаётся на месте
    let second = harness.state().editor.project().tracks[1].items[0].clone();
    harness.state_mut().editor.set_cursor(secs(0.3));
    harness.run_steps(2);
    right_click_at(&mut harness, secs(0.5));
    key(&mut harness, CTRL, Key::A);
    assert_eq!(selection(&harness).len(), 2);
    click(&mut harness, "Переместить элемент к курсору");
    assert_eq!(recorded(&harness, first).pos, secs(0.3));
    assert_eq!(recorded(&harness, second.id).pos, second.pos);
}

#[test]
fn the_right_button_on_a_fade_chooses_its_shape() {
    let (mut harness, _) = window_with_recording("item-menu-fades", 2.0, vec![]);
    let id = items(&harness)[0].id;
    let editor = &mut harness.state_mut().editor;
    editor.apply(Action::SetFadeIn {
        item: id,
        len: secs(0.4),
        shape: FadeShape::Linear,
    });
    editor.apply(Action::SetFadeOut {
        item: id,
        len: secs(0.5),
        shape: FadeShape::Linear,
    });
    harness.run_steps(2);
    let before = steps(&harness);

    // правая кнопка на фейде в начале: его формы, нынешняя отмечена
    right_click_at(&mut harness, secs(0.2));
    assert!(harness.query_by_label("Форма фейда в начале").is_some());
    assert!(!menu_is_open(&harness), "это меню фейда, а не элемента");
    for name in ["Прямая", "Плавная", "Медленная", "Быстрая", "Равная мощность"]
    {
        assert!(
            harness.query_by_label(name).is_some(),
            "в меню есть форма «{name}»"
        );
    }
    click(&mut harness, "Плавная");
    let item = recorded(&harness, id);
    assert_eq!(item.fade_in.shape, FadeShape::Smooth);
    assert_eq!(item.fade_in.len, secs(0.4), "длина фейда прежняя");
    assert_eq!(item.fade_out.shape, FadeShape::Linear);
    assert_eq!(steps(&harness), before + 1);
    assert!(!fade_menu_is_open(&harness), "меню закрылось");

    // на фейде в конце — его формы
    right_click_at(&mut harness, secs(1.8));
    assert!(harness.query_by_label("Форма фейда в конце").is_some());
    click(&mut harness, "Быстрая");
    let item = recorded(&harness, id);
    assert_eq!(item.fade_out.shape, FadeShape::Fast);
    assert_eq!(item.fade_out.len, secs(0.5));
    assert_eq!(item.fade_in.shape, FadeShape::Smooth);
    assert_eq!(steps(&harness), before + 2);

    // та же форма ещё раз: проект не меняется, и редактор об этом молчит
    let said = harness.state().editor.notice().cloned();
    right_click_at(&mut harness, secs(1.8));
    click(&mut harness, "Быстрая");
    assert_eq!(steps(&harness), before + 2);
    assert_eq!(harness.state().editor.notice().cloned(), said);

    // посередине элемента — меню самого элемента
    right_click_at(&mut harness, secs(1.0));
    assert!(menu_is_open(&harness) && !fade_menu_is_open(&harness));
}

#[test]
fn a_fade_too_short_to_see_still_has_its_menu_at_the_edge() {
    let (mut harness, _) = window_with_recording("item-menu-short-fade", 2.0, vec![]);
    let id = items(&harness)[0].id;
    harness.state_mut().editor.apply(Action::SetFadeIn {
        item: id,
        len: Time::from_frames(48, RATE),
        shape: FadeShape::Linear,
    });
    harness.run_steps(2);
    let width = harness.state().editor.view.px_per_sec * 0.001;
    assert!(
        width < 2.0,
        "фейд в миллисекунду на экране уже двух точек: {width}"
    );

    // в десяти точках от левого края — меню фейда, дальше — меню элемента
    let edge = at(&harness, Time::ZERO);
    right_click(&mut harness, edge + egui::vec2(10.0, 0.0));
    assert!(harness.query_by_label("Форма фейда в начале").is_some());
    click(&mut harness, "Медленная");
    assert_eq!(recorded(&harness, id).fade_in.shape, FadeShape::Slow);

    right_click(&mut harness, edge + egui::vec2(40.0, 0.0));
    assert!(menu_is_open(&harness) && !fade_menu_is_open(&harness));
    // у правого края фейда нет: там тоже меню элемента
    let end = at(&harness, secs(2.0));
    right_click(&mut harness, end - egui::vec2(5.0, 0.0));
    assert!(menu_is_open(&harness) && !fade_menu_is_open(&harness));
}

/// Отмечен ли в подменю «Режим каналов» этот режим.
fn marked(harness: &Window, title: &str) -> bool {
    harness.get_by_label(title).accesskit_node().toggled() == Some(Toggled::True)
}

#[test]
fn the_menu_chooses_which_channels_of_the_recording_play() {
    let (mut harness, _) = window_with_recording("item-menu-channels", 2.0, vec![]);
    let id = items(&harness)[0].id;
    right_click_at(&mut harness, secs(1.0));
    click(&mut harness, "Режим каналов");
    assert!(marked(&harness, "Стерео"), "отмечен режим элемента");
    assert!(!marked(&harness, "Моно (левый)"));
    click(&mut harness, "Моно (левый)");
    assert_eq!(recorded(&harness, id).channels, Channels::MonoLeft);
    assert!(!menu_is_open(&harness), "меню закрылось вместе с подменю");
    assert_eq!(undo_label(&harness), Some("Режим каналов"));

    // тот же режим ещё раз: меню закрывается, шага отмены нет
    let before = steps(&harness);
    right_click_at(&mut harness, secs(1.0));
    click(&mut harness, "Режим каналов");
    assert!(marked(&harness, "Моно (левый)") && !marked(&harness, "Стерео"));
    click(&mut harness, "Моно (левый)");
    assert_eq!(steps(&harness), before);
    let said = harness.state().editor.notice().map(|notice| notice.text.clone());
    assert_ne!(
        said.as_deref(),
        Some("Ничего не изменилось"),
        "тот же режим выбран молча"
    );
    assert!(!menu_is_open(&harness));

    // каждый режим выбирается своей строкой, отмена возвращает прежний
    for mode in [
        Channels::MonoRight,
        Channels::Mono,
        Channels::Reverse,
        Channels::Stereo,
    ] {
        right_click_at(&mut harness, secs(1.0));
        click(&mut harness, "Режим каналов");
        click(&mut harness, mode.title());
        assert_eq!(recorded(&harness, id).channels, mode);
    }
    harness.state_mut().editor.undo();
    assert_eq!(recorded(&harness, id).channels, Channels::Reverse);
}

#[test]
fn a_one_channel_recording_has_no_channel_mode_to_choose() {
    let (mut harness, _) = window(vec![]);
    let dir = scratch("item-menu-channels-mono");
    let wav = dir.join("голос.wav");
    tone(&wav, RATE, 1, 2.0);
    assert_eq!(harness.state_mut().editor.import_files(&[wav]), 1);
    settle(&mut harness);
    let id = items(&harness)[0].id;
    right_click_at(&mut harness, secs(1.0));
    let entry = harness.get_by_label("Режим каналов");
    assert!(entry.accesskit_node().is_disabled());
    click(&mut harness, "Режим каналов");
    assert!(
        harness.query_by_label("Моно (левый)").is_none(),
        "подменю не открылось"
    );
    assert_eq!(recorded(&harness, id).channels, Channels::Stereo);
}
