//! Random types, values and changes, seeded, to test what carries values and
//! changes. For this crate's tests and, with the `testing` feature, others'.

use std::sync::Arc;

use super::{Change, Entry, Held, Key, ListChange, Rows};
use crate::types::cardinality::Alignment;
use crate::types::decimal::Decimal;
use crate::types::element::{FieldDef, PrimitiveType};
use crate::types::time::Timestamp;
use crate::types::ty::NqlType;
use crate::types::value::{Object, Value};

/// An xorshift generator.
pub struct Rng(pub u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    pub fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound as u64) as usize
    }

    pub fn one_in(&mut self, bound: usize) -> bool {
        self.below(bound) == 0
    }

    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

pub fn text(rng: &mut Rng) -> Value {
    let parts = ["", "a", "b", "ab", "\0", "\u{1}", "é", "☃", "😀", "z"];
    let text: String = (0..rng.below(4)).map(|_| *rng.pick(&parts)).collect();
    Value::Text(text.into())
}

pub fn int(rng: &mut Rng) -> Value {
    let shift = rng.below(64);
    let magnitude = (rng.next() >> shift) as i64;
    let edges = [0, 1, -1, 255, 256, -256, i64::MIN, i64::MAX];
    Value::Int(match rng.below(4) {
        0 => *rng.pick(&edges),
        1 => -magnitude,
        _ => magnitude,
    })
}

pub fn decimal(rng: &mut Rng) -> Value {
    let high = i128::from(rng.next() as i64) << 64;
    let wide = high | i128::from(rng.next());
    let shift = rng.below(127) as u32;
    let coefficient = match rng.below(4) {
        0 => i128::from(rng.below(2000) as i64 - 1000),
        _ => wide >> shift,
    };
    let scale = match rng.below(3) {
        0 => rng.below(39),
        _ => rng.below(4),
    };
    Value::Decimal(Decimal::from_parts(coefficient, scale as u32).expect("a scale"))
}

pub fn float(rng: &mut Rng) -> Value {
    let edges = [
        0.0,
        -0.0,
        0.1,
        -0.5,
        -0.501,
        1e16,
        1e38,
        1e39,
        -1e300,
        f64::MAX,
        f64::MIN,
        5e-324,
        -5e-324,
        f64::MIN_POSITIVE,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
    ];
    Value::Float(match rng.below(4) {
        0 => *rng.pick(&edges),
        1 => f64::from_bits(rng.next()),
        2 => (rng.below(2000) as f64 - 1000.0) / 100.0,
        _ => (rng.next() >> rng.below(64)) as f64,
    })
}

pub fn timestamp(rng: &mut Rng) -> Value {
    let secs = (rng.next() as i64) >> rng.below(64);
    let nanos = (rng.below(1_000_000_000) >> rng.below(30)) as u32;
    Value::Timestamp(Timestamp { secs, nanos })
}

/// The shape of a value: what a type says of it.
#[derive(Clone, Debug)]
pub enum Shape {
    Int,
    Float,
    Text,
    Decimal,
    Bool,
    Date,
    Timestamp,
    Bytes,
    Optional(Box<Shape>),
    Struct(Vec<Shape>),
    /// A list whose ids are indexes.
    Indexed(Box<Shape>),
    Keyed(Box<Shape>),
    Dynamic,
}

pub fn shape(rng: &mut Rng, depth: usize) -> Shape {
    let kinds = if depth == 0 { 8 } else { 13 };
    match rng.below(kinds) {
        0 => Shape::Int,
        1 => Shape::Float,
        2 => Shape::Text,
        3 => Shape::Decimal,
        4 => Shape::Bool,
        5 => Shape::Date,
        6 => Shape::Timestamp,
        7 => Shape::Bytes,
        8 => Shape::Optional(Box::new(shape(rng, depth - 1))),
        9 => Shape::Struct((0..rng.below(4)).map(|_| shape(rng, depth - 1)).collect()),
        10 => Shape::Indexed(Box::new(shape(rng, depth - 1))),
        11 => Shape::Keyed(Box::new(shape(rng, depth - 1))),
        _ => Shape::Dynamic,
    }
}

impl Shape {
    /// The type of values of this shape; its struct fields are `f0`, `$f1`, ….
    pub fn ty(&self) -> NqlType {
        let primitive = |name: &str| NqlType::primitive(&PrimitiveType::new(name), false);
        let list = |item: &Shape| NqlType::list(Alignment::catalog("random"), item.ty(), false);
        match self {
            Shape::Int => primitive("int"),
            Shape::Float => primitive("float"),
            Shape::Text => primitive("text"),
            Shape::Decimal => primitive("decimal"),
            Shape::Bool => primitive("bool"),
            Shape::Date => primitive("date"),
            Shape::Timestamp => primitive("timestamp"),
            Shape::Bytes => primitive("bytes"),
            Shape::Dynamic => primitive("dynamic"),
            Shape::Optional(inner) => {
                let ty = inner.ty();
                NqlType {
                    kind: ty.kind,
                    optional: true,
                }
            }
            Shape::Struct(shapes) => {
                let fields = shapes.iter().enumerate().map(|(index, shape)| {
                    let name = match index % 3 {
                        1 => format!("$f{index}"),
                        _ => format!("f{index}"),
                    };
                    FieldDef::new(&name, shape.ty())
                });
                NqlType::structure(fields.collect(), false)
            }
            Shape::Indexed(item) | Shape::Keyed(item) => list(item),
        }
    }
}

/// The keys of the dynamic objects, some as the tags of a written value look.
const KEYS: [&str; 6] = ["a", "b", "c", "d", "$date", "$$e"];

pub fn date(rng: &mut Rng) -> Value {
    Value::Date(match rng.below(3) {
        0 => *rng.pick(&[0, i32::MIN, i32::MAX, -719_162, 2_932_897]),
        _ => rng.below(40_000) as i32 - 20_000,
    })
}

pub fn bytes(rng: &mut Rng) -> Value {
    let bytes: Vec<u8> = (0..rng.below(6)).map(|_| rng.next() as u8).collect();
    Value::Bytes(bytes.into())
}

/// A value of a dynamic type.
fn dynamic(rng: &mut Rng, depth: usize) -> Value {
    let kinds = if depth == 0 { 8 } else { 10 };
    match rng.below(kinds) {
        0 => Value::Null,
        1 => Value::Int(rng.below(3) as i64),
        2 => text(rng),
        3 => Value::Float(*rng.pick(&[1.0, 0.0, -0.0, f64::NAN, f64::INFINITY])),
        4 => decimal(rng),
        5 => date(rng),
        6 => timestamp(rng),
        7 => bytes(rng),
        8 => Value::List((0..rng.below(3)).map(|_| dynamic(rng, depth - 1)).collect()),
        _ => {
            let pairs: Vec<_> = (0..rng.below(4))
                .map(|_| (*rng.pick(&KEYS), dynamic(rng, depth - 1)))
                .collect();
            Value::Object(Arc::new(Object::from_pairs(pairs)))
        }
    }
}

/// The ids of keyed lists come of a small pool, so that two values share some.
fn id(rng: &mut Rng) -> Key {
    let n = Value::Int(rng.below(12) as i64);
    match rng.below(4) {
        0 => Key::of(&[&Value::Text("k".into()), &n]),
        _ => Key::of_value(&n),
    }
}

/// A place for `id`: mostly the id itself.
fn place(rng: &mut Rng, id: &Key) -> Key {
    match rng.below(3) {
        0 => Key::index(rng.below(12)).join(id),
        _ => id.clone(),
    }
}

pub fn held(rng: &mut Rng, shape: &Shape) -> Held {
    let value = match shape {
        Shape::Int => Value::Int(rng.below(5) as i64),
        Shape::Float => float(rng),
        Shape::Text => text(rng),
        Shape::Decimal => decimal(rng),
        Shape::Bool => Value::Bool(rng.one_in(2)),
        Shape::Date => date(rng),
        Shape::Timestamp => timestamp(rng),
        Shape::Bytes => bytes(rng),
        Shape::Optional(inner) => {
            return match rng.below(4) {
                0 => Held::Value(Value::Null),
                _ => held(rng, inner),
            }
        }
        Shape::Struct(fields) => {
            return Held::Struct(fields.iter().map(|field| held(rng, field)).collect())
        }
        Shape::Indexed(item) => {
            let items = (0..rng.below(5)).map(|_| held(rng, item)).collect();
            return Held::List(Rows::from_items(items));
        }
        Shape::Keyed(item) => {
            let mut rows = Rows::from_keyed([]);
            for _ in 0..rng.below(7) {
                let id = id(rng);
                if rows.get(&id).is_none() {
                    let place = place(rng, &id);
                    if rows.occupant(&place).is_none() {
                        rows.insert(id, place, held(rng, item));
                    }
                }
            }
            return Held::List(rows);
        }
        Shape::Dynamic => dynamic(rng, 3),
    };
    // Now and then a value that is not of its type.
    if rng.one_in(25) {
        return Held::Value(Value::Error("bad: {\"$error\"} é".into()));
    }
    Held::Value(value)
}

/// A change of `value`, of `shape`, which need not be a smallest one: elements
/// are set and moved to where they are.
pub fn change(rng: &mut Rng, value: &Held, shape: &Shape) -> Option<Change> {
    if rng.one_in(10) {
        return Some(Change::Set(held(rng, shape)));
    }
    match (shape, value) {
        (Shape::Optional(inner), value) if !value.is_null() => match rng.below(8) {
            0 => Some(Change::Set(Held::Value(Value::Null))),
            _ => change(rng, value, inner),
        },
        (Shape::Struct(shapes), Held::Struct(fields)) => {
            let mut changes = Vec::new();
            for (index, (field, shape)) in fields.iter().zip(shapes).enumerate() {
                if rng.one_in(2) {
                    changes.extend(change(rng, field, shape).map(|c| (index as u32, c)));
                }
            }
            Change::fields(changes)
        }
        (Shape::Indexed(item), Held::List(rows)) => {
            // Elements change, and the list grows or shrinks at its end.
            let mut entries = Vec::new();
            let length = rows.len();
            let kept = match rng.below(4) {
                0 => rng.below(length + 1),
                _ => length,
            };
            for (index, value) in rows.values().enumerate() {
                if index >= kept {
                    entries.push((Key::index(index), Entry::Remove));
                } else if rng.one_in(3) {
                    let change = change(rng, value, item);
                    let entry = Entry::Update {
                        place: None,
                        change,
                    };
                    entries.push((Key::index(index), entry));
                }
            }
            if kept == length {
                for index in length..length + rng.below(3) {
                    let entry = Entry::Insert {
                        place: None,
                        value: held(rng, item),
                    };
                    entries.push((Key::index(index), entry));
                }
            }
            ListChange::build(entries)
        }
        (Shape::Keyed(item), Held::List(rows)) => keyed_change(rng, rows, item),
        (Shape::Dynamic, Held::Value(Value::Object(object))) => {
            let mut entries = Vec::new();
            for key in KEYS {
                if !rng.one_in(3) {
                    continue;
                }
                let entry = match object.get(key) {
                    Some(value) if rng.one_in(2) => {
                        let value = Held::Value(value.clone());
                        match change(rng, &value, shape) {
                            Some(change) => Some(change),
                            None => continue,
                        }
                    }
                    Some(_) => None,
                    None => Some(Change::Set(Held::Value(dynamic(rng, 2)))),
                };
                entries.push((key.into(), entry));
            }
            Change::object(entries)
        }
        _ => rng.one_in(2).then(|| Change::Set(held(rng, shape))),
    }
}

fn keyed_change(rng: &mut Rng, rows: &Rows, item: &Shape) -> Option<Change> {
    // What is there once the removed and the moved have left their places.
    let mut left = rows.clone();
    let mut entries = Vec::new();
    let mut moving = Vec::new();
    for (id, at, value) in rows.iter() {
        match rng.below(8) {
            0 => {
                left.remove(&id);
                entries.push((id, Entry::Remove));
            }
            1 => {
                left.remove(&id);
                moving.push((id, at, value));
            }
            2 => {
                let entry = Entry::Update {
                    place: None,
                    change: change(rng, value, item),
                };
                entries.push((id, entry));
            }
            _ => {}
        }
    }
    for (id, at, value) in moving {
        let mut to = place(rng, &id);
        if left.occupant(&to).is_some() {
            to = at;
        }
        // A place it left may have been taken by another that moved.
        if left.occupant(&to).is_some() {
            to = Key::index(100).join(&id);
        }
        left.insert(id.clone(), to.clone(), value.clone());
        let entry = Entry::Update {
            place: Some(to),
            change: rng.one_in(2).then(|| change(rng, value, item)).flatten(),
        };
        entries.push((id, entry));
    }
    for _ in 0..rng.below(3) {
        let id = id(rng);
        if rows.get(&id).is_some() || left.get(&id).is_some() {
            continue;
        }
        let mut to = place(rng, &id);
        if left.occupant(&to).is_some() {
            to = Key::index(101).join(&id);
        }
        let value = held(rng, item);
        left.insert(id.clone(), to.clone(), value.clone());
        let entry = Entry::Insert {
            place: Some(to),
            value,
        };
        entries.push((id, entry));
    }
    ListChange::build(entries)
}
