//! A reader over rows in memory, which does what it is asked, nothing, or
//! gives more rows than asked for, and records its reads.

#![allow(dead_code)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use nql::package::prelude::*;
use nql::package::{Aggregation, Direction, Key};
use nql::types::element::StructType;
use nql::types::ty::element_of;

/// What the reader takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Keys, filters, aggregates and fields, done exactly.
    Honest,
    /// Nothing, not even keys.
    Nothing,
    /// Keys exactly; filters only as "at least": it ignores them.
    AtLeast,
}

pub const MODES: [Mode; 3] = [Mode::Honest, Mode::Nothing, Mode::AtLeast];

/// What the readers of a test did.
#[derive(Clone, Default)]
pub struct Log {
    pub reads: Arc<Mutex<Vec<(String, usize, Request)>>>,
    pub given: Arc<AtomicUsize>,
}

impl Log {
    pub fn reads(&self) -> Vec<(String, usize, Request)> {
        self.reads.lock().unwrap().clone()
    }
}

#[derive(Clone)]
pub struct Rows {
    pub name: String,
    pub rows: Arc<Vec<Value>>,
    pub record: Option<StructType>,
    pub mode: Mode,
    pub batch: usize,
    pub log: Log,
}

impl Rows {
    pub fn new(name: &str, ty: &NqlType, rows: Vec<Value>, mode: Mode, log: &Log) -> Rows {
        let record = match &element_of(ty).kind {
            Kind::Struct(record) => Some(record.clone()),
            _ => None,
        };
        Rows {
            name: name.to_string(),
            rows: Arc::new(rows),
            record,
            mode,
            batch: 2,
            log: log.clone(),
        }
    }

    fn place(&self, field: &str) -> usize {
        let record = self.record.as_ref().expect("rows that are structs");
        record.field_index(field).expect("a field of the rows")
    }

    fn eval(&self, expr: &RowExpr, row: &Value) -> Value {
        match expr {
            RowExpr::Literal(value, _) => value.clone(),
            RowExpr::Field(name, _) => match row {
                Value::Struct(fields) => fields[self.place(name)].clone(),
                other => panic!("a field of {other:?}"),
            },
            RowExpr::Call(name, arguments, _) => {
                let values: Vec<Value> = arguments.iter().map(|a| self.eval(a, row)).collect();
                call(name, &values)
            }
        }
    }

    fn of_key(&self, key: &Key, request: &Request) -> Vec<Value> {
        let mut rows: Vec<Value> = self
            .rows
            .iter()
            .filter(|row| {
                request.by.iter().zip(key).all(|(by, wanted)| match row {
                    Value::Struct(fields) => fields[self.place(by)] == *wanted,
                    other => panic!("a key of {other:?}"),
                })
            })
            .cloned()
            .collect();
        if self.mode == Mode::Honest {
            rows.retain(|row| {
                request
                    .filter
                    .iter()
                    .all(|condition| self.eval(condition, row) == Value::Bool(true))
            });
        }
        if self.mode == Mode::Honest {
            rows.sort_by(|a, b| self.ordering(a, b, request));
            if let Some(limit) = request.limit {
                let take = limit.take.map_or(usize::MAX, |n| n as usize);
                rows = rows
                    .into_iter()
                    .skip(limit.skip as usize)
                    .take(take)
                    .collect();
            }
        }
        if let Some(aggregations) = &request.aggregate {
            if rows.is_empty() {
                return Vec::new();
            }
            let values = aggregations.iter().map(|a| self.fold(a, &rows)).collect();
            return vec![Value::Struct(values)];
        }
        if let Some(fields) = &request.fields {
            for row in &mut rows {
                let Value::Struct(values) = row else {
                    continue;
                };
                let record = self.record.as_ref().expect("rows that are structs");
                for (value, field) in values.iter_mut().zip(&record.fields) {
                    if !fields.contains(&field.name) {
                        *value = Value::Null;
                    }
                }
            }
        }
        rows
    }

    fn ordering(&self, a: &Value, b: &Value, request: &Request) -> std::cmp::Ordering {
        use std::cmp::Ordering::*;
        for (expr, direction) in &request.order {
            let (a, b) = (self.eval(expr, a), self.eval(expr, b));
            let nan = |v: &Value| matches!(v, Value::Float(x) if x.is_nan());
            // Null is after every value, NaN after every other float.
            let ordering = match (&a, &b) {
                (Value::Null, Value::Null) => Equal,
                (Value::Null, _) => Greater,
                (_, Value::Null) => Less,
                _ if nan(&a) || nan(&b) => nan(&a).cmp(&nan(&b)),
                _ => compare(&a, &b).expect("comparable"),
            };
            let ordering = match direction {
                Direction::Ascending => ordering,
                Direction::Descending => ordering.reverse(),
            };
            if ordering != Equal {
                return ordering;
            }
        }
        Equal
    }

    fn fold(&self, aggregation: &Aggregation, rows: &[Value]) -> Value {
        if &*aggregation.function == "count" {
            return Value::Int(rows.len() as i64);
        }
        let operand = aggregation.operand.as_ref().expect("an operand");
        let values: Vec<Value> = rows
            .iter()
            .map(|row| self.eval(operand, row))
            .filter(|value| *value != Value::Null)
            .collect();
        if values.is_empty() {
            return aggregation.empty.clone();
        }
        let floats = || {
            values.iter().map(|v| match v {
                Value::Float(x) => *x,
                Value::Int(n) => *n as f64,
                other => panic!("a number is {other:?}"),
            })
        };
        let best = |better: std::cmp::Ordering| {
            values
                .iter()
                .cloned()
                .reduce(|a, b| {
                    if compare(&b, &a) == Some(better) {
                        b
                    } else {
                        a
                    }
                })
                .expect("rows")
        };
        match &*aggregation.function {
            "sum" => match values[0] {
                Value::Int(_) => Value::Int(floats().map(|x| x as i64).sum()),
                _ => Value::Float(floats().fold(0.0, |a, b| a + b)),
            },
            "avg" => Value::Float(floats().fold(0.0, |a, b| a + b) / values.len() as f64),
            "min" => best(std::cmp::Ordering::Less),
            "max" => best(std::cmp::Ordering::Greater),
            "any" => Value::Bool(values.contains(&Value::Bool(true))),
            "all" => Value::Bool(!values.contains(&Value::Bool(false))),
            other => panic!("aggregate {other}"),
        }
    }
}

fn compare(a: &Value, b: &Value) -> Option<std::cmp::Ordering> {
    match (a, b) {
        (Value::Int(a), Value::Int(b)) => a.partial_cmp(b),
        (Value::Float(a), Value::Float(b)) => a.partial_cmp(b),
        (Value::Text(a), Value::Text(b)) => a.partial_cmp(b),
        (Value::Bool(a), Value::Bool(b)) => a.partial_cmp(b),
        other => panic!("compare {other:?}"),
    }
}

fn call(name: &str, values: &[Value]) -> Value {
    use std::cmp::Ordering::*;
    if name == "??" {
        let taken = usize::from(values[0] == Value::Null);
        return values[taken].clone();
    }
    // `and` and `or` take a null as unknown.
    if let "and" | "or" = name {
        let deciding = Value::Bool(name == "or");
        return match values.contains(&deciding) {
            true => deciding,
            false if values.contains(&Value::Null) => Value::Null,
            false => Value::Bool(name == "and"),
        };
    }
    // Any other function of a null is null, as NQL's are.
    if name != "has_value" && values.contains(&Value::Null) {
        return Value::Null;
    }
    let order = || compare(&values[0], &values[1]);
    Value::Bool(match name {
        "=" => order() == Some(Equal),
        "!=" => order() != Some(Equal),
        "<" => order() == Some(Less),
        "<=" => matches!(order(), Some(Less | Equal)),
        ">" => order() == Some(Greater),
        ">=" => matches!(order(), Some(Greater | Equal)),
        "not" => values[0] == Value::Bool(false),
        "has_value" => values[0] != Value::Null,
        other => panic!("function {other}"),
    })
}

impl Reader for Rows {
    fn read(&self, keys: &[Key], request: &Request, _run: &Run) -> Result<Batches> {
        self.log
            .reads
            .lock()
            .unwrap()
            .push((self.name.clone(), keys.len(), request.clone()));
        let rows: Vec<(usize, Value)> = keys
            .iter()
            .enumerate()
            .flat_map(|(i, key)| {
                self.of_key(key, request)
                    .into_iter()
                    .map(move |row| (i, row))
            })
            .collect();
        let size = self.batch;
        let given = self.log.given.clone();
        let mut rows = rows.into_iter();
        Ok(Batches::new(std::iter::from_fn(move || {
            let batch: Vec<(usize, Value)> = rows.by_ref().take(size).collect();
            given.fetch_add(batch.len(), Ordering::SeqCst);
            (!batch.is_empty()).then(|| Ok(Batch::keyed(batch)))
        })))
    }

    fn accept(&self, request: &Request) -> Accept {
        match self.mode {
            Mode::Nothing => Accept::No,
            Mode::Honest => Accept::Exactly,
            Mode::AtLeast if !request.order.is_empty() => Accept::No,
            Mode::AtLeast if request.limit.is_some() => Accept::No,
            Mode::AtLeast if request.aggregate.is_some() => Accept::No,
            Mode::AtLeast if request.filter.is_empty() => Accept::Exactly,
            Mode::AtLeast => Accept::AtLeast,
        }
    }

    fn describe(&self, request: &Request) -> String {
        let mut parts = vec![self.name.clone()];
        if !request.by.is_empty() {
            parts.push(format!("by {}", request.by.join(", ")));
        }
        for condition in &request.filter {
            parts.push(format!("where {condition}"));
        }
        for (expr, direction) in &request.order {
            parts.push(format!("order {expr} {direction:?}"));
        }
        if let Some(limit) = request.limit {
            parts.push(format!("limit {} {:?}", limit.skip, limit.take));
        }
        for aggregation in request.aggregate.iter().flatten() {
            parts.push(aggregation.name.clone());
        }
        if let Some(fields) = &request.fields {
            parts.push(format!("fields {}", fields.join(", ")));
        }
        parts.join(" ")
    }
}
