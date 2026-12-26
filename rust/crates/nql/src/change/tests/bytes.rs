//! What is written as bytes reads back as it was.

use super::super::bytes::{decode, encode, Reader, Writer, VERSION};
use super::super::random::{change, held, shape, Rng};
use super::super::{Change, Held, Key, Rows};
use crate::types::decimal::Decimal;
use crate::types::time::Timestamp;
use crate::types::value::{Object, TypeKind, TypeValue, Value};

fn values() -> Vec<Value> {
    let kind = TypeKind::List(std::sync::Arc::new(TypeValue {
        kind: TypeKind::Primitive(crate::types::element::PrimitiveType::new("int")),
        optional: true,
    }));
    let object = Object::from_pairs([("b", Value::Null), ("a", Value::Float(-0.0))]);
    vec![
        Value::Null,
        Value::Bool(true),
        Value::Int(i64::MIN),
        Value::Int(i64::MAX),
        Value::Float(f64::NAN),
        Value::Float(-0.0),
        Value::Float(f64::NEG_INFINITY),
        Value::Decimal(Decimal::from_parts(-12_300, 4).unwrap()),
        Value::Text("h\u{e9}\0".into()),
        Value::Bytes(vec![0, 255].into()),
        Value::Date(-1),
        Value::Timestamp(Timestamp {
            secs: -5,
            nanos: 999_999_999,
        }),
        Value::Struct(vec![Value::Int(1), Value::List(Vec::new())]),
        Value::Type(std::sync::Arc::new(TypeValue {
            kind,
            optional: false,
        })),
        Value::Object(std::sync::Arc::new(object)),
        Value::Error("no".into()),
    ]
}

fn again(held: &Held) -> Held {
    let bytes = encode(|w| w.held(held));
    decode(&bytes, Reader::held).expect("read back")
}

#[test]
fn values_read_back_exactly() {
    for value in values() {
        let held = Held::Value(value);
        assert_eq!(again(&held), held);
    }
}

#[test]
fn lists_keep_ids_and_places() {
    let row = |id: i64, place: i64| {
        let key = |n| Key::of_value(&Value::Int(n));
        (key(id), key(place), Held::Value(Value::Int(id)))
    };
    let rows = Held::List(Rows::from_keyed([row(7, 7), row(3, 9), row(5, 1)]));
    let held = Held::Struct(vec![rows, Held::List(Rows::new())].into());
    assert_eq!(again(&held), held);
}

#[test]
fn random_values_and_changes_read_back() {
    for seed in 0..2000 {
        let mut rng = Rng::new(seed);
        let shape = shape(&mut rng, 3);
        let value = held(&mut rng, &shape);
        assert_eq!(again(&value), value);
        if let Some(change) = change(&mut rng, &value, &shape) {
            let bytes = encode(|w| w.change(&change));
            assert_eq!(decode(&bytes, Reader::change), Some(change));
        }
    }
}

#[test]
fn other_bytes_are_refused() {
    let bytes = encode(|w| w.change(&Change::Set(Held::Value(Value::Int(300)))));
    for length in 0..bytes.len() {
        assert_eq!(decode(&bytes[..length], Reader::change), None);
    }
    let mut other = bytes.clone();
    other[0] = VERSION + 1;
    assert_eq!(decode(&other, Reader::change), None);
    let longer = [&bytes[..], &[0]].concat();
    assert_eq!(decode(&longer, Reader::change), None);
    let _ = Writer::default();
}
