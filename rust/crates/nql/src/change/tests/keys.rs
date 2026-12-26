//! Keys order as values do, and are read back.

use std::cmp::Ordering;

use super::*;
use crate::types::order::{compare, Order};
use crate::types::value::{TypeKind, TypeValue, ValueKey};

const CASES: usize = 30_000;

fn date(rng: &mut Rng) -> Value {
    Value::Date((rng.next() as i32) >> rng.below(31))
}

fn bytes(rng: &mut Rng) -> Value {
    let bytes: Vec<u8> = (0..rng.below(5))
        .map(|_| *rng.pick(&[0, 1, 2, 0x7F, 0xFE, 0xFF]))
        .collect();
    Value::Bytes(bytes.into())
}

fn listed() -> Arc<[Arc<str>]> {
    ["new", "paid", "shipped", "a"].map(Arc::from).into()
}

type Generator = Box<dyn Fn(&mut Rng) -> Value>;

/// A generator of the values of each ordered type.
fn types() -> Vec<(&'static str, Order, Generator)> {
    let one_of = |rng: &mut Rng| match rng.below(6) {
        0 => Value::Text("unlisted".into()),
        n => Value::Text(listed()[n % 4].clone()),
    };
    let structs = |rng: &mut Rng| {
        let mut maybe = |value: Value| if rng.one_in(4) { Value::Null } else { value };
        let fields = [Value::Int(1), Value::Text("a".into()), Value::Float(0.5)];
        let mut fields: Vec<Value> = fields.into_iter().map(&mut maybe).collect();
        if rng.one_in(2) {
            fields[0] = int(rng);
        }
        if rng.one_in(2) {
            fields[1] = text(rng);
        }
        if rng.one_in(2) {
            fields[2] = float(rng);
        }
        Value::Struct(fields)
    };
    let fields = Order::Fields(vec![Order::Value, Order::Value, Order::Value]);
    vec![
        ("bool", Order::Value, Box::new(|r| Value::Bool(r.one_in(2)))),
        ("int", Order::Value, Box::new(int)),
        ("float", Order::Value, Box::new(float)),
        ("decimal", Order::Value, Box::new(decimal)),
        ("text", Order::Value, Box::new(text)),
        ("bytes", Order::Value, Box::new(bytes)),
        ("date", Order::Value, Box::new(date)),
        ("timestamp", Order::Value, Box::new(timestamp)),
        ("one of", Order::Listed(listed()), Box::new(one_of)),
        ("struct", fields, Box::new(structs)),
    ]
}

#[test]
fn keys_of_a_sort_order_as_compare_does() {
    let mut rng = Rng::new(1);
    for (name, order, value) in types() {
        for _ in 0..CASES {
            let mut draw = || {
                if rng.one_in(8) {
                    Value::Null
                } else {
                    value(&mut rng)
                }
            };
            let (a, b) = (draw(), draw());
            let wanted = compare(&a, &b, &order);
            for (descending, wanted) in [(false, wanted), (true, wanted.reverse())] {
                let [x, y] = [&a, &b].map(|v| Key::ordered(v, &order, descending));
                assert_eq!(x.cmp(&y), wanted, "{name} {a:?} {b:?} {descending}");
                // A component stays one, whatever comes after it.
                let (long, other) = (x.join(&Key::index(7)), y.join(&Key::index(3)));
                let wanted = wanted.then(Ordering::Greater);
                assert_eq!(long.cmp(&other), wanted, "{name} {a:?} {b:?}");
                assert_eq!(long.components(), [x.clone(), Key::index(7)]);
                assert_eq!((long.len(), long.starts_with(&x)), (2, true));
                assert_eq!(long.strip_prefix(&x), Some(Key::index(7)));
            }
        }
    }
}

/// Any value, nested.
fn any(rng: &mut Rng, depth: usize) -> Value {
    let kinds = if depth == 0 { 11 } else { 14 };
    match rng.below(kinds) {
        0 => Value::Null,
        1 => Value::Bool(rng.one_in(2)),
        2 => int(rng),
        3 => float(rng),
        4 => decimal(rng),
        5 => text(rng),
        6 => bytes(rng),
        7 => date(rng),
        8 => timestamp(rng),
        9 => Value::Error("no\0 value".into()),
        10 => {
            let item = TypeValue {
                kind: TypeKind::Primitive(crate::types::element::PrimitiveType::new("int")),
                optional: rng.one_in(2),
            };
            let kind = match rng.below(3) {
                0 => item.kind.clone(),
                1 => TypeKind::List(Arc::new(item)),
                _ => TypeKind::Struct(vec![("a".into(), item.clone()), ("b".into(), item)]),
            };
            let optional = rng.one_in(2);
            Value::Type(Arc::new(TypeValue { kind, optional }))
        }
        11 => Value::Struct((0..rng.below(3)).map(|_| any(rng, depth - 1)).collect()),
        12 => Value::List((0..rng.below(3)).map(|_| any(rng, depth - 1)).collect()),
        _ => {
            let pairs: Vec<_> = (0..rng.below(3))
                .map(|_| (*rng.pick(&["b", "a", "\0"]), any(rng, depth - 1)))
                .collect();
            Value::Object(Arc::new(Object::from_pairs(pairs)))
        }
    }
}

#[test]
fn a_key_is_read_back() {
    let mut rng = Rng::new(2);
    for _ in 0..CASES {
        let values = [any(&mut rng, 3), any(&mut rng, 3)];
        let key = Key::of(&[&values[0], &values[1]]);
        let decoded = key.decode();
        assert_eq!(decoded.len(), 2);
        let again = Key::of(&[&decoded[0], &decoded[1]]);
        assert_eq!(again, key, "{values:?} {decoded:?}");
        assert_eq!(
            key.components(),
            [Key::of_value(&values[0]), Key::of_value(&values[1])]
        );
    }
}

#[test]
fn numbers_and_texts_are_read_back_as_they_were() {
    let mut rng = Rng::new(3);
    for _ in 0..CASES {
        for value in [
            int(&mut rng),
            text(&mut rng),
            bytes(&mut rng),
            date(&mut rng),
        ] {
            assert_eq!(Key::of_value(&value).decode(), [value]);
        }
        let d = decimal(&mut rng);
        let [ref read] = Key::of_value(&d).decode()[..] else {
            panic!("one value")
        };
        assert_eq!(compare(read, &d, &Order::Value), Ordering::Equal, "{d:?}");
        assert!(!matches!(read, Value::Float(_)), "{d:?}");
        let x = float(&mut rng);
        let [ref read] = Key::of_value(&x).decode()[..] else {
            panic!("one value")
        };
        assert_eq!(compare(read, &x, &Order::Value), Ordering::Equal, "{x:?}");
    }
}

#[test]
fn keys_are_equal_as_value_keys_are() {
    let mut rng = Rng::new(4);
    for (name, _, value) in types() {
        for _ in 0..CASES {
            let (a, b) = (value(&mut rng), value(&mut rng));
            assert_eq!(
                Key::of_value(&a) == Key::of_value(&b),
                ValueKey::exact(&a) == ValueKey::exact(&b),
                "{name} {a:?} {b:?}"
            );
        }
    }
}

#[test]
fn equal_numbers_encode_equally_and_order_by_magnitude() {
    let mut rng = Rng::new(5);
    let number = |rng: &mut Rng| {
        // Quarters, which floats and decimals both hold.
        let quarters = (rng.below(8001) as i64 - 4000) * [1, 1000, 1 << 30][rng.below(3)];
        let float = Value::Float(quarters as f64 / 4.0);
        let decimal = Decimal::from_parts(i128::from(quarters) * 2500, 4).expect("a scale");
        let mut forms = vec![float, Value::Decimal(decimal)];
        if quarters % 4 == 0 {
            forms.push(Value::Int(quarters / 4));
        }
        (quarters, forms)
    };
    for _ in 0..CASES {
        let ((a, xs), (b, ys)) = (number(&mut rng), number(&mut rng));
        for x in &xs {
            for y in &ys {
                let keys = (Key::of_value(x), Key::of_value(y));
                assert_eq!(keys.0.cmp(&keys.1), a.cmp(&b), "{x:?} {y:?}");
            }
        }
    }
    for (small, large) in [
        (f64::NEG_INFINITY, f64::MIN),
        (f64::MAX, f64::INFINITY),
        (f64::INFINITY, f64::NAN),
        (-5e-324, 0.0),
        (0.0, 5e-324),
    ] {
        let [a, b] = [small, large].map(|x| Key::of_value(&Value::Float(x)));
        assert!(a < b, "{small} {large}");
    }
}

#[test]
fn an_object_key_missing_or_null_is_one() {
    let object = |pairs: &[(&str, Value)]| {
        Value::Object(Arc::new(Object::from_pairs(pairs.iter().cloned())))
    };
    let a = object(&[("b", Value::Int(1)), ("a", Value::Null)]);
    let b = object(&[("b", Value::Float(1.0))]);
    assert_eq!(Key::of_value(&a), Key::of_value(&b));
}

#[test]
fn keys_are_written_and_indexes_read() {
    let sku = Value::Text("SKU-1".into());
    assert_eq!(Key::of_value(&Value::Int(7)).to_string(), "7");
    let pair = Key::of(&[&Value::Int(7), &sku]);
    assert_eq!(pair.to_string(), "(7, \"SKU-1\")");
    assert_eq!(Key::empty().to_string(), "()");
    for index in [0, 1, 255, 256, 65_536, usize::MAX] {
        assert_eq!(Key::index(index).as_index(), Some(index));
        assert_eq!(Key::index(index), Key::of_value(&Value::from_index(index)));
    }
    assert_eq!(pair.as_index(), None);
    assert_eq!(Key::of_value(&Value::Int(-1)).as_index(), None);
    assert_eq!(Key::of_value(&Value::Float(0.5)).as_index(), None);
    assert_eq!(Key::index(3).join(&Key::empty()), Key::index(3));
}

trait FromIndex {
    fn from_index(index: usize) -> Value;
}

impl FromIndex for Value {
    fn from_index(index: usize) -> Value {
        match i64::try_from(index) {
            Ok(n) => Value::Int(n),
            Err(_) => Value::Decimal(Decimal::from_i128(index as i128)),
        }
    }
}

#[test]
fn a_tuple_is_one_component_ordered_part_by_part() {
    let part = |n: i64| Key::of_value(&Value::Int(n));
    let tuples = [
        Key::tuple(&[]),
        Key::tuple(&[part(1)]),
        Key::tuple(&[part(1), part(0)]),
        Key::tuple(&[part(1), part(2)]),
        Key::tuple(&[part(2)]),
        Key::tuple(&[Key::tuple(&[part(2), part(1)]), part(0)]),
    ];
    assert!(tuples.windows(2).all(|pair| pair[0] < pair[1]));
    for tuple in &tuples {
        assert_eq!(tuple.len(), 1);
        let joined = tuple.join(&part(7));
        assert_eq!(joined.components(), vec![tuple.clone(), part(7)]);
    }
    assert_eq!(
        tuples[3].decode(),
        vec![Value::Struct(vec![Value::Int(1), Value::Int(2)])]
    );
    let descending = Key::ordered(&Value::Int(3), &Order::Value, true);
    let tuple = Key::tuple(&[descending, part(4)]);
    assert_eq!(
        tuple.decode(),
        vec![Value::Struct(vec![Value::Int(3), Value::Int(4)])]
    );
}
