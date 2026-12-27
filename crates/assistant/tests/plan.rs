//! План номеров: как он собирается из слов ИИ и как правится.

mod common;

use common::{line_at, service, tenth, Service};
use mixpilot_assistant::map::Map;
use mixpilot_assistant::plan::{Made, Number, Plan};
use serde_json::{json, Value};

/// План маленького служения: ведущий, песня, хор, проповедь. Молитва и объявление убраны.
fn said(map: &Map) -> Value {
    let line = |seconds| line_at(map, seconds);
    json!({
        "album": "Служение 1 января",
        "numbers": [
            {"kind": "ведущий", "from_line": line(6.0), "to_line": line(24.0),
             "first_words": "Добрый день", "last_words": "первую песню"},
            {"kind": "Общее пение", "title": "Тихо падает на землю", "from_line": line(30.0), "to_line": line(66.0)},
            {"kind": "Хор", "title": "Утро наступает", "from_line": line(97.0), "to_line": line(143.0)},
            {"kind": "Слово", "title": "О доброте", "performer": "Проповедник", "from_line": line(152.0),
             "to_line": line(208.0), "first_words": "Сегодня поговорим", "last_words": "хотел сказать"},
        ],
        "removed": [
            {"what": "молитва", "from_line": line(75.0), "to_line": line(89.0)},
            {"what": "объявление", "from_line": line(214.0), "to_line": line(221.0)},
        ],
    })
}

fn planned(map: &Map) -> Plan {
    let made = Plan::propose(map, &said(map)).expect("план принят");
    assert_eq!(
        (made.remarks.as_slice(), made.changes.as_slice()),
        (&[][..], &[][..])
    );
    made.plan
}

fn edit(map: &Map, plan: &Plan, changes: Value) -> Made {
    plan.edit(map, &json!({ "changes": changes }))
        .expect("правка принята")
}

fn labels(plan: &Plan) -> Vec<String> {
    plan.numbers.iter().map(|number| number.label()).collect()
}

fn near(got: f64, wanted: f64) {
    assert!((got - wanted).abs() <= 0.4, "{got:.2} вместо {wanted:.2}");
}

/// Первый и последний звук номера: между ними фейды громкость не трогают.
fn sound(number: &Number) -> (f64, f64) {
    (number.from() + number.fade_in, number.to() - number.fade_out)
}

#[test]
fn a_plan_is_made_of_lines_and_words() {
    let map = service().map();
    let plan = planned(&map);
    assert_eq!(
        labels(&plan),
        [
            "Ведущий",
            "Общее пение «Тихо падает на землю»",
            "Хор «Утро наступает»",
            "Слово «О доброте»"
        ]
    );
    assert_eq!(plan.album, "Служение 1 января");
    // вокруг звука — тишина под фейды: до чужого слова или пока фейд не кончился
    let edges = [
        ((4.0, 27.3), (5.0, 25.3)),
        ((27.0, 70.8), (28.0, 68.3)),
        ((94.0, 148.3), (95.0, 145.3)),
        ((149.0, 211.8), (150.0, 210.3)),
    ];
    for (number, ((from, to), (first, last))) in plan.numbers.iter().zip(edges) {
        near(number.from(), from);
        near(number.to(), to);
        near(sound(number).0, first);
        near(sound(number).1, last);
    }
    assert_eq!(plan.numbers[3].performer, "Проповедник");
    let ids: Vec<u32> = plan.numbers.iter().map(|number| number.id).collect();
    assert_eq!(ids, [1, 2, 3, 4]);
    // ИИ видит план вместе со строками: по ним он называет новые края
    let told = plan.tell(&map);
    let line = told.lines().nth(3).expect("четыре номера");
    assert!(
        line.starts_with("4. Слово | О доброте | 02:29–03:32 | 01:0"),
        "{line}"
    );
    let (from, to) = (line_at(&map, 152.0), line_at(&map, 208.0));
    assert!(
        line.ends_with(&format!("| Проповедник | строки {from}–{to}")),
        "{line}"
    );
    let rest = told.lines().last().expect("убранное");
    assert_eq!(
        rest,
        "Убрано, кроме пауз: Молитва строки 8–9 (00:23); Объявление строка 19 (00:18)"
    );
}

#[test]
fn what_is_left_out_is_named() {
    let map = service().map();
    let plan = planned(&map);
    let rest = plan.rest(&map);
    let named: Vec<&str> = rest.iter().map(|rest| rest.what.as_str()).collect();
    assert_eq!(named, ["Пауза", "Молитва", "Пауза", "Объявление"]);
    // вместе номера и убранное закрывают всю запись без дыр: заходят друг на друга только соседние
    // номера, и только в тишине между ними
    let mut spans: Vec<(f64, f64)> = rest.iter().map(|rest| (rest.span.from, rest.span.to)).collect();
    spans.extend(plan.numbers.iter().map(|number| (number.from(), number.to())));
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!((spans[0].0, tenth(spans[spans.len() - 1].1)), (0.0, 230.0));
    let over: Vec<f64> = spans
        .windows(2)
        .map(|pair| tenth(pair[0].1 - pair[1].0))
        .collect();
    let (host, song) = (&plan.numbers[0], &plan.numbers[1]);
    let shared = tenth(host.to() - song.from());
    assert_eq!(over, [0.0, shared, 0.0, 0.0, 0.0, 0.0, 0.0]);
    assert!(shared > 0.0 && host.to() < sound(song).0 && song.from() > sound(host).1);
    let words = plan.rest_in_words(&map);
    assert!(words.starts_with("молитва (00:2"), "{words}");
    assert!(
        words.contains("объявление (00:1") && words.contains("пауза × 2 (00:0"),
        "{words}"
    );
}

#[test]
fn a_plan_with_mistakes_is_sent_back_with_the_reason() {
    let map = service().map();
    let refused = |said: Value| Plan::propose(&map, &said).expect_err("такой план не принимается");
    assert_eq!(refused(json!({})), "в плане нет ни одного номера");
    let one = |number: Value| refused(json!({ "numbers": [number] }));
    assert_eq!(
        one(json!({"from_line": 1, "to_line": 2})),
        "номер 1: не назван вид (kind)"
    );
    assert_eq!(
        one(json!({"kind": "Хор"})),
        "номер 1: не названы строки from_line и to_line"
    );
    let last = map.lines().len();
    assert_eq!(
        one(json!({"kind": "Хор", "from_line": 1, "to_line": 999})),
        format!("номер 1: строки 999 нет, всего строк {last}")
    );
    assert_eq!(
        one(json!({"kind": "Хор", "from_line": 9, "to_line": 2})),
        "номер 1: to_line стоит раньше from_line"
    );
    assert_eq!(
        one(json!({"kind": "Хор", "from_line": "третья", "to_line": 2})),
        "номер 1: from_line должен быть номером строки"
    );
}

#[test]
fn numbers_said_as_text_are_understood() {
    let map = service().map();
    let line = |seconds| line_at(&map, seconds).to_string();
    let said =
        json!({"numbers": [{"kind": "хор", "title": null, "from_line": line(97.0), "to_line": line(143.0)}]});
    let plan = Plan::propose(&map, &said).expect("план принят").plan;
    assert_eq!(labels(&plan), ["Хор"]);
}

#[test]
fn numbers_that_run_into_each_other_are_separated() {
    let map = service().map();
    let line = |seconds| line_at(&map, seconds);
    let said = json!({"numbers": [
        {"kind": "Слово", "from_line": line(75.0), "to_line": line(208.0), "last_words": "хотел сказать"},
        {"kind": "Хор", "from_line": line(97.0), "to_line": line(143.0)},
    ]});
    let made = Plan::propose(&map, &said).expect("план принят");
    let [first, second] = made.plan.numbers.as_slice() else {
        panic!("номеров не два: {:?}", made.plan);
    };
    // хор начинается задолго до последних слов: в первом номере его нет
    near(first.to(), sound(second).0);
    assert_eq!(made.remarks.len(), 1, "{:?}", made.remarks);
    assert!(
        made.remarks[0].starts_with("номера 1 и 2 пересекались"),
        "{:?}",
        made.remarks
    );
}

#[test]
fn words_over_the_beginning_of_the_next_song_are_heard_to_the_end() {
    // вступление началось за полторы секунды до последнего слова ведущего
    let mut service = Service::new()
        .quiet(5.0)
        .speech(10.0, 0, "Теперь для нас споёт хор, послушаем внимательно.")
        .quiet(0.2)
        .music(12.0)
        .singing(30.0, "")
        .quiet(5.0)
        .hearing();
    for word in service.words.iter_mut().skip(5) {
        word.from += 1.5;
        word.to += 1.5;
    }
    let map = common::map_of(&service);
    let line = |seconds| line_at(&map, seconds);
    let said = json!({"numbers": [
        {"kind": "Ведущий", "from_line": line(6.0), "to_line": line(13.0),
         "first_words": "Теперь для нас", "last_words": "послушаем внимательно"},
        {"kind": "Хор", "from_line": line(22.0), "to_line": line(50.0)},
    ]});
    let made = Plan::propose(&map, &said).expect("план принят");
    let [host, choir] = made.plan.numbers.as_slice() else {
        panic!("номеров не два: {:?}", made.plan);
    };
    // ведущий договорил, и музыка под ним плавно ушла
    let spoken = service.words[6].to;
    assert!(host.to() > spoken && host.to() < spoken + 1.5, "{host:?}");
    near(sound(host).1, spoken);
    // а песня идёт с того же места: она уже играет, поэтому входит плавно
    near(choir.from(), spoken);
    assert!(choir.from() >= spoken && choir.fade_in == 1.0, "{choir:?}");
    assert!(made.remarks.is_empty(), "{:?}", made.remarks);
}

#[test]
fn words_that_were_not_said_there_are_remarked() {
    let map = service().map();
    let line = |seconds| line_at(&map, seconds);
    let said = json!({"numbers": [{
        "kind": "Слово", "from_line": line(152.0), "to_line": line(208.0),
        "first_words": "этого никто не говорил", "last_words": "хотел сказать",
    }]});
    let made = Plan::propose(&map, &said).expect("план принят");
    assert_eq!(made.remarks.len(), 1);
    assert!(
        made.remarks[0].contains("названные слова рядом не нашлись"),
        "{:?}",
        made.remarks
    );
}

#[test]
fn a_number_is_renamed_and_its_edges_are_moved() {
    let map = service().map();
    let plan = planned(&map);
    let made = edit(
        &map,
        &plan,
        json!([
            {"do": "set", "number": 3, "kind": "пение", "title": "Солнце над рекой", "performer": "Дуэт"},
            {"do": "set", "number": 4, "start_shift": -2, "end_shift": "1,5"},
        ]),
    );
    assert_eq!(
        made.changes,
        [
            "Номер 3: теперь «Пение», называется «Солнце над рекой», исполнитель Дуэт",
            "Номер 4: начало на 2 с раньше, конец на 1,5 с позже"
        ]
    );
    let (old, new) = (&plan.numbers[3], &made.plan.numbers[3]);
    assert_eq!(
        (tenth(old.from() - new.from()), tenth(new.to() - old.to())),
        (2.0, 1.5)
    );
    assert_eq!(
        made.plan.numbers[2].pieces, plan.numbers[2].pieces,
        "края номера 3 не трогали"
    );
    // прежний план цел: он нужен отмене
    assert_eq!(plan.numbers[2].kind, "Хор");
}

#[test]
fn a_moved_edge_leaves_the_sound_where_it_was() {
    let map = service().map();
    let plan = planned(&map);
    let moved = |changes: Value| edit(&map, &plan, json!([changes])).plan.numbers[2].clone();
    let old = &plan.numbers[2];
    // раньше на две секунды: фейд всё та же секунда, но начинается раньше
    let earlier = moved(json!({"do": "set", "number": 3, "start_shift": -2}));
    assert_eq!((earlier.fade_in, earlier.fade_out), (old.fade_in, old.fade_out));
    // позже на полсекунды: тишины перед первым звуком осталось меньше, фейд короче
    let later = moved(json!({"do": "set", "number": 3, "start_shift": 0.5}));
    assert_eq!(tenth(sound(&later).0 - sound(old).0), 0.0);
    assert_eq!(tenth(later.fade_in), 0.5);
    // а если край ушёл в сам звук, фейд совсем короткий
    let inside = moved(json!({"do": "set", "number": 3, "start_shift": 5, "end_shift": -4}));
    assert_eq!((tenth(inside.fade_in), tenth(inside.fade_out)), (0.3, 0.3));
}

#[test]
fn amen_is_in_the_number_unless_the_person_asked_to_leave_it_out() {
    let poem = "Тихо падает на землю первый белый снег";
    let map = Service::new()
        .quiet(5.0)
        .speech(10.0, 0, poem)
        .quiet(1.5)
        .speech(0.7, 1, "Аминь.")
        .quiet(5.0)
        .speech(10.0, 1, "Продолжим наше служение, друзья.")
        .quiet(5.0)
        .map();
    let line = |seconds| line_at(&map, seconds);
    let said = json!({"kind": "Стих", "from_line": line(7.0), "to_line": line(12.0),
        "first_words": "Тихо падает", "last_words": "первый белый снег"});
    let made = Plan::propose(&map, &json!({"numbers": [said.clone()]})).expect("план принят");
    near(sound(&made.plan.numbers[0]).1, 17.4);
    // ИИ узнаёт об этом сразу и человека не спрашивает
    assert!(
        made.remarks.len() == 1 && made.remarks[0].contains("«аминь»"),
        "{:?}",
        made.remarks
    );
    // человек попросил его убрать: хватает одного слова, где кончается номер, известно и так
    let without = json!([{"do": "set", "number": 1, "no_amen": true}]);
    let cut = edit(&map, &made.plan, without.clone());
    let number = &cut.plan.numbers[0];
    near(sound(number).1, 15.3);
    assert!(
        number.to() < 16.5,
        "«аминь» не звучит и в плавном уходе: {number:?}"
    );
    assert_eq!(number.from(), made.plan.numbers[0].from());
    assert_eq!(cut.changes, ["Номер 1: конец 00:16"]);
    assert!(cut.remarks.is_empty(), "{:?}", cut.remarks);
    // второй раз убирать нечего
    assert_eq!(
        cut.plan
            .edit(&map, &json!({ "changes": without }))
            .expect_err("«аминь» уже нет"),
        "правка 1: номер 1 кончается не на «аминь»"
    );
    // и сразу в плане можно попросить без него
    let mut said = said;
    said["no_amen"] = true.into();
    let plan = Plan::propose(&map, &json!({ "numbers": [said] }));
    let plan = plan.expect("план принят").plan;
    assert_eq!(plan.numbers[0].to(), number.to());
}

#[test]
fn an_edge_can_be_moved_to_words() {
    let map = service().map();
    let plan = planned(&map);
    let line = line_at(&map, 60.0);
    let made = edit(
        &map,
        &plan,
        json!([{"do": "set", "number": 1, "to_line": line_at(&map, 20.0), "last_words": "дорогие друзья"}]),
    );
    let number = &made.plan.numbers[0];
    assert!(number.to() < 15.0, "{number:?}");
    assert_eq!(number.from(), plan.numbers[0].from());
    assert!(line > 1);
}

#[test]
fn neighbours_are_merged_and_the_pause_between_them_goes() {
    let map = service().map();
    let plan = planned(&map);
    let made = edit(
        &map,
        &plan,
        json!([{"do": "merge", "numbers": [3, 2], "title": "Две песни"}]),
    );
    assert_eq!(made.changes, ["Номера 2 и 3 склеены"]);
    assert_eq!(
        labels(&made.plan),
        ["Ведущий", "Общее пение «Две песни»", "Слово «О доброте»"]
    );
    let joined = &made.plan.numbers[1];
    assert_eq!((joined.id, joined.pieces.len()), (2, 2));
    // молитва между песнями осталась убранной
    let rest = made.plan.rest(&map);
    assert!(rest.iter().any(|rest| rest.what == "Молитва"), "{rest:?}");
    let told = made.plan.tell(&map);
    let line = told.lines().nth(1).expect("склеенный номер");
    assert_eq!(
        (line.matches("строки ").count(), line.matches(" и ").count()),
        (2, 1),
        "{line}"
    );
}

#[test]
fn a_number_is_split_where_the_words_begin() {
    let map = service().map();
    let plan = planned(&map);
    let line = map
        .lines()
        .iter()
        .position(|line| line.from > 160.0 && line.from < 200.0)
        .expect("в проповеди есть вторая строка")
        + 1;
    let made = edit(
        &map,
        &plan,
        json!([{"do": "split", "number": 4, "at_line": line, "kind": "Стих", "title": "Доброе слово"}]),
    );
    assert_eq!(
        labels(&made.plan)[3..],
        ["Слово «О доброте»", "Стих «Доброе слово»"]
    );
    let (left, right) = (&made.plan.numbers[3], &made.plan.numbers[4]);
    assert_eq!((left.id, right.id), (4, 5));
    // звук делится на первом слове второй половины, а тишину перед ним получают обе
    near(left.to(), sound(right).0);
    assert!(
        right.from() < left.to() && right.fade_in == left.fade_out,
        "{left:?} {right:?}"
    );
    assert_eq!(
        (left.from(), right.to()),
        (plan.numbers[3].from(), plan.numbers[3].to())
    );
    assert_eq!(
        right.performer, "",
        "исполнителя второй половины никто не называл"
    );
    assert!(
        made.changes[0].starts_with("Номер 4 разделён на 0"),
        "{:?}",
        made.changes
    );
}

#[test]
fn a_split_leaves_out_what_was_left_out_and_never_makes_scraps() {
    let map = service().map();
    let plan = planned(&map);
    // две песни склеены, а молитва между ними убрана: разрез на молитве её не возвращает
    let joined = edit(&map, &plan, json!([{"do": "merge", "numbers": [2, 3]}])).plan;
    let prayer = json!({"do": "split", "number": 2, "at_line": line_at(&map, 75.0), "kind": "Хор",
        "first_words": "Давайте помолимся"});
    let apart = edit(&map, &joined, json!([prayer])).plan;
    let [_, song, choir, _] = apart.numbers.as_slice() else {
        panic!("номеров снова четыре: {:?}", labels(&apart));
    };
    near(sound(song).1, 68.3);
    near(sound(choir).0, 95.0);
    assert!(song.to() < 71.0 && choir.from() > 91.0, "{song:?} {choir:?}");

    // от ведущего осталось меньше четырёх секунд: делить нечего
    let few = json!([{"do": "set", "number": 1, "start_shift": 16.5, "end_shift": -3.0}]);
    let few = edit(&map, &plan, few).plan;
    let host = &few.numbers[0];
    let line = line_at(&map, 22.0);
    assert!(
        host.seconds() < 4.0 && host.from() < map.lines()[line - 1].from,
        "{host:?}"
    );
    let split =
        json!({"changes": [{"do": "split", "number": 1, "at_line": line, "first_words": "Споём первую"}]});
    assert_eq!(
        few.edit(&map, &split).expect_err("от номера остались бы обрывки"),
        "правка 1: половина номера 1 вышла бы короче 2 с"
    );
}

#[test]
fn a_number_goes_away_and_a_removed_piece_comes_back() {
    let map = service().map();
    let plan = planned(&map);
    let line = |seconds| line_at(&map, seconds);
    let made = edit(
        &map,
        &plan,
        json!([
            {"do": "remove", "number": 1, "what": "приветствие"},
            {"do": "add", "kind": "Молитва", "from_line": line(75.0), "to_line": line(89.0),
             "first_words": "давайте помолимся", "last_words": "аминь"},
            {"do": "set", "number": 4, "title": "Доброта"},
        ]),
    );
    // «4» — это место в списке до правок, а не после
    assert_eq!(
        labels(&made.plan),
        [
            "Общее пение «Тихо падает на землю»",
            "Молитва",
            "Хор «Утро наступает»",
            "Слово «Доброта»"
        ]
    );
    assert_eq!(made.changes[..2], ["Номер 1 убран", "Добавлен номер «Молитва»"]);
    let rest = made.plan.rest(&map);
    let named: Vec<&str> = rest.iter().map(|rest| rest.what.as_str()).collect();
    assert_eq!(named[0], "Приветствие");
    assert!(!named.contains(&"Молитва"), "{named:?}");
}

#[test]
fn an_edit_with_mistakes_changes_nothing_and_says_why() {
    let map = service().map();
    let plan = planned(&map);
    let refused = |changes: Value| {
        plan.edit(&map, &json!({ "changes": changes }))
            .expect_err("правка не принята")
    };
    assert_eq!(refused(json!([])), "нет ни одной правки (changes)");
    assert_eq!(
        refused(json!([{"do": "set", "number": 9, "title": "а"}])),
        "правка 1: номера 9 в плане нет, всего их 4"
    );
    assert_eq!(
        refused(json!([{"do": "remove", "number": 2}, {"do": "set", "number": 2, "title": "а"}])),
        "правка 2: номера 2 уже нет"
    );
    assert_eq!(
        refused(json!([{"do": "merge", "numbers": [2, 2]}])),
        "правка 1: для склейки нужны хотя бы два номера (numbers)"
    );
    assert_eq!(
        refused(json!([{"do": "fade"}])),
        "правка 1: незнакомая правка do = «fade»"
    );
    assert_eq!(
        refused(json!([{"do": "set", "number": 2}])),
        "правка 1: для номера 2 не названо ничего нового"
    );
    assert_eq!(
        refused(json!([{"do": "set", "number": 1, "start_shift": 21.5}])),
        "правка 1: номер 1 стал бы короче 2 с"
    );
    let all: Vec<Value> = (1..=4).map(|n| json!({"do": "remove", "number": n})).collect();
    assert_eq!(refused(json!(all)), "после правок не останется ни одного номера");
}

#[test]
fn a_plan_is_kept_in_a_file() {
    let map = service().map();
    let plan = planned(&map);
    let text = serde_json::to_string(&plan).expect("пишется");
    let back: Plan = serde_json::from_str(&text).expect("читается");
    assert_eq!(back, plan);
    // и правится дальше: новые номера не занимают чужие id
    let made = edit(
        &map,
        &back,
        json!([{"do": "add", "kind": "Музыка", "from_line": line_at(&map, 96.0), "to_line": line_at(&map, 96.0)}]),
    );
    let mut ids: Vec<u32> = made.plan.numbers.iter().map(|number| number.id).collect();
    ids.sort_unstable();
    assert_eq!(ids, [1, 2, 3, 4, 5]);
}

#[test]
fn a_plan_moves_together_with_the_recording() {
    let map = service().map();
    let plan = planned(&map);
    let later = plan.clone().shifted(12.5);
    let edges = |plan: &Plan| -> Vec<(f64, f64)> {
        let spans = plan
            .numbers
            .iter()
            .flat_map(|number| number.pieces.iter().copied());
        let spans = spans.chain(plan.notes.iter().map(|note| note.span));
        spans.map(|span| (span.from, span.to)).collect()
    };
    let (before, after) = (edges(&plan), edges(&later));
    assert_eq!(before.len(), after.len());
    for ((from, to), (new_from, new_to)) in before.into_iter().zip(after) {
        near(new_from, from + 12.5);
        near(new_to, to + 12.5);
    }
    // остальное прежнее, и обратно план приходит тем же
    assert_eq!(labels(&later), labels(&plan));
    assert_eq!(
        later.numbers[3].spoken_to,
        plan.numbers[3].spoken_to.map(|at| at + 12.5)
    );
    assert_eq!(edges(&later.shifted(-12.5)), edges(&plan));
}

#[test]
fn a_plan_named_anew_keeps_the_same_numbers() {
    let map = service().map();
    let before = planned(&map);
    let before = edit(
        &map,
        &before,
        json!([{"do": "split", "number": 4, "at_line": line_at(&map, 166.0)}]),
    )
    .plan;
    let ids = |plan: &Plan| -> Vec<u32> { plan.numbers.iter().map(|number| number.id).collect() };
    assert_eq!(ids(&before), [1, 2, 3, 4, 5]);
    // ИИ составил список заново: без ведущего, проповедь снова целая, а молитва теперь номер
    let mut again = said(&map);
    let numbers = again["numbers"].as_array_mut().unwrap();
    numbers[0] = json!({"kind": "Молитва", "from_line": line_at(&map, 75.0), "to_line": line_at(&map, 89.0)});
    let mut plan = Plan::propose(&map, &again).unwrap().plan;
    assert_eq!(ids(&plan), [2, 1, 3, 4]);
    plan.keep_ids(&before);
    assert_eq!(
        labels(&plan)[..2],
        ["Общее пение «Тихо падает на землю»", "Молитва"]
    );
    // песни остались собой, молитва новая, а проповедь — та из прежних половин, что длиннее
    assert_eq!(ids(&plan), [2, 6, 3, 5]);
}
