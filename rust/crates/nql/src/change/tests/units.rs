//! Single cases: held values of types, what does not apply, and timing.

use std::time::Instant;

use super::*;
use crate::change::{apply, diff, Step};
use crate::types::cardinality::{Alignment, Minted};
use crate::types::element::{FieldDef, PrimitiveType};
use crate::types::order::Order;
use crate::types::ty::NqlType;

fn int_value(n: i64) -> Held {
    Held::Value(Value::Int(n))
}

#[test]
fn a_value_is_held_by_its_type() {
    let int = NqlType::primitive(&PrimitiveType::new("int"), false);
    let dynamic = NqlType::primitive(&PrimitiveType::new("dynamic"), false);
    let list = |item| NqlType::list(Alignment::minted(Minted::Rows), item, true);
    let row = NqlType::structure(
        vec![
            FieldDef::new("xs", list(int)),
            FieldDef::new("any", dynamic),
        ],
        true,
    );
    let ty = list(row);
    let array = Value::List(vec![Value::Int(1)]);
    let value = Value::List(vec![
        Value::Struct(vec![array.clone(), array.clone()]),
        Value::Struct(vec![Value::Null, Value::Null]),
        Value::Null,
    ]);
    let held = Held::new(value.clone(), &ty);
    assert_eq!(held.to_value(), value);
    let Held::List(rows) = &held else {
        panic!("a list")
    };
    let first = rows.get(&Key::index(0)).expect("a row");
    assert!(matches!(first.field(0), Held::List(_)));
    assert!(matches!(first.field(1), Held::Value(Value::List(_))));
    let last = rows.get(&Key::index(2)).expect("a row");
    assert!(last.field(0).is_null());
    assert!(!last.is_error());
}

#[test]
fn what_does_not_fit_says_where() {
    let row = Held::Struct(vec![int_value(1)].into());
    let rows = Held::List(Rows::from_items(vec![row]));
    let at = |id: usize, entry| ListChange::build(vec![(Key::index(id), entry)]).expect("an entry");
    let update = |change| Entry::Update {
        place: None,
        change: Some(change),
    };
    let insert = |place| Entry::Insert {
        place,
        value: int_value(2),
    };
    let set = Change::Set(int_value(2));
    let field = |index| Change::fields(vec![(index, set.clone())]).expect("a field");
    let cases = [
        (
            at(0, insert(None)),
            "an insert of an id that is there at [0]",
        ),
        (
            at(1, insert(Some(Key::index(0)))),
            "its place is taken at [1]",
        ),
        (at(5, Entry::Remove), "no element of this id at [5]"),
        (at(5, update(set.clone())), "no element of this id at [5]"),
        (at(0, update(field(3))), "no such field at [0].3"),
        (field(0), "a struct change of a non-struct"),
    ];
    for (change, wanted) in cases {
        let mismatch = apply(&rows, &change).expect_err(wanted);
        assert_eq!(mismatch.to_string(), wanted);
    }
    let mismatch = apply(&rows, &at(0, update(field(3)))).expect_err("no field");
    assert_eq!(mismatch.path, [Step::Id(Key::index(0)), Step::Field(3)]);
}

#[test]
fn sizes_and_empty_changes() {
    assert_eq!(Change::fields(Vec::new()), None);
    assert_eq!(Change::object(Vec::new()), None);
    let nothing = Entry::Update {
        place: None,
        change: None,
    };
    assert_eq!(ListChange::build(vec![(Key::index(0), nothing)]), None);
    let row = Held::Struct(vec![int_value(1), int_value(2)].into());
    let empty = Held::List(Rows::new());
    let one = Held::List(Rows::from_items(vec![row]));
    assert_eq!(diff(&empty, &one).map(|c| c.size()), Some(2));
    assert_eq!(diff(&one, &empty).map(|c| c.size()), Some(1));
}

fn shared<T: Send + Sync>() {}

#[test]
fn held_values_and_changes_cross_threads() {
    shared::<Held>();
    shared::<Change>();
    shared::<Key>();
}

#[test]
#[ignore = "a measurement: run with --release --ignored --nocapture"]
fn time_of_a_long_list() {
    let started = Instant::now();
    let items = (0..100_000)
        .map(|n| Held::Struct(vec![int_value(n), int_value(n)].into()))
        .collect();
    let list = Held::List(Rows::from_items(items));
    println!("building 100k rows: {:?}", started.elapsed());

    let change = |id: usize| {
        let field = Change::fields(vec![(1, Change::Set(int_value(-1)))]);
        let entry = Entry::Update {
            place: None,
            change: field,
        };
        ListChange::build(vec![(Key::index(id), entry)]).expect("an entry")
    };
    let started = Instant::now();
    let mut now = apply(&list, &change(0)).expect("applies");
    println!(
        "the first change, which makes it keyed: {:?}",
        started.elapsed()
    );
    let started = Instant::now();
    for n in 1..1000 {
        now = apply(&now, &change(n * 97)).expect("applies");
    }
    println!("999 more changes: {:?}", started.elapsed());

    let next = apply(&now, &change(50_000)).expect("applies");
    let started = Instant::now();
    let difference = diff(&now, &next).expect("one field");
    println!("the difference of one field: {:?}", started.elapsed());
    assert_eq!(difference.size(), 1);
}

#[test]
fn the_bytes_of_a_tuple_with_a_descending_part_are_a_key() {
    let by = Value::Struct(vec![Value::Int(3), Value::Null]);
    for part in [Value::Int(3), Value::Null, Value::Text("a".into()), by] {
        let part = Key::ordered(&part, &Order::Value, true);
        let inner = Key::tuple(&[Key::index(1), part.clone()]);
        let key = Key::tuple(&[part.clone(), inner, Key::index(1), part]);
        let read = Key::from_bytes(key.as_bytes()).unwrap_or_else(|| panic!("{key}"));
        assert_eq!(read.parts(), key.parts());
    }
}
