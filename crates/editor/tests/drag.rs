//! Правки мышью без окна: жест начинают, ведут и заканчивают теми же командами, что и экран.
//! Масштаб везде 100 точек экрана на секунду: край или маркер прилипает к месту, до которого не
//! дальше 8 точек, то есть 0,08 с.

mod common;

use common::{editor, scratch, secs, tone, Card, RATE};
use mixpilot_editor::drag::{Grip, Held};
use mixpilot_editor::editor::{Editor, NoticeKind};
use mixpilot_editor_core::{Action, FadeShape, Item, ItemId, MarkerId, Time};

/// Редактор с двумя записями: первая длиной `first` секунд в начале первой дорожки, вторая
/// длиной `second` секунд на второй дорожке с момента `second_at`. Ничего не выделено.
fn tape(name: &str, first: f64, second: f64, second_at: f64) -> (Editor, Card, ItemId, ItemId) {
    let dir = scratch(name);
    let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
    tone(&a, RATE, 2, first);
    tone(&b, RATE, 1, second);
    let (mut editor, card) = editor();
    editor.import_files(&[a]);
    editor.set_cursor(secs(second_at));
    editor.import_files(&[b]);
    editor.set_cursor(Time::ZERO);
    editor.clear_selection();
    editor.view.left = 0.0;
    editor.view.px_per_sec = 100.0;
    let project = editor.project();
    let (a, b) = (project.tracks[0].items[0].id, project.tracks[1].items[0].id);
    (editor, card, a, b)
}

fn shown(editor: &Editor, id: ItemId) -> Item {
    editor.shown().item(id).expect("элемент на ленте").clone()
}

fn recorded(editor: &Editor, id: ItemId) -> Item {
    editor.project().item(id).expect("элемент в проекте").clone()
}

fn notice_of(editor: &Editor) -> (NoticeKind, String) {
    let notice = editor.notice().expect("редактор что-то сообщил");
    (notice.kind, notice.text.clone())
}

fn snapped(editor: &Editor) -> Option<Time> {
    editor.drag().expect("жест идёт").snapped()
}

fn changed(editor: &Editor) -> bool {
    editor.drag().expect("жест идёт").changed()
}

#[test]
fn an_edge_follows_the_pointer_and_one_step_is_recorded() {
    let (mut editor, _card, a, _) = tape("drag-trim", 4.0, 2.0, 6.0);
    let steps = editor.session().serial();

    // взяли правый край чуть левее него самого: край едет на столько же, на сколько указатель
    assert!(editor.begin_drag(a, Grip::End, secs(3.98)));
    assert_eq!(editor.drag().map(|d| d.held()), Some(Held::Item(a, Grip::End)));
    assert!(!changed(&editor), "пока указатель на месте, менять нечего");
    assert_eq!(
        editor.drag_readout().unwrap(),
        "Конец: 0:04.000 (+0,00 с), длина 4,00 с"
    );

    editor.drag_to(secs(2.98), 0, true);
    assert_eq!(
        shown(&editor, a).len,
        secs(3.0),
        "на экране и в звуке край уже новый"
    );
    assert_eq!(recorded(&editor, a).len, secs(4.0), "в проекте пока прежний");
    assert_eq!(editor.session().serial(), steps);
    assert!(changed(&editor));
    assert_eq!(
        editor.drag_readout().unwrap(),
        "Конец: 0:03.000 (−1,00 с), длина 3,00 с"
    );

    for at in [2.5, 1.0, 1.73] {
        editor.drag_to(secs(at), 0, true);
    }
    editor.end_drag();
    assert!(editor.drag().is_none());
    assert_eq!(recorded(&editor, a).len, secs(1.75));
    assert_eq!(editor.shown(), editor.project());
    assert_eq!(
        editor.session().serial(),
        steps + 1,
        "сколько бы край ни ездил, шаг один"
    );
    assert_eq!(editor.session().undo_label(), Some("Подрезать конец"));
    assert_eq!(
        notice_of(&editor),
        (NoticeKind::Info, "Конец: 0:01.750 (−2,25 с), длина 1,75 с".into())
    );
    editor.undo();
    assert_eq!(recorded(&editor, a).len, secs(4.0));

    // левый край: вместе с началом сдвигается и место в записи, звук остаётся на своём месте
    assert!(editor.begin_drag(a, Grip::Start, Time::ZERO));
    editor.drag_to(secs(1.25), 0, true);
    assert_eq!(
        editor.drag_readout().unwrap(),
        "Начало: 0:01.250 (+1,25 с), длина 2,75 с"
    );
    editor.end_drag();
    let item = recorded(&editor, a);
    assert_eq!(
        (item.pos, item.offset, item.len),
        (secs(1.25), secs(1.25), secs(2.75))
    );
    assert_eq!(editor.session().undo_label(), Some("Подрезать начало"));

    // дальше начала записи край не уходит
    assert!(editor.begin_drag(a, Grip::Start, secs(1.25)));
    editor.drag_to(secs(-3.0), 0, true);
    let item = shown(&editor, a);
    assert_eq!(
        (item.pos, item.offset, item.len),
        (Time::ZERO, Time::ZERO, secs(4.0))
    );
    editor.end_drag();

    // и дальше её конца тоже: край остался на месте, в истории ничего нового
    let steps = editor.session().serial();
    assert!(editor.begin_drag(a, Grip::End, secs(4.0)));
    editor.drag_to(secs(9.0), 0, true);
    assert!(!changed(&editor));
    assert_eq!(
        editor.drag_readout().unwrap(),
        "Конец: 0:04.000 (+0,00 с), длина 4,00 с"
    );
    editor.end_drag();
    assert_eq!(editor.session().serial(), steps);
}

#[test]
fn an_edge_sticks_to_the_cursor_markers_and_other_edges() {
    let (mut editor, _card, a, b) = tape("drag-snap", 4.0, 2.0, 6.0);
    editor.set_cursor(secs(2.5));
    editor.add_marker();
    editor.set_cursor(secs(1.0));

    assert!(editor.begin_drag(a, Grip::Start, Time::ZERO));
    // до курсора 5 точек экрана: край встаёт точно на него, экран рисует там линию
    editor.drag_to(secs(0.95), 0, true);
    assert_eq!(shown(&editor, a).pos, secs(1.0));
    assert_eq!(snapped(&editor), Some(secs(1.0)));
    editor.drag_to(secs(1.07), 0, true);
    assert_eq!(shown(&editor, a).pos, secs(1.0), "прилипает с обеих сторон");
    // до курсора 10 точек: край идёт за указателем
    editor.drag_to(secs(0.9), 0, true);
    assert_eq!(shown(&editor, a).pos, secs(0.9));
    assert_eq!(snapped(&editor), None);
    // маркер
    editor.drag_to(secs(2.47), 0, true);
    assert_eq!(shown(&editor, a).pos, secs(2.5));
    assert_eq!(snapped(&editor), Some(secs(2.5)));
    // с клавишей Alt экран просит не прилипать: край встаёт на ближайший сэмпл под указателем
    editor.drag_to(secs(2.47), 0, false);
    assert_eq!(shown(&editor, a).pos, secs(2.47));
    assert_eq!(snapped(&editor), None);
    editor.drag_to(Time::from_secs_f64(2.470_004), 0, false);
    assert_eq!(shown(&editor, a).pos, secs(2.47), "между сэмплами край не встаёт");
    editor.end_drag();

    // края других элементов: начало второго элемента прилипает к концу первого
    assert!(editor.begin_drag(b, Grip::Body, secs(7.0)));
    editor.drag_to(secs(5.03), 0, true);
    let item = shown(&editor, b);
    assert_eq!((item.pos, item.end()), (secs(4.0), secs(6.0)));
    assert_eq!(snapped(&editor), Some(secs(4.0)));
    editor.end_drag();
    assert_eq!(
        notice_of(&editor).1,
        "Начало: 0:04.000 (−2,00 с)",
        "итог жеста остаётся в строке состояния"
    );

    // начало проекта тоже место, к которому прилипают
    assert!(editor.begin_drag(a, Grip::Body, secs(3.0)));
    editor.drag_to(secs(0.56), 0, true);
    assert_eq!(shown(&editor, a).pos, Time::ZERO);
    assert_eq!(snapped(&editor), Some(Time::ZERO));
    editor.drag_to(secs(1.53), 0, true);
    editor.end_drag();
    let item = recorded(&editor, a);
    assert_eq!((item.pos, item.offset), (secs(1.0), secs(2.47)));
}

#[test]
fn a_snap_line_is_shown_only_where_the_edge_really_stands() {
    // запись 2 с, начало подрезано на секунду и элемент отодвинут: начало записи на ленте в 1,5 с
    let (mut editor, _card, a, _) = tape("drag-snap-honest", 2.0, 1.0, 8.0);
    assert!(editor.begin_drag(a, Grip::Start, Time::ZERO));
    editor.drag_to(secs(1.0), 0, false);
    editor.end_drag();
    assert!(editor.begin_drag(a, Grip::Body, secs(1.5)));
    editor.drag_to(secs(3.0), 0, false);
    editor.end_drag();
    let item = recorded(&editor, a);
    assert_eq!((item.pos, item.offset), (secs(2.5), secs(1.0)));

    // курсор левее начала записи, край тянут к нему: край останавливается на начале записи
    editor.set_cursor(secs(1.45));
    assert!(editor.begin_drag(a, Grip::Start, secs(2.5)));
    editor.drag_to(secs(1.43), 0, true);
    assert_eq!(shown(&editor, a).pos, secs(1.5));
    assert_eq!(snapped(&editor), None, "до курсора край не дошёл: линии там нет");
    editor.cancel_drag();
}

#[test]
fn moving_takes_the_selection_along_and_sticks_by_the_nearer_edge() {
    let (mut editor, _card, a, b) = tape("drag-move", 2.0, 1.0, 3.0);
    editor.set_cursor(secs(5.0));
    editor.add_marker();
    editor.set_cursor(secs(6.03));
    editor.select_all();
    let steps = editor.session().serial();

    // взяли второй элемент за середину: первый едет с ним
    assert!(editor.begin_drag(b, Grip::Body, secs(3.5)));
    editor.drag_to(secs(4.0), 0, true);
    assert_eq!(
        (shown(&editor, a).pos, shown(&editor, b).pos),
        (secs(0.5), secs(3.5))
    );
    assert_eq!(snapped(&editor), None);
    assert_eq!(editor.drag_readout().unwrap(), "Начало: 0:03.500 (+0,50 с)");

    // конец взятого элемента подошёл к маркеру: прилипает он, начало встаёт куда получится
    editor.drag_to(secs(4.47), 0, true);
    assert_eq!(
        (shown(&editor, a).pos, shown(&editor, b).end()),
        (secs(1.0), secs(5.0))
    );
    assert_eq!(snapped(&editor), Some(secs(5.0)));

    // рядом и маркер (у начала), и курсор (у конца): прилипает тот край, которому ближе
    editor.drag_to(secs(5.49), 0, true);
    assert_eq!(shown(&editor, b).pos, secs(5.0));
    assert_eq!(snapped(&editor), Some(secs(5.0)));
    editor.drag_to(secs(5.525), 0, true);
    assert_eq!(shown(&editor, b).end(), secs(6.03));
    assert_eq!(snapped(&editor), Some(secs(6.03)));

    // левее начала проекта группа не уходит: упёрся первый элемент, остановились оба
    editor.drag_to(secs(0.0), 0, true);
    assert!(!changed(&editor));
    assert_eq!(editor.shown(), editor.project());
    assert_eq!(editor.drag_readout().unwrap(), "Начало: 0:03.000 (+0,00 с)");

    editor.drag_to(secs(4.5), 0, true);
    editor.end_drag();
    assert_eq!(
        (recorded(&editor, a).pos, recorded(&editor, b).pos),
        (secs(1.0), secs(4.0))
    );
    assert_eq!(editor.session().serial(), steps + 1);
    assert_eq!(editor.session().undo_label(), Some("Передвинуть"));
    assert_eq!(notice_of(&editor).1, "Начало: 0:04.000 (+1,00 с)");
    assert_eq!(editor.selection().len(), 2, "выделение жест не трогает");
    editor.undo();
    assert_eq!(
        (recorded(&editor, a).pos, recorded(&editor, b).pos),
        (Time::ZERO, secs(3.0))
    );

    // взяли элемент, который не выделен: едет он один, выделенный стоит
    editor.click_item(b, false);
    assert!(editor.begin_drag(a, Grip::Body, secs(1.0)));
    editor.drag_to(secs(1.5), 0, false);
    assert_eq!(
        (shown(&editor, a).pos, shown(&editor, b).pos),
        (secs(0.5), secs(3.0))
    );
    // влево: «минус» в подписи настоящий, а не дефис
    editor.drag_to(secs(1.25), 0, false);
    editor.end_drag();
    assert!(editor.begin_drag(a, Grip::Body, secs(1.0)));
    editor.drag_to(secs(0.9), 0, false);
    assert_eq!(editor.drag_readout().unwrap(), "Начало: 0:00.150 (−0,10 с)");
    editor.cancel_drag();

    // за край элемент не едет, даже если выделен вместе с другими: край подрезается у него одного
    editor.select_all();
    assert!(editor.begin_drag(b, Grip::End, secs(4.0)));
    editor.drag_to(secs(3.5), 0, false);
    assert_eq!(
        (shown(&editor, a).pos, shown(&editor, b).len),
        (secs(0.25), secs(0.5))
    );
    editor.cancel_drag();
}

#[test]
fn an_item_moves_between_tracks_but_not_past_the_first_or_last() {
    let (mut editor, _card, a, b) = tape("drag-tracks", 2.0, 1.0, 3.0);
    let steps = editor.session().serial();

    assert!(editor.begin_drag(a, Grip::Body, secs(1.0)));
    // указатель ушёл на ленту ниже
    editor.drag_to(secs(1.0), 1, true);
    assert_eq!(editor.shown().find_item(a), Some((1, 0)));
    assert_eq!(editor.shown().find_item(b), Some((1, 1)));
    assert_eq!(
        editor.drag_readout().unwrap(),
        "Начало: 0:00.000 (+0,00 с), дорожка 2"
    );
    // ниже последней дорожки и выше первой элемент не уходит
    editor.drag_to(secs(1.0), 7, true);
    assert_eq!(editor.shown().find_item(a), Some((1, 0)));
    editor.drag_to(secs(1.0), -4, true);
    assert!(!changed(&editor), "элемент там же, где был");
    assert_eq!(editor.drag_readout().unwrap(), "Начало: 0:00.000 (+0,00 с)");

    // сразу и по времени, и на другую дорожку
    editor.drag_to(secs(1.25), 1, false);
    editor.end_drag();
    assert_eq!(editor.project().find_item(a), Some((1, 0)));
    assert_eq!(recorded(&editor, a).pos, secs(0.25));
    assert!(editor.project().tracks[0].items.is_empty());
    assert_eq!(editor.session().serial(), steps + 1);
    assert_eq!(notice_of(&editor).1, "Начало: 0:00.250 (+0,25 с), дорожка 2");
    editor.undo();
    assert_eq!(editor.project().find_item(a), Some((0, 0)));
    assert_eq!(recorded(&editor, a).pos, Time::ZERO);

    // элемент со второй дорожки поднимается на первую
    assert!(editor.begin_drag(b, Grip::Body, secs(3.5)));
    editor.drag_to(secs(3.5), -1, true);
    assert_eq!(editor.shown().find_item(b), Some((0, 1)));
    assert_eq!(
        editor.drag_readout().unwrap(),
        "Начало: 0:03.000 (+0,00 с), дорожка 1"
    );
    editor.cancel_drag();

    // выделены элементы на обеих дорожках: группе некуда сдвинуться ни вниз, ни вверх
    editor.select_all();
    assert!(editor.begin_drag(a, Grip::Body, secs(1.0)));
    editor.drag_to(secs(1.0), 1, true);
    assert!(!changed(&editor));
    editor.drag_to(secs(1.0), -1, true);
    assert!(!changed(&editor));
    editor.cancel_drag();
}

#[test]
fn fade_handles_set_the_fade_length() {
    let (mut editor, _card, a, _) = tape("drag-fades", 4.0, 1.0, 6.0);
    editor.set_cursor(secs(1.0));
    let steps = editor.session().serial();

    // ручка фейда в начале стоит в углу элемента: её тянут вправо
    assert!(editor.begin_drag(a, Grip::FadeIn, Time::ZERO));
    assert_eq!(editor.drag_readout().unwrap(), "Фейда в начале нет");
    editor.drag_to(secs(0.5), 0, false);
    assert_eq!(shown(&editor, a).fade_in.len, secs(0.5));
    assert_eq!(editor.drag_readout().unwrap(), "Фейд в начале: 0,50 с");
    // левее начала элемента фейда нет
    editor.drag_to(secs(-1.0), 0, false);
    assert!(!changed(&editor));
    assert_eq!(editor.drag_readout().unwrap(), "Фейда в начале нет");
    // конец фейда прилипает к курсору, как любой край
    editor.drag_to(secs(0.97), 0, true);
    assert_eq!(shown(&editor, a).fade_in.len, secs(1.0));
    assert_eq!(snapped(&editor), Some(secs(1.0)));
    editor.end_drag();
    assert_eq!(recorded(&editor, a).fade_in.len, secs(1.0));
    assert_eq!(editor.session().serial(), steps + 1);
    assert_eq!(editor.session().undo_label(), Some("Фейд в начале"));
    assert_eq!(notice_of(&editor).1, "Фейд в начале: 1,00 с");

    // фейд в конце: ручку тянут влево от правого края
    assert!(editor.begin_drag(a, Grip::FadeOut, secs(4.0)));
    editor.drag_to(secs(3.25), 0, false);
    assert_eq!(shown(&editor, a).fade_out.len, secs(0.75));
    assert_eq!(editor.drag_readout().unwrap(), "Фейд в конце: 0,75 с");
    editor.end_drag();
    assert_eq!(editor.session().undo_label(), Some("Фейд в конце"));

    // у готового фейда ручка стоит там, где он кончается: оттуда её и берут, а подпись говорит, на
    // сколько он стал короче
    assert!(editor.begin_drag(a, Grip::FadeIn, secs(1.0)));
    editor.drag_to(secs(0.4), 0, false);
    assert_eq!(shown(&editor, a).fade_in.len, secs(0.4));
    assert_eq!(editor.drag_readout().unwrap(), "Фейд в начале: 0,40 с (−0,60 с)");
    // фейды не налезают друг на друга: нарастание упирается в начало затухания
    editor.drag_to(secs(9.0), 0, false);
    assert_eq!(shown(&editor, a).fade_in.len, secs(3.25));
    editor.drag_to(secs(0.0), 0, false);
    assert_eq!(editor.drag_readout().unwrap(), "Фейда в начале нет");
    editor.end_drag();
    let item = recorded(&editor, a);
    assert_eq!((item.fade_in.len, item.fade_out.len), (Time::ZERO, secs(0.75)));

    // форму фейда жест не трогает: меняется только длина
    editor.apply(Action::SetFadeOut {
        item: a,
        len: secs(0.75),
        shape: FadeShape::EqualPower,
    });
    assert!(editor.begin_drag(a, Grip::FadeOut, secs(3.25)));
    editor.drag_to(secs(3.0), 0, false);
    let fade = shown(&editor, a).fade_out;
    assert_eq!((fade.len, fade.shape), (secs(1.0), FadeShape::EqualPower));
    editor.drag_to(secs(5.0), 0, false);
    assert_eq!(editor.drag_readout().unwrap(), "Фейда в конце нет");
    editor.end_drag();
    let fade = recorded(&editor, a).fade_out;
    assert_eq!((fade.len, fade.shape), (Time::ZERO, FadeShape::EqualPower));
}

#[test]
fn a_flag_carries_its_marker_and_sticks_like_an_edge() {
    // первый элемент лежит от 0 до 4 с, второй — на другой дорожке от 6 до 8 с
    let (mut editor, _card, a, _) = tape("drag-marker", 4.0, 2.0, 6.0);
    editor.set_cursor(secs(5.0));
    let other = editor.add_marker().expect("маркер встал");
    editor.set_cursor(secs(2.5));
    let marker = editor.add_marker().expect("маркер встал");
    editor.set_cursor(secs(1.0));
    let steps = editor.session().serial();
    let place = |editor: &Editor| editor.shown().marker(marker).expect("маркер на ленте").pos;
    let recorded_place = |editor: &Editor| editor.project().marker(marker).expect("маркер в проекте").pos;

    // флажок взяли правее самого маркера: маркер едет на столько же, на сколько указатель
    assert!(editor.begin_marker_drag(marker, secs(2.6)));
    assert_eq!(editor.drag().map(|d| d.held()), Some(Held::Marker(marker)));
    assert!(!changed(&editor), "пока указатель на месте, менять нечего");
    assert_eq!(editor.drag_readout().unwrap(), "Маркер: 0:02.500 (+0,00 с)");

    editor.drag_to(secs(3.3), 0, true);
    assert_eq!(place(&editor), secs(3.2), "на экране маркер уже на новом месте");
    assert_eq!(recorded_place(&editor), secs(2.5), "в проекте пока на прежнем");
    assert_eq!(editor.session().serial(), steps);
    assert!(changed(&editor));
    assert_eq!(snapped(&editor), None);
    assert_eq!(editor.drag_readout().unwrap(), "Маркер: 0:03.200 (+0,70 с)");
    // между кадрами маркер не встаёт
    editor.drag_to(secs(3.300_007), 0, true);
    assert_eq!(place(&editor), secs(3.2));

    // маркер прилипает к концу элемента, к курсору, к началу элемента на другой дорожке, к
    // другому маркеру и к началу проекта
    for (pointer, sticks_to) in [(4.05, 4.0), (1.16, 1.0), (6.03, 6.0), (5.17, 5.0), (0.15, 0.0)] {
        editor.drag_to(secs(pointer), 0, true);
        assert_eq!(place(&editor), secs(sticks_to), "указатель на {pointer} с");
        assert_eq!(snapped(&editor), Some(secs(sticks_to)));
    }
    // к месту, с которого его взяли, он не прилипает: это его собственное место, а не чужое
    editor.drag_to(secs(2.63), 0, true);
    assert_eq!(place(&editor), secs(2.53));
    assert_eq!(snapped(&editor), None);
    // с клавишей Alt маркер не прилипает ни к чему
    editor.drag_to(secs(4.05), 0, false);
    assert_eq!(place(&editor), secs(3.95));
    assert_eq!(snapped(&editor), None);

    // маркер проехал мимо соседнего: на ленте они по-прежнему идут по порядку
    editor.drag_to(secs(5.6), 0, true);
    let order: Vec<MarkerId> = editor.shown().markers.iter().map(|m| m.id).collect();
    assert_eq!(order, [other, marker]);
    // левее начала проекта маркеру некуда
    editor.drag_to(secs(-3.0), 0, false);
    assert_eq!(place(&editor), Time::ZERO);
    assert_eq!(editor.drag_readout().unwrap(), "Маркер: 0:00.000 (−2,50 с)");

    editor.drag_to(secs(3.6), 0, true);
    editor.end_drag();
    assert!(editor.drag().is_none());
    assert_eq!(recorded_place(&editor), secs(3.5));
    assert_eq!(editor.shown(), editor.project());
    assert_eq!(
        editor.session().serial(),
        steps + 1,
        "сколько бы маркер ни ездил, шаг один"
    );
    assert_eq!(editor.session().undo_label(), Some("Передвинуть маркер"));
    assert_eq!(
        notice_of(&editor),
        (NoticeKind::Info, "Маркер: 0:03.500 (+1,00 с)".into())
    );
    assert_eq!(editor.cursor(), secs(1.0), "курсор жест не двигает");
    editor.undo();
    assert_eq!(recorded_place(&editor), secs(2.5));

    // маркер увели и вернули на место: записывать нечего
    assert!(editor.begin_marker_drag(marker, secs(2.5)));
    editor.drag_to(secs(3.0), 0, true);
    editor.drag_to(secs(2.5), 0, true);
    assert!(!changed(&editor));
    editor.end_drag();
    assert_eq!(editor.session().serial(), steps);

    // у маркера с именем подпись называет его; брошенный жест возвращает маркер на место
    assert!(editor.rename_marker(marker, "начало"));
    let steps = editor.session().serial();
    assert!(editor.begin_marker_drag(marker, secs(2.5)));
    editor.drag_to(secs(3.0), 0, false);
    assert_eq!(
        editor.drag_readout().unwrap(),
        "Маркер «начало»: 0:03.000 (+0,50 с)"
    );
    editor.cancel_drag();
    assert_eq!(place(&editor), secs(2.5));
    assert_eq!(notice_of(&editor).1, "Правка мышью отменена");
    // новый жест поверх незаконченного бросает его так же
    assert!(editor.begin_marker_drag(marker, secs(2.5)));
    editor.drag_to(secs(3.0), 0, false);
    assert!(editor.begin_drag(a, Grip::End, secs(4.0)));
    assert_eq!(place(&editor), secs(2.5));
    editor.cancel_drag();
    assert_eq!(editor.session().serial(), steps);

    // регион едет целиком и прилипает своим началом; подпись зовёт его регионом
    let region = editor
        .apply(Action::AddRegion {
            from: secs(6.5),
            to: secs(7.5),
            name: "припев".into(),
        })
        .and_then(|outcome| outcome.marker)
        .expect("регион встал");
    assert!(editor.begin_marker_drag(region, secs(6.7)));
    editor.drag_to(secs(6.21), 0, true);
    let moved = editor.shown().marker(region).unwrap();
    assert_eq!((moved.pos, moved.end), (secs(6.0), Some(secs(7.0))));
    assert_eq!(snapped(&editor), Some(secs(6.0)));
    assert_eq!(
        editor.drag_readout().unwrap(),
        "Регион «припев»: 0:06.000 (−0,50 с)"
    );
    editor.cancel_drag();
    // к концу региона маркер прилипает так же, как к его началу
    assert!(editor.begin_marker_drag(marker, secs(2.5)));
    editor.drag_to(secs(7.54), 0, true);
    assert_eq!(place(&editor), secs(7.5));
    assert_eq!(snapped(&editor), Some(secs(7.5)));
    editor.cancel_drag();

    // маркера нет: жест не начинается
    assert!(!editor.begin_marker_drag(MarkerId(9_999), Time::ZERO));
    assert!(editor.drag().is_none());
}

#[test]
fn a_dropped_gesture_leaves_no_trace() {
    let (mut editor, _card, a, b) = tape("drag-cancel", 4.0, 1.0, 6.0);
    let before = editor.project().clone();
    let steps = editor.session().serial();

    // жест бросили клавишей Escape
    assert!(editor.begin_drag(a, Grip::End, secs(4.0)));
    editor.drag_to(secs(2.0), 0, true);
    assert_ne!(editor.shown(), &before);
    editor.cancel_drag();
    assert!(editor.drag().is_none());
    assert_eq!((editor.shown(), editor.project()), (&before, &before));
    assert_eq!(editor.session().serial(), steps);
    assert_eq!(
        notice_of(&editor),
        (NoticeKind::Info, "Правка мышью отменена".into())
    );

    // край увели и вернули на место: записывать нечего, сообщать не о чем
    editor.notify(NoticeKind::Info, "прежнее сообщение");
    assert!(editor.begin_drag(a, Grip::End, secs(4.0)));
    editor.drag_to(secs(2.0), 0, true);
    editor.drag_to(secs(4.0), 0, true);
    assert!(!changed(&editor));
    assert_eq!(editor.shown(), &before);
    editor.end_drag();
    assert_eq!(editor.session().serial(), steps);
    assert_eq!(notice_of(&editor).1, "прежнее сообщение");
    // и бросить такой жест тоже можно молча
    assert!(editor.begin_drag(a, Grip::End, secs(4.0)));
    editor.cancel_drag();
    assert_eq!(notice_of(&editor).1, "прежнее сообщение");

    // новый жест поверх незаконченного: прежний брошен
    assert!(editor.begin_drag(a, Grip::End, secs(4.0)));
    editor.drag_to(secs(2.0), 0, true);
    assert!(editor.begin_drag(b, Grip::Body, secs(6.5)));
    assert_eq!(editor.shown(), &before);
    editor.drag_to(secs(7.0), 0, false);
    editor.end_drag();
    assert_eq!(recorded(&editor, a).len, secs(4.0));
    assert_eq!(recorded(&editor, b).pos, secs(6.5));
    assert_eq!(editor.session().serial(), steps + 1);

    // элемента нет: жест не начинается
    assert!(!editor.begin_drag(ItemId(9_999), Grip::Body, Time::ZERO));
    assert!(editor.drag().is_none());
    // без жеста эти команды ничего не делают
    editor.drag_to(secs(1.0), 0, true);
    editor.end_drag();
    editor.cancel_drag();
    assert_eq!(editor.session().serial(), steps + 1);
    assert!(editor.drag_readout().is_none());

    // проект переменился под жестом (здесь отменой): жест брошен, отмена сработала как обычно
    assert!(editor.begin_drag(a, Grip::End, secs(4.0)));
    editor.drag_to(secs(2.0), 0, true);
    editor.undo();
    assert!(editor.drag().is_none());
    assert_eq!((editor.shown(), editor.project()), (&before, &before));
    editor.drag_to(secs(1.0), 0, true);
    editor.end_drag();
    assert_eq!(editor.project(), &before);
    assert_eq!(editor.session().serial(), steps);
}

#[test]
fn the_sound_follows_the_gesture() {
    let (mut editor, mut card, a, _) = tape("drag-sound", 2.0, 1.0, 0.0);
    // вторая запись мешала бы: проект должен кончаться вместе с первой
    let second = editor.project().tracks[1].items[0].id;
    editor.click_item(second, false);
    editor.delete(false);

    // край подрезан, жест ещё идёт: звук уже кончается на новом месте
    assert!(editor.begin_drag(a, Grip::End, secs(2.0)));
    editor.drag_to(secs(0.5), 0, false);
    editor.toggle_play();
    let played = card.play(editor.player(), 4 * RATE as usize);
    assert!(
        (24_000..24_000 + 2048).contains(&played),
        "звук кончился вместе с подрезанным элементом: {played}"
    );
    editor.tick();
    assert!(!editor.playing());

    // жест брошен: звук снова идёт до прежнего конца
    editor.cancel_drag();
    editor.go_start();
    editor.toggle_play();
    let played = card.play(editor.player(), 4 * RATE as usize);
    assert!((96_000..96_000 + 2048).contains(&played), "{played}");
    editor.tick();

    // жест закончен во время звука: звук не прерывается и не перескакивает
    editor.go_start();
    editor.toggle_play();
    assert_eq!(card.play(editor.player(), 4_800), 4_800);
    assert!(editor.begin_drag(a, Grip::FadeIn, Time::ZERO));
    editor.drag_to(secs(0.05), 0, false);
    assert_eq!(card.play(editor.player(), 4_800), 4_800);
    editor.end_drag();
    assert!(editor.playing());
    assert_eq!(card.play(editor.player(), 4_800), 4_800);
    assert_eq!(editor.playhead(), Some(secs(0.3)));
    assert_eq!(editor.player().state().underruns, 0);
}
