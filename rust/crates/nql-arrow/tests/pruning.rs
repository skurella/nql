//! Skipping row groups must never drop a row the filter keeps.

mod common;

use std::cmp::Ordering;

use common::*;
use nql::package::prelude::*;
use nql::types::decimal::Decimal;

fn call(name: &str, arguments: Vec<RowExpr>) -> RowExpr {
    RowExpr::Call(name.into(), arguments, PrimitiveType::bool())
}

/// What NQL gives for `value operator literal`: null is not true, and a
/// comparison with a float is in floats.
fn holds(operator: &str, value: &Value, literal: &Value) -> bool {
    let decimal = |v: &Value| match v {
        Value::Int(n) => Decimal::from(*n),
        Value::Decimal(d) => *d,
        other => panic!("{other:?}"),
    };
    let float = |v: &Value| match v {
        Value::Float(x) => *x,
        other => decimal(other).to_f64(),
    };
    let order = match (value, literal) {
        (Value::Null, _) => None,
        (Value::Float(_), _) | (_, Value::Float(_)) => float(value).partial_cmp(&float(literal)),
        (Value::Text(a), Value::Text(b)) => Some(a.cmp(b)),
        (Value::Bool(a), Value::Bool(b)) => Some(a.cmp(b)),
        (Value::Date(a), Value::Date(b)) => Some(a.cmp(b)),
        (Value::Timestamp(a), Value::Timestamp(b)) => Some(a.cmp(b)),
        _ => Some(decimal(value).cmp(&decimal(literal))),
    };
    order.is_some_and(|order| match operator {
        "=" => order == Ordering::Equal,
        "<" => order == Ordering::Less,
        "<=" => order != Ordering::Greater,
        ">" => order == Ordering::Greater,
        ">=" => order != Ordering::Less,
        other => panic!("{other}"),
    })
}

/// Literals at, just beside and beyond the values a column holds.
fn literals(values: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    // A few values spread over the column.
    let step = (values.len() / 4).max(1) | 1;
    for value in values.iter().step_by(step).chain(values.last()) {
        let near = match value {
            Value::Null => continue,
            Value::Int(n) => vec![
                Value::Int(n.saturating_sub(1)),
                Value::Int(n.saturating_add(1)),
                Value::Float(*n as f64 + 0.5),
                Value::Float(*n as f64),
            ],
            Value::Decimal(d) => {
                let step = Decimal::from_parts(1, d.scale()).unwrap();
                vec![
                    Value::Decimal(d.checked_add(&step).unwrap()),
                    Value::Decimal(d.checked_sub(&step).unwrap()),
                    Value::Float(d.to_f64()),
                    Value::Int(d.to_f64() as i64),
                ]
            }
            Value::Float(x) => vec![
                Value::Float(x + 1e-9),
                Value::Float(x - 1e-9),
                Value::Float(f64::NAN),
                Value::Int(0),
            ],
            Value::Text(t) => vec![
                Value::Text(format!("{t}!").into()),
                Value::Text(t.chars().take(3).collect::<String>().into()),
                Value::Text("".into()),
                Value::Text("\u{10ffff}".into()),
            ],
            _ => Vec::new(),
        };
        out.push(value.clone());
        out.extend(near);
    }
    out
}

#[test]
fn every_row_that_a_filter_keeps_is_read() {
    for name in ["pruning.parquet", "duckdb.parquet", "types.parquet"] {
        let source = open(&fixture(name));
        let ty = row_type(&source);
        let record = ty.kind.as_struct().unwrap();
        let all = request(&source, &Request::default());
        let (mut tried, mut skipped) = (0, 0);
        for (i, field) in record.fields.iter().enumerate() {
            let Kind::Primitive(primitive) = &field.ty.kind else {
                continue;
            };
            let column: Vec<Value> = all
                .iter()
                .map(|row| match row {
                    Value::Struct(v) => v[i].clone(),
                    other => panic!("{other:?}"),
                })
                .collect();
            // Each read of the long file is slow in a test build.
            let every = match record.fields.len() {
                _ if all.len() > 1000 => 7,
                columns if columns > 20 => 3,
                _ => 1,
            };
            for literal in literals(&column).into_iter().step_by(every) {
                for (operator, flipped) in [
                    ("=", "="),
                    ("<", ">"),
                    ("<=", ">="),
                    (">", "<"),
                    (">=", "<="),
                ] {
                    let sides = [
                        RowExpr::Field(field.name.clone(), primitive.clone()),
                        RowExpr::Literal(literal.clone(), primitive.clone()),
                    ];
                    let expression = if tried % 2 == 0 {
                        call(operator, sides.to_vec())
                    } else {
                        call(flipped, sides.into_iter().rev().collect())
                    };
                    let filtered = Request {
                        filter: vec![expression.clone()],
                        ..Request::default()
                    };
                    if source.reader.accept(&filtered) == Accept::No {
                        continue;
                    }
                    let got = request(&source, &filtered);
                    let wanted = column
                        .iter()
                        .filter(|v| holds(operator, v, &literal))
                        .count();
                    let found = got.iter().filter(|row| match row {
                        Value::Struct(v) => holds(operator, &v[i], &literal),
                        other => panic!("{other:?}"),
                    });
                    assert_eq!(found.count(), wanted, "{name}: {expression}");
                    tried += 1;
                    skipped += usize::from(got.len() < all.len());
                }
            }
        }
        println!("{name}: {tried} filters, {skipped} skipped row groups");
        assert!(tried > 0);
        if name != "types.parquet" {
            assert!(skipped * 3 > tried, "{name}: {skipped} of {tried}");
        }
    }
}

#[test]
fn filters_combine_and_are_described() {
    let source = open(&fixture("pruning.parquet"));
    let ty = row_type(&source);
    let field = |name: &str| {
        let primitive = ty
            .kind
            .as_struct()
            .unwrap()
            .get_field(name)
            .ty
            .kind
            .as_primitive()
            .unwrap()
            .clone();
        RowExpr::Field(name.to_string(), primitive)
    };
    let literal = |v: i64| RowExpr::Literal(Value::Int(v), PrimitiveType::new("int"));
    let compare = |name: &str, operator: &str, v| call(operator, vec![field(name), literal(v)]);
    let count = |filter: Vec<RowExpr>| {
        let filtered = Request {
            filter,
            ..Request::default()
        };
        request(&source, &filtered).len()
    };
    let low = compare("int", "<", -30);
    let high = compare("int", ">", 30);
    assert_eq!(
        count(vec![compare("int", ">", 1000)]),
        16,
        "only the group of nulls"
    );
    assert!(count(vec![call("or", vec![low.clone(), high.clone()])]) < 128);
    assert!(count(vec![call("and", vec![low.clone(), high.clone()])]) <= 32);
    // A limit is left to the plan where there is a filter.
    let limited = Request {
        filter: vec![high.clone()],
        limit: Some(Limit {
            skip: 1,
            take: Some(1),
        }),
        ..Request::default()
    };
    assert_eq!(source.reader.accept(&limited), Accept::AtLeast);
    assert_eq!(request(&source, &limited).len(), count(vec![high.clone()]));
    let unsupported = Request {
        filter: vec![call("!=", vec![field("int"), literal(1)])],
        ..Request::default()
    };
    assert_eq!(source.reader.accept(&unsupported), Accept::No);
    let described = Request {
        filter: vec![compare("int", ">", 5)],
        fields: Some(vec!["int".into(), "name".into()]),
        ..Request::default()
    };
    let line = source.reader.describe(&described);
    assert!(
        line.ends_with("pruning.parquet [2 of 13 columns; int > 5]"),
        "{line}"
    );
}
