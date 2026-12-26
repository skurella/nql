//! The differential test of the SQL sources: many requests, each done by the
//! database where the reader accepts it, and by the evaluation here over the
//! table's unfiltered rows. The two must agree.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use nql::package::prelude::*;
use nql::package::{Aggregation, Limit};
use nql::types::decimal::Decimal;
use nql::types::order::{compare as order_compare, Order};
use nql::types::ty::struct_element;

// --- NQL over rows in memory -------------------------------------------------

fn error(message: &str) -> Value {
    Value::Error(message.into())
}

fn is_error(value: &Value) -> bool {
    matches!(value, Value::Error(_))
}

/// The order NQL gives the values of a type; a text one for those it gives
/// none, which no reader is to take.
fn order_of(domain: &Domain) -> Order {
    Order::of(domain).unwrap_or(Order::Value)
}

/// The order of two comparands: an enum's where both are of it, else by their
/// values.
fn compared(arguments: &[RowExpr]) -> Order {
    match arguments {
        [a, b] if a.ty().domain() == b.ty().domain() => order_of(a.ty().domain()),
        _ => Order::Value,
    }
}

/// The order of two present values of one family; None for NaN.
fn compare(a: &Value, b: &Value) -> Option<Ordering> {
    use Value as V;
    let float = |v: &Value| match v {
        V::Int(n) => *n as f64,
        V::Decimal(d) => d.to_f64(),
        V::Float(x) => *x,
        other => panic!("{other:?} is not a number"),
    };
    let decimal = |v: &Value| match v {
        V::Int(n) => Decimal::from(*n),
        V::Decimal(d) => *d,
        other => panic!("{other:?} is not exact"),
    };
    match (a, b) {
        (V::Float(_), _) | (_, V::Float(_)) => float(a).partial_cmp(&float(b)),
        (V::Int(_) | V::Decimal(_), _) => Some(decimal(a).cmp(&decimal(b))),
        // UTF-8 bytes are in code point order.
        (V::Text(a), V::Text(b)) => Some(a.as_bytes().cmp(b.as_bytes())),
        (V::Bool(a), V::Bool(b)) => Some(a.cmp(b)),
        (V::Date(a), V::Date(b)) => Some(a.cmp(b)),
        (V::Timestamp(a), V::Timestamp(b)) => Some((a.secs, a.nanos).cmp(&(b.secs, b.nanos))),
        (V::Bytes(a), V::Bytes(b)) => Some(a.cmp(b)),
        _ => panic!("{a:?} and {b:?} are not compared"),
    }
}

fn evaluate(expression: &RowExpr, names: &[String], row: &[Value]) -> Value {
    match expression {
        RowExpr::Field(name, _) => row[names.iter().position(|n| n == name).unwrap()].clone(),
        RowExpr::Literal(value, _) => value.clone(),
        RowExpr::Call(name, arguments, _) => {
            let values: Vec<Value> = arguments.iter().map(|a| evaluate(a, names, row)).collect();
            call(name, &values, &compared(arguments))
        }
    }
}

fn call(name: &str, values: &[Value], order: &Order) -> Value {
    if name == "and" || name == "or" {
        let deciding = Value::Bool(name == "or");
        if values.contains(&deciding) {
            return deciding;
        }
        if let Some(e) = values.iter().find(|v| is_error(v)) {
            return e.clone();
        }
        if values.contains(&Value::Null) {
            return Value::Null;
        }
        return Value::Bool(name == "and");
    }
    if let Some(e) = values.iter().find(|v| is_error(v)) {
        return e.clone();
    }
    if name == "has_value" {
        return Value::Bool(values[0] != Value::Null);
    }
    if values.contains(&Value::Null) {
        return Value::Null;
    }
    let ordered = |test: fn(Ordering) -> bool| {
        let found = match order {
            Order::Value => compare(&values[0], &values[1]),
            listed => Some(order_compare(&values[0], &values[1], listed)),
        };
        Value::Bool(found.is_some_and(test))
    };
    match (name, values) {
        ("not", [Value::Bool(b)]) => Value::Bool(!b),
        ("=", _) => ordered(Ordering::is_eq),
        ("!=", _) => Value::Bool(compare(&values[0], &values[1]) != Some(Ordering::Equal)),
        ("<", _) => ordered(Ordering::is_lt),
        ("<=", _) => ordered(Ordering::is_le),
        (">", _) => ordered(Ordering::is_gt),
        (">=", _) => ordered(Ordering::is_ge),
        ("starts_with", [Value::Text(a), Value::Text(b)]) => Value::Bool(a.starts_with(&**b)),
        ("contains", [Value::Text(a), Value::Text(b)]) => Value::Bool(a.contains(&**b)),
        ("+" | "-" | "*", [Value::Int(a), Value::Int(b)]) => {
            let result = match name {
                "+" => a.checked_add(*b),
                "-" => a.checked_sub(*b),
                _ => a.checked_mul(*b),
            };
            result.map_or_else(|| error("integer overflow"), Value::Int)
        }
        _ => panic!("{name} of {values:?}"),
    }
}

fn order_values(a: &Value, b: &Value, order: &Order, direction: Direction) -> Ordering {
    // Nulls are after every value ascending, and so first descending.
    let ascending = order_compare(a, b, order);
    match direction {
        Direction::Ascending => ascending,
        Direction::Descending => ascending.reverse(),
    }
}

/// Sorts rows that are in the order of their table, which ties keep.
fn sorted_by(request: &Request, names: &[String], rows: &mut [Vec<Value>]) {
    rows.sort_by(|a, b| {
        request
            .order
            .iter()
            .map(|(key, direction)| {
                let (a, b) = (evaluate(key, names, a), evaluate(key, names, b));
                order_values(&a, &b, &order_of(key.ty().domain()), *direction)
            })
            .find(|o| o.is_ne())
            .unwrap_or(Ordering::Equal)
    });
}

fn aggregate(aggregation: &Aggregation, names: &[String], rows: &[Vec<Value>]) -> Value {
    let Some(operand) = &aggregation.operand else {
        return Value::Int(rows.len() as i64);
    };
    // Nulls are left out.
    let values: Vec<Value> = rows
        .iter()
        .map(|r| evaluate(operand, names, r))
        .filter(|v| *v != Value::Null)
        .collect();
    if matches!(&*aggregation.function, "any" | "all") {
        // A deciding element decides even beside an error value.
        let deciding = Value::Bool(&*aggregation.function == "any");
        if values.contains(&deciding) {
            return deciding;
        }
        let failed = values.iter().find(|v| is_error(v)).cloned();
        return failed.unwrap_or_else(|| Value::Bool(&*aggregation.function == "all"));
    }
    if let Some(e) = values.iter().find(|v| is_error(v)) {
        return e.clone();
    }
    let decimal = matches!(aggregation.ty.domain(), Domain::Decimal { .. });
    match &*aggregation.function {
        "sum" if decimal => {
            let mut sum = Decimal::ZERO;
            for value in &values {
                let value = match value {
                    Value::Decimal(d) => *d,
                    Value::Int(n) => Decimal::from(*n),
                    other => panic!("{other:?}"),
                };
                // As NQL adds, rounding what 38 digits do not hold.
                match sum.rounded_add(&value) {
                    Some(next) => sum = next,
                    None => return error("integer overflow"),
                }
            }
            Value::Decimal(sum)
        }
        "sum" => {
            let sum: i128 = values.iter().map(|v| i128::from(int(v))).sum();
            i64::try_from(sum).map_or_else(|_| error("integer overflow"), Value::Int)
        }
        "avg" if values.is_empty() => Value::Null,
        "avg" => {
            let sum = values.iter().fold(0.0, |sum, v| sum + int(v) as f64);
            Value::Float(sum / values.len() as f64)
        }
        name => {
            let wanted = if name == "min" {
                Ordering::Less
            } else {
                Ordering::Greater
            };
            let order = order_of(aggregation.operand.as_ref().unwrap().ty().domain());
            values
                .into_iter()
                .reduce(|best, v| match order_compare(&v, &best, &order) {
                    found if found == wanted => v,
                    _ => best,
                })
                .unwrap_or(Value::Null)
        }
    }
}

fn int(value: &Value) -> i64 {
    match value {
        Value::Int(n) => *n,
        other => panic!("{other:?} is not an int"),
    }
}

/// The rows of one key that pass the filter; an error where the condition of
/// any of them is one.
fn filtered(
    request: &Request,
    names: &[String],
    rows: &[Vec<Value>],
) -> std::result::Result<Vec<Vec<Value>>, ()> {
    let mut kept = Vec::new();
    let mut failed = false;
    for row in rows {
        let values: Vec<Value> = request
            .filter
            .iter()
            .map(|condition| evaluate(condition, names, row))
            .collect();
        // A row that one condition drops raises nothing in another.
        let dropped = values
            .iter()
            .any(|v| matches!(v, Value::Bool(false) | Value::Null));
        if dropped {
            continue;
        }
        if values.iter().any(is_error) {
            failed = true;
        } else {
            kept.push(row.clone());
        }
    }
    if failed {
        Err(())
    } else {
        Ok(kept)
    }
}

// --- Comparing ----------------------------------------------------------------

/// A row as the request leaves it, to compare.
fn shown(request: &Request, names: &[String], row: &[Value]) -> String {
    let values: Vec<String> = names
        .iter()
        .zip(row)
        .map(|(name, value)| match value {
            _ if !request.uses(name) => "-".to_string(),
            Value::Error(_) => "error".to_string(),
            value => format!("{value:?}"),
        })
        .collect();
    values.join(" | ")
}

fn sorted(request: &Request, names: &[String], rows: &[Vec<Value>]) -> Vec<String> {
    let mut shown: Vec<String> = rows.iter().map(|r| shown(request, names, r)).collect();
    shown.sort();
    shown
}

/// Errors are alike whatever they say, and a zero whatever its sign.
fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Error(_), Value::Error(_)) => true,
        (Value::Float(a), Value::Float(b)) => a == b || (a.is_nan() && b.is_nan()),
        _ => a == b,
    }
}

fn check_rows(
    request: &Request,
    names: &[String],
    all: &[Vec<Value>],
    found: &[Vec<Value>],
    exactly: bool,
) -> std::result::Result<(), String> {
    if !exactly {
        // What the plan makes of the rows must be what it makes of all.
        let expected = filtered(request, names, all).map(|r| sorted(request, names, &r));
        let again = filtered(request, names, found).map(|r| sorted(request, names, &r));
        return (expected == again)
            .then_some(())
            .ok_or_else(|| format!("expected {expected:?}\nfiltered again {again:?}"));
    }
    let Ok(mut kept) = filtered(request, names, all) else {
        return Err("accepted exactly, where the filter is an error".to_string());
    };
    sorted_by(request, names, &mut kept);
    if let Some(limit) = request.limit {
        kept = taken(kept, limit);
    }
    // The very rows, in the very order: that of the table where none is asked
    // for, and among ties.
    let shown = |rows: &[Vec<Value>]| -> Vec<String> {
        rows.iter()
            .map(|r| self::shown(request, names, r))
            .collect()
    };
    let (expected, found) = (shown(&kept), shown(found));
    (expected == found)
        .then_some(())
        .ok_or_else(|| format!("expected {expected:?}\nfound {found:?}"))
}

fn taken(rows: Vec<Vec<Value>>, limit: Limit) -> Vec<Vec<Value>> {
    rows.into_iter()
        .skip(limit.skip as usize)
        .take(limit.take.map_or(usize::MAX, |n| n as usize))
        .collect()
}

fn check_aggregates(
    request: &Request,
    names: &[String],
    all: &[Vec<Value>],
    found: &[Vec<Value>],
) -> std::result::Result<(), String> {
    let list = request.aggregate.as_ref().unwrap();
    let Ok(mut kept) = filtered(request, names, all) else {
        return Err("accepted exactly, where the filter is an error".to_string());
    };
    if let Some(limit) = request.limit {
        sorted_by(request, names, &mut kept);
        kept = taken(kept, limit);
    }
    let expected: Vec<Value> = list.iter().map(|a| aggregate(a, names, &kept)).collect();
    // A key with no rows may be left out.
    if found.is_empty() && !request.by.is_empty() && kept.is_empty() {
        return Ok(());
    }
    let [row] = found else {
        return Err(format!("{} rows of aggregates", found.len()));
    };
    let same =
        row.len() == expected.len() && row.iter().zip(&expected).all(|(a, b)| same_value(a, b));
    same.then_some(())
        .ok_or_else(|| format!("expected {expected:?}, found {row:?}"))
}

// --- Generating requests ------------------------------------------------------

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }

    fn of<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

struct Column {
    name: String,
    ty: PrimitiveType,
    optional: bool,
    /// Its present values, without errors.
    values: Vec<Value>,
}

impl Column {
    fn field(&self) -> RowExpr {
        RowExpr::Field(self.name.clone(), self.ty.clone())
    }

    fn family(&self) -> &'static str {
        match self.ty.domain() {
            Domain::Integer { .. } | Domain::Decimal { .. } | Domain::Float { .. } => "number",
            Domain::Text { .. } | Domain::OneOf(_) => "text",
            Domain::Bool => "bool",
            Domain::Date => "date",
            Domain::Timestamp { zoned: true, .. } => "timestamptz",
            Domain::Timestamp { zoned: false, .. } => "timestamp",
            Domain::Bytes { .. } => "bytes",
            _ => "other",
        }
    }

    fn integer(&self) -> bool {
        matches!(self.ty.domain(), Domain::Integer { .. })
    }
}

fn boolean(name: &str, arguments: Vec<RowExpr>) -> RowExpr {
    RowExpr::Call(name.into(), arguments, PrimitiveType::bool())
}

struct Generator<'a> {
    columns: &'a [Column],
    random: Random,
}

impl Generator<'_> {
    fn column(&mut self) -> usize {
        self.random.below(self.columns.len())
    }

    /// A literal to compare with `column`.
    fn literal(&mut self, column: usize) -> RowExpr {
        let column = &self.columns[column];
        if column.values.is_empty() || self.random.one_in(25) {
            return RowExpr::Literal(Value::Null, column.ty.clone());
        }
        let numbers = column.family() == "number";
        if numbers && self.random.one_in(3) {
            // A number of another type.
            let std = |name| PrimitiveType::new(name);
            return match self.random.below(3) {
                0 => {
                    let n = *self
                        .random
                        .of(&[0, 1, -1, 2, 41, i64::MAX, 9_007_199_254_740_993]);
                    RowExpr::Literal(Value::Int(n), std("int"))
                }
                1 => {
                    let x = *self.random.of(&[
                        0.0,
                        0.1,
                        1.5,
                        -1.0,
                        9_007_199_254_740_992.0,
                        f64::NAN,
                        f64::INFINITY,
                        1e300,
                    ]);
                    RowExpr::Literal(Value::Float(x), std("float"))
                }
                _ => {
                    let d = self.random.of(&[
                        "0.1",
                        "1.50",
                        "2",
                        "-1",
                        "0.10000000000000000000001",
                        "12345678901234567890.123456789",
                    ]);
                    RowExpr::Literal(Value::Decimal(d.parse().unwrap()), std("decimal"))
                }
            };
        }
        let value = self.random.of(&column.values).clone();
        // A part of a text, to start with or contain; but a text beside an enum
        // is one of its labels.
        let listed = matches!(column.ty.domain(), Domain::OneOf(_));
        let value = match value {
            Value::Text(text) if !listed && self.random.one_in(3) => {
                let end = self.random.below(text.chars().count() + 1);
                Value::Text(text.chars().take(end).collect::<String>().into())
            }
            value => value,
        };
        RowExpr::Literal(value, column.ty.clone())
    }

    /// Integer arithmetic on a column.
    fn arithmetic(&mut self, column: usize) -> RowExpr {
        let name = *self.random.of(&["+", "-", "*"]);
        let other = self.column();
        let right = if self.columns[other].integer() && self.random.one_in(2) {
            self.columns[other].field()
        } else {
            let n = *self.random.of(&[0, 1, -1, 3, 1000]);
            RowExpr::Literal(Value::Int(n), PrimitiveType::new("int"))
        };
        let left = self.columns[column].field();
        RowExpr::Call(name.into(), vec![left, right], PrimitiveType::new("int"))
    }

    fn comparison(&mut self) -> RowExpr {
        let column = self.column();
        let family = self.columns[column].family();
        if family == "other" {
            // Only what every family has, on its own type.
            let name = *self.random.of(&["=", "!=", "<", ">="]);
            let arguments = vec![self.columns[column].field(), self.literal(column)];
            return boolean(name, arguments);
        }
        if family == "text" && self.random.one_in(3) {
            let name = *self.random.of(&["starts_with", "contains"]);
            let arguments = vec![self.columns[column].field(), self.literal(column)];
            return boolean(name, arguments);
        }
        let name = *self.random.of(&["=", "!=", "<", "<=", ">", ">="]);
        let left = if self.columns[column].integer() && self.random.one_in(6) {
            self.arithmetic(column)
        } else {
            self.columns[column].field()
        };
        let others: Vec<usize> = (0..self.columns.len())
            .filter(|&i| self.columns[i].family() == family)
            .collect();
        let right = if self.random.one_in(4) {
            self.columns[*self.random.of(&others)].field()
        } else {
            self.literal(column)
        };
        let mut arguments = vec![left, right];
        if self.random.one_in(8) {
            arguments.reverse();
        }
        boolean(name, arguments)
    }

    fn condition(&mut self, depth: usize) -> RowExpr {
        match self.random.below(if depth < 2 { 10 } else { 7 }) {
            0 => {
                let column = self.column();
                boolean("has_value", vec![self.columns[column].field()])
            }
            1..=6 => {
                let bools: Vec<usize> = (0..self.columns.len())
                    .filter(|&i| self.columns[i].family() == "bool")
                    .collect();
                if !bools.is_empty() && self.random.one_in(12) {
                    self.columns[*self.random.of(&bools)].field()
                } else {
                    self.comparison()
                }
            }
            7 => boolean("not", vec![self.condition(depth + 1)]),
            n => {
                let name = if n == 8 { "and" } else { "or" };
                let arguments = vec![self.condition(depth + 1), self.condition(depth + 1)];
                boolean(name, arguments)
            }
        }
    }

    fn aggregation(&mut self, i: usize, filter: &mut Vec<RowExpr>) -> Aggregation {
        let name = *self
            .random
            .of(&["count", "sum", "min", "max", "avg", "any", "all"]);
        let column = self.column();
        let target = &self.columns[column];
        let int = PrimitiveType::new("int");
        let (operand, ty) = match name {
            "count" => (None, int),
            "sum" if target.integer() && self.random.one_in(4) => {
                (Some(self.arithmetic(column)), int)
            }
            "sum" if matches!(target.ty.domain(), Domain::Decimal { .. }) => {
                (Some(target.field()), PrimitiveType::new("decimal"))
            }
            "sum" => (Some(target.field()), int),
            "avg" => (Some(target.field()), PrimitiveType::new("float")),
            "any" | "all" => {
                let condition = if target.family() == "bool" && self.random.one_in(2) {
                    target.field()
                } else {
                    self.comparison()
                };
                (Some(condition), PrimitiveType::bool())
            }
            _ => (Some(target.field()), target.ty.clone()),
        };
        // What the language would not type is not asked for.
        let numeric = match name {
            "sum" => matches!(
                self.columns[column].ty.domain(),
                Domain::Integer { .. } | Domain::Decimal { .. } | Domain::Float { .. }
            ),
            "avg" => self.columns[column].integer(),
            _ => true,
        };
        let (name, operand, ty) = if numeric {
            (name, operand, ty)
        } else {
            ("count", None, PrimitiveType::new("int"))
        };
        if let Some(operand) = &operand {
            for field in operand.fields() {
                let column = self.columns.iter().find(|c| c.name == field).unwrap();
                if column.optional && self.random.one_in(4) {
                    filter.push(boolean("has_value", vec![column.field()]));
                }
            }
        }
        Aggregation {
            name: format!("a{i}"),
            function: name.into(),
            operand,
            ty,
            empty: match name {
                "count" | "sum" => Value::Int(0),
                "any" => Value::Bool(false),
                "all" => Value::Bool(true),
                _ => Value::Null,
            },
        }
    }

    fn request(&mut self, by: &[&str]) -> Request {
        let mut request = Request::default();
        if !by.is_empty() && self.random.one_in(2) {
            request.by = vec![self.random.of(by).to_string()];
        }
        for _ in 0..*self.random.of(&[0, 0, 1, 1, 2]) {
            let condition = self.condition(0);
            request.filter.push(condition);
        }
        let aggregate = self.random.one_in(3);
        if self.random.one_in(if aggregate { 4 } else { 2 }) {
            for _ in 0..1 + self.random.below(2) {
                let column = self.column();
                let expression = if self.random.one_in(10) {
                    self.comparison()
                } else {
                    self.columns[column].field()
                };
                let direction = *self
                    .random
                    .of(&[Direction::Ascending, Direction::Descending]);
                request.order.push((expression, direction));
            }
        }
        if self.random.one_in(if aggregate { 4 } else { 3 }) {
            request.limit = Some(Limit {
                skip: *self.random.of(&[0, 0, 1, 3, 1000]),
                take: *self
                    .random
                    .of(&[None, Some(0), Some(1), Some(5), Some(u64::MAX)]),
            });
        }
        if aggregate {
            let mut list = Vec::new();
            for i in 0..1 + self.random.below(3) {
                list.push(self.aggregation(i, &mut request.filter));
            }
            request.aggregate = Some(list);
        } else if self.random.one_in(3) {
            // As a plan names them: a filter it may have to run again reads
            // its fields.
            let again: Vec<&str> = request.filter.iter().flat_map(RowExpr::fields).collect();
            let fields = self
                .columns
                .iter()
                .filter(|c| again.contains(&c.name.as_str()) || self.random.one_in(2))
                .map(|c| c.name.clone())
                .collect();
            request.fields = Some(fields);
        }
        request
    }
}

// --- The test -----------------------------------------------------------------

#[derive(Debug, Default)]
pub struct Tally {
    pub exactly: usize,
    pub at_least: usize,
    pub refused: usize,
    pub aggregates: usize,
    pub keyed: usize,
    pub ordered: usize,
}

/// Checks `count` generated requests on the table `source`, whose links could
/// read it by any of `by`.
pub fn run(source: &Source, by: &[&str], seed: u64, count: usize) -> Tally {
    let fields = struct_element(&source.ty).fields.clone();
    let names: Vec<String> = fields.iter().map(|f| f.name.clone()).collect();
    let everything = source
        .reader
        .read(&[Vec::new()], &Request::default(), &Run::new())
        .unwrap()
        .collect_rows()
        .unwrap();
    let rows: Vec<Vec<Value>> = everything
        .into_iter()
        .map(|row| match row {
            Value::Struct(values) => values,
            other => panic!("{other:?}"),
        })
        .collect();
    let columns: Vec<Column> = fields
        .iter()
        .enumerate()
        .filter_map(|(i, field)| {
            let ty = field.ty.kind.as_primitive()?.clone();
            if *ty.domain() == Domain::Dynamic {
                return None;
            }
            let values = rows
                .iter()
                .map(|row| row[i].clone())
                .filter(|v| !matches!(v, Value::Null | Value::Error(_)))
                .collect();
            Some(Column {
                name: field.name.clone(),
                ty,
                optional: field.ty.optional,
                values,
            })
        })
        .collect();
    let mut generator = Generator {
        columns: &columns,
        random: Random(seed),
    };
    let mut tally = Tally::default();
    let mut failures = BTreeMap::new();
    for _ in 0..count {
        let request = generator.request(by);
        let accept = source.reader.accept(&request);
        if accept == Accept::No {
            tally.refused += 1;
            continue;
        }
        match accept {
            Accept::Exactly => tally.exactly += 1,
            _ => tally.at_least += 1,
        }
        tally.aggregates += usize::from(request.aggregate.is_some());
        tally.keyed += usize::from(!request.by.is_empty());
        tally.ordered += usize::from(!request.order.is_empty());

        // The keys, with the rows NQL pairs with each.
        let mut keys: Vec<Vec<Value>> = vec![Vec::new()];
        let mut groups = vec![rows.clone()];
        if let Some(by) = request.by.first() {
            let at = names.iter().position(|n| n == by).unwrap();
            let column = columns.iter().find(|c| &c.name == by).unwrap();
            let mut wanted: Vec<Value> = Vec::new();
            for _ in 0..generator.random.below(6) {
                if column.values.is_empty() {
                    break;
                }
                let key = generator.random.of(&column.values).clone();
                if !wanted.contains(&key) && compare(&key, &key).is_some() {
                    wanted.push(key);
                }
            }
            groups = wanted
                .iter()
                .map(|key| {
                    let pairs = |row: &&Vec<Value>| {
                        let value = &row[at];
                        !matches!(value, Value::Null | Value::Error(_))
                            && compare(value, key) == Some(Ordering::Equal)
                    };
                    rows.iter().filter(pairs).cloned().collect()
                })
                .collect();
            keys = wanted.into_iter().map(|key| vec![key]).collect();
        }

        let mut found = vec![Vec::new(); keys.len()];
        let read = source.reader.read(&keys, &request, &Run::new());
        let batches = read
            .unwrap_or_else(|e| panic!("{e}\n{}\n{request:?}", source.reader.describe(&request)));
        for batch in batches {
            for (key, row) in batch.unwrap().into_keyed() {
                let Value::Struct(values) = row else {
                    panic!("a row is a struct")
                };
                found[key].push(values);
            }
        }
        for (all, found) in groups.iter().zip(&found) {
            let checked = if request.aggregate.is_some() {
                assert_eq!(accept, Accept::Exactly, "aggregates are exact or refused");
                check_aggregates(&request, &names, all, found)
            } else {
                check_rows(&request, &names, all, found, accept == Accept::Exactly)
            };
            if let Err(problem) = checked {
                let sql = source.reader.describe(&request);
                failures
                    .entry(sql)
                    .or_insert((problem, format!("{request:?}")));
            }
        }
    }
    for (sql, (problem, request)) in failures.iter().take(5) {
        eprintln!("\n{sql}\n{problem}\n{request}");
    }
    assert!(failures.is_empty(), "{} requests differ", failures.len());
    println!("{tally:?}");
    tally
}
