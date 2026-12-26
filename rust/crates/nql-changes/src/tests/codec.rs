use std::sync::Arc;

use nql::change::random::{self, Rng};
use nql::change::{apply, Key};
use nql::package::prelude::*;
use nql::types::order::Order;
use nql_json::raw;

use crate::{decode, encode, types};

fn parsed(text: &str) -> raw::Raw {
    raw::parse(text, "a test", 1).unwrap_or_else(|e| panic!("{e}: {text}"))
}

/// The names a query can write without a session.
fn named(name: &str) -> nql::package::Result<NqlType> {
    Ok(primitive(&PrimitiveType::new(name)))
}

#[test]
fn values_and_changes_read_back() {
    for seed in 0..20_000 {
        let mut rng = Rng::new(seed);
        let shape = random::shape(&mut rng, 4);
        let ty = shape.ty();
        let written = types::write(&ty);
        let read = types::read(&written, &named).unwrap();
        assert_eq!(types::write(&read), written, "seed {seed}");

        let value = random::held(&mut rng, &shape);
        let mut out = String::new();
        encode::held(&mut out, &ty, &value);
        let back = decode::held(&read, &parsed(&out)).unwrap_or_else(|e| panic!("{e}: {out}"));
        assert_eq!(back, value, "seed {seed}: {out}");

        let Some(change) = random::change(&mut rng, &value, &shape) else {
            continue;
        };
        let mut out = String::new();
        encode::change(&mut out, &ty, &change);
        let decoded = decode::change(&read, &parsed(&out)).unwrap_or_else(|e| panic!("{e}: {out}"));
        let decoded = decoded.unwrap_or_else(|| panic!("seed {seed}: nothing in {out}"));
        let expected = apply(&value, &change).unwrap();
        let applied = apply(&back, &decoded).unwrap_or_else(|e| panic!("seed {seed}: {e}: {out}"));
        assert_eq!(applied, expected, "seed {seed}: {out}");
    }
}

fn any_value(rng: &mut Rng, depth: usize) -> Value {
    let kinds = if depth == 0 { 9 } else { 12 };
    match rng.below(kinds) {
        0 => Value::Null,
        1 => random::int(rng),
        2 => random::text(rng),
        3 => random::float(rng),
        4 => random::decimal(rng),
        5 => random::date(rng),
        6 => random::timestamp(rng),
        7 => random::bytes(rng),
        8 => Value::Bool(rng.one_in(2)),
        9 => Value::Struct(
            (0..rng.below(3))
                .map(|_| any_value(rng, depth - 1))
                .collect(),
        ),
        10 => Value::List(
            (0..rng.below(3))
                .map(|_| any_value(rng, depth - 1))
                .collect(),
        ),
        _ => super::object(&[("$a", any_value(rng, depth - 1))]),
    }
}

#[test]
fn keys_read_back_exactly() {
    for seed in 0..20_000 {
        let mut rng = Rng::new(seed);
        let values: Vec<Value> = (0..rng.below(4)).map(|_| any_value(&mut rng, 2)).collect();
        let mut key = Key::of(&values.iter().collect::<Vec<_>>());
        if rng.one_in(4) {
            key = Key::tuple(&[key.components().first().cloned().unwrap_or_default()]);
        }
        // A sort's place: descending components, which only their bytes give.
        if rng.one_in(3) {
            let by = any_value(&mut rng, 1);
            let order = Order::Listed(vec!["b".into(), "a".into()].into());
            let descending = Key::ordered(&by, &order, rng.one_in(2));
            key = descending.join(&key);
        }
        let mut out = String::new();
        encode::key(&mut out, &key);
        let back = decode::key(&parsed(&out)).unwrap_or_else(|e| panic!("{e}: {out}"));
        assert_eq!(back.as_bytes(), key.as_bytes(), "seed {seed}: {out}");
    }
}

#[test]
fn bytes_that_are_no_key() {
    for seed in 0..50_000 {
        let mut rng = Rng::new(seed);
        let bytes: Vec<u8> = (0..rng.below(12)).map(|_| rng.next() as u8).collect();
        if let Some(key) = Key::from_bytes(&bytes) {
            key.decode();
            key.len();
        }
    }
}

#[test]
fn types_with_names_that_are_no_words_and_enums() {
    let mood = PrimitiveType::of_package(
        "postgres",
        "mood",
        Domain::OneOf(vec!["so so".into(), "[\"]".into()].into()),
        Storage::Utf8,
    );
    let row = NqlType::structure(
        vec![
            field("order id", primitive(&PrimitiveType::new("int"))),
            field("a\"b", optional(primitive(&mood))),
        ],
        false,
    );
    let written = types::write(&list(row.clone()));
    assert_eq!(
        written,
        r#"list(struct("order id": int, "a\"b": postgres.mood["so so","[\"]"]?))"#
    );
    let read = types::read(&written, &named).unwrap();
    let element = read.kind.as_list().unwrap();
    assert_eq!(*element.item, row);
}

#[test]
fn names_that_are_no_words() {
    let of = |name: &str, domain: Domain| {
        primitive(&PrimitiveType::of_package(
            "postgres",
            name,
            domain,
            Storage::Utf8,
        ))
    };
    for name in ["my mood", "Mood-1", "a\"b", "a.b", "x(y"] {
        let mood = of(name, Domain::OneOf(vec!["a".into()].into()));
        // One only its database has, unknown to the reader.
        let other = of(name, Domain::Opaque(name.into()));
        for ty in [list(mood), list(optional(other))] {
            let written = types::write(&ty);
            let unknown = |_: &str| Err(PackageError::new("no such type"));
            let read = types::read(&written, &unknown).unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(types::write(&read), written);
            let item = |ty: &NqlType| ty.kind.as_list().map(|list| (*list.item).clone());
            assert_eq!(item(&read), item(&ty), "{written}");
        }
    }
}

#[test]
fn a_type_as_a_value_reads_back() {
    let ty = NqlType::structure(
        vec![
            field("a b", primitive(&PrimitiveType::new("int"))),
            field(
                "q\"",
                optional(list(primitive(&PrimitiveType::new("text")))),
            ),
        ],
        false,
    );
    let value = Value::Type(Arc::new(types::type_value(&ty)));
    let mut out = String::new();
    encode::dynamic(&mut out, &value);
    let back = decode::dynamic(&parsed(&out)).unwrap_or_else(|e| panic!("{e}: {out}"));
    assert_eq!(back, value);
}

#[test]
fn struct_keys_of_one_field_are_arrays() {
    let text = Value::Text("a".into());
    let written = |values: Vec<Value>| {
        let mut out = String::new();
        let key = Key::of_value(&Value::Struct(values));
        encode::key(&mut out, &key);
        assert_eq!(decode::key(&parsed(&out)).unwrap(), key, "{out}");
        out
    };
    assert_eq!(written(vec![text.clone()]), r#"["a"]"#);
    let list = Value::List(vec![Value::Int(1)]);
    assert_eq!(written(vec![list]), "[[1]]");
    let inner = Value::Struct(vec![text.clone()]);
    assert_eq!(written(vec![inner]), r#"[{"$struct":["a"]}]"#);
    let two = written(vec![text, Value::Int(1)]);
    assert_eq!(two, r#"{"$struct":["a",1]}"#);
    assert_eq!(written(Vec::new()), r#"{"$struct":[]}"#);
}
