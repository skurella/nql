//! An accumulator's value after elements come and go is the kernel's over
//! those still in it, for the standard types and this package's numbers.
//! No server is needed.

use std::sync::Arc;

use nql::package::Package;
use nql::plan::functions::AggregateSignature;
use nql::stdlib::accumulator::Accumulator;
use nql::stdlib::aggregates::aggregates;
use nql::stdlib::types::type_catalog;
use nql::types::decimal::Decimal;
use nql::types::domain::Domain;
use nql::types::element::PrimitiveType;
use nql::types::ty::{element_kind, element_of, NqlType};
use nql::types::value::Value;

struct Rng(u64);

impl Rng {
    fn below(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % bound as u64) as usize
    }
}

fn types() -> Vec<PrimitiveType> {
    let package = nql_postgres::package();
    let named = ["int2", "int4", "int8", "float4", "float8", "numeric(10,2)"];
    let mut types: Vec<PrimitiveType> = named
        .iter()
        .chain(&["numeric"])
        .map(|name| package.type_named(name).unwrap_or_else(|| panic!("{name}")))
        .collect();
    let standard = ["int", "float", "decimal", "bool"];
    types.extend(standard.iter().map(|name| PrimitiveType::new(name)));
    types
}

/// A value of the type, mostly small, sometimes at the edge of its range.
fn value(ty: &PrimitiveType, rng: &mut Rng) -> Value {
    let small = rng.below(2001) as i64 - 1000;
    match ty.domain() {
        Domain::Bool => Value::Bool(rng.below(2) == 0),
        Domain::Integer { .. } => {
            let wide = ty.name() == "int8" || ty.name() == "int";
            Value::Int(match rng.below(6) {
                0 if wide => i64::MAX - rng.below(3) as i64,
                1 if wide => i64::MIN + rng.below(3) as i64,
                _ => small,
            })
        }
        Domain::Float { bits } => {
            let edges = [
                1e16,
                -1e16,
                1.0,
                0.1,
                -0.0,
                1e300,
                -1e300,
                f64::MAX,
                -f64::MAX,
                f64::MIN_POSITIVE,
                5e-324,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NAN,
                16_777_216.0,
                2f64.powi(-30),
            ];
            let x = match rng.below(3) {
                0 => edges[rng.below(edges.len())],
                1 => small as f64 / 7.0,
                _ => small as f64 * 2f64.powi(rng.below(80) as i32 - 40),
            };
            match bits {
                32 => Value::Float(f64::from(x as f32)),
                _ => Value::Float(x),
            }
        }
        Domain::Decimal { .. } => {
            let (coefficient, scale) = match (ty.name(), rng.below(8)) {
                ("numeric(10,2)", 0) => (9_999_999_999, 2),
                ("numeric(10,2)", _) => (small.into(), 2),
                (_, 0) => (i128::MAX - rng.below(3) as i128, 0),
                (_, 1) => (i128::MIN + rng.below(3) as i128, 0),
                (_, _) => (small.into(), rng.below(4) as u32),
            };
            Value::Decimal(Decimal::from_parts(coefficient, scale).expect("a scale"))
        }
        other => panic!("{other:?}"),
    }
}

fn element(ty: &PrimitiveType, rng: &mut Rng) -> Value {
    match rng.below(20) {
        0 => Value::Null,
        1 => Value::Error(Arc::from(["a", "b"][rng.below(2)])),
        _ => value(ty, rng),
    }
}

/// What the batch executor gives of `elements`: the kernel of a signature of
/// optional elements is given the nulls, and leaves them out itself.
fn batch(signature: &AggregateSignature, elements: &[Value]) -> Value {
    let name = signature.declared_by.name();
    let optional = element_of(&signature.element).optional;
    let kept: Vec<Value> = elements
        .iter()
        .filter(|e| name == "count" || optional || !matches!(e, Value::Null))
        .cloned()
        .collect();
    if !signature.declared_by.takes_error_elements() {
        if let Some(error) = kept.iter().find(|e| matches!(e, Value::Error(_))) {
            return error.clone();
        }
    }
    signature
        .kernel
        .call(&kept)
        .unwrap_or_else(|message| Value::Error(message.into()))
}

/// Equal to the bit; of several error values among the elements, either.
fn assert_same(actual: &Value, expected: &Value, elements: &[Value], what: &str) {
    let same = match (actual, expected) {
        (Value::Float(a), Value::Float(b)) => {
            a.to_bits() == b.to_bits() || a.is_nan() && b.is_nan()
        }
        (Value::Error(a), Value::Error(b)) => {
            let among = |m| elements.contains(&Value::Error(m));
            a == b || among(a.clone()) && among(b.clone())
        }
        (Value::Decimal(a), Value::Decimal(b)) => a == b && a.scale() == b.scale(),
        _ => actual == expected,
    };
    assert!(
        same,
        "{what}: {actual:?}, not {expected:?}, of {elements:?}"
    );
}

#[test]
fn matches_the_kernels() {
    let catalog = type_catalog();
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let mut tried = Vec::new();
    for aggregate in aggregates() {
        for (ty, optional) in types()
            .into_iter()
            .flat_map(|t| [(t.clone(), false), (t, true)])
        {
            let element_type = NqlType::primitive(&ty, optional);
            let Ok(signature) = Arc::clone(&aggregate).signature_for(&element_type, &catalog)
            else {
                continue;
            };
            let Some(empty) = Accumulator::new(&signature) else {
                continue;
            };
            let taken = element_kind(&signature.element)
                .as_primitive()
                .expect("a primitive");
            let what = format!("{} of {}", aggregate.name(), ty.qualified_name());
            tried.push(what.clone());
            for _ in 0..60 {
                let mut held: Vec<Value> = Vec::new();
                let mut accumulator = empty.clone();
                for _ in 0..rng.below(120) {
                    if !held.is_empty() && rng.below(5) < 2 {
                        let gone = held.swap_remove(rng.below(held.len()));
                        accumulator.sub(&gone);
                    } else {
                        let new = element(taken, &mut rng);
                        accumulator.add(&new);
                        held.push(new);
                    }
                    let expected = batch(&signature, &held);
                    assert_same(&accumulator.value(), &expected, &held, &what);
                }

                // Written and read back, then merged from two halves.
                let read = Accumulator::from_value(&signature, &accumulator.to_value())
                    .expect("its own value");
                assert_same(&read.value(), &accumulator.value(), &held, &what);
                let (first, second) = held.split_at(rng.below(held.len() + 1));
                let mut merged = empty.clone();
                first.iter().for_each(|e| merged.add(e));
                let mut other = empty.clone();
                second.iter().for_each(|e| other.add(e));
                merged.merge(&other);
                assert_same(&merged.value(), &accumulator.value(), &held, &what);

                // Everything taken out leaves nothing.
                held.iter().for_each(|e| accumulator.sub(e));
                assert_same(&accumulator.value(), &empty.value(), &[], &what);
            }
        }
    }
    for expected in [
        "sum of postgres.float4",
        "avg of postgres.`numeric(10,2)`",
        "any of bool",
        "sum of int",
    ] {
        assert!(
            tried.iter().any(|t| t == expected),
            "{expected} not in {tried:?}"
        );
    }
    assert!(tried.len() > 30, "{tried:?}");
}
