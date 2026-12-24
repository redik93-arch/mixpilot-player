//! План номеров: как он собирается из слов ИИ и как правится.

mod common;

use common::{line_at, service, tenth};
use mixpilot_assistant::map::Map;
use mixpilot_assistant::plan::{Made, Plan};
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
    assert!((got - wanted).abs() <= 0.6, "{got:.2} вместо {wanted:.2}");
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
    for (number, (from, to)) in
        plan.numbers
            .iter()
            .zip([(5.0, 25.0), (27.6, 68.3), (94.6, 145.3), (149.8, 210.3)])
    {
        near(number.from(), from);
        near(number.to(), to);
    }
    assert_eq!(plan.numbers[3].performer, "Проповедник");
    let ids: Vec<u32> = plan.numbers.iter().map(|number| number.id).collect();
    assert_eq!(ids, [1, 2, 3, 4]);
    // ИИ видит план вместе со строками: по ним он называет новые края
    let told = plan.tell(&map);
    let line = told.lines().nth(3).expect("четыре номера");
    assert!(
        line.starts_with("4. Слово | О доброте | 02:30–03:30 | 01:0"),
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
        "Убрано, кроме пауз: Молитва строки 8–9 (00:26); Объявление строка 19 (00:20)"
    );
}

#[test]
fn what_is_left_out_is_named() {
    let map = service().map();
    let plan = planned(&map);
    let rest = plan.rest(&map);
    let named: Vec<&str> = rest.iter().map(|rest| rest.what.as_str()).collect();
    assert_eq!(named, ["Пауза", "Пауза", "Молитва", "Пауза", "Объявление"]);
    // вместе номера и убранное закрывают всю запись без дыр
    let mut spans: Vec<(f64, f64)> = rest.iter().map(|rest| (rest.span.from, rest.span.to)).collect();
    spans.extend(plan.numbers.iter().map(|number| (number.from(), number.to())));
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!((spans[0].0, tenth(spans[spans.len() - 1].1)), (0.0, 230.0));
    for pair in spans.windows(2) {
        assert!((pair[1].0 - pair[0].1).abs() < 0.06, "{pair:?}");
    }
    let words = plan.rest_in_words(&map);
    assert!(words.starts_with("молитва (00:2"), "{words}");
    assert!(
        words.contains("объявление (00:2") && words.contains("пауза × 3 (00:1"),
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
    assert!(
        (first.to() - second.from() - 0.5).abs() < 0.01,
        "{first:?} {second:?}"
    );
    assert_eq!(made.remarks.len(), 1, "{:?}", made.remarks);
    assert!(
        made.remarks[0].starts_with("номера 1 и 2 пересекались"),
        "{:?}",
        made.remarks
    );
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
    assert_eq!(left.to(), right.from());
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
    let pieces = |plan: &Plan| -> Vec<_> { plan.numbers.iter().map(|n| n.pieces.clone()).collect() };
    assert_eq!(pieces(&apart), pieces(&plan));

    // от ведущего осталось меньше четырёх секунд: делить нечего
    let few = json!([{"do": "set", "number": 1, "start_shift": 16.0, "end_shift": -1.0}]);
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
        refused(json!([{"do": "set", "number": 1, "start_shift": 19.5}])),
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
