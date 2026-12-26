//! An aggregate's value kept as its elements come and go.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::plan::functions::AggregateSignature;
use crate::types::ty::element_kind;
use crate::types::value::Value;

use super::derived::Total;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Count,
    Sum,
    Avg,
    Any,
    All,
}

/// The state of `count`, `sum`, `avg`, `any` or `all` over elements that are
/// added and taken out again, in any order. Its `value` is what the
/// signature's kernel gives of the elements in it; null elements are skipped,
/// except by `count`. Of several error messages among the elements, it gives
/// the least.
#[derive(Clone, Debug)]
pub struct Accumulator {
    kind: Kind,
    signature: AggregateSignature,
    /// Elements that are neither null nor an error.
    present: i64,
    nulls: i64,
    /// How many elements are each error.
    errors: BTreeMap<Arc<str>, i64>,
    /// The elements of `any` and `all` that are true.
    trues: i64,
    total: Total,
}

impl Accumulator {
    /// An accumulator of no elements; None for an aggregate that needs more
    /// than a few numbers (`min`, `max`, `single`). The elements to add are
    /// of `signature.element`, after its cast where it has one.
    pub fn new(signature: &AggregateSignature) -> Option<Accumulator> {
        let kind = match signature.declared_by.name() {
            "count" => Kind::Count,
            "sum" => Kind::Sum,
            "avg" => Kind::Avg,
            "any" => Kind::Any,
            "all" => Kind::All,
            _ => return None,
        };
        Some(Accumulator {
            kind,
            signature: signature.clone(),
            present: 0,
            nulls: 0,
            errors: BTreeMap::new(),
            trues: 0,
            total: Total::default(),
        })
    }

    /// The aggregate it is of.
    pub fn signature(&self) -> &AggregateSignature {
        &self.signature
    }

    pub fn add(&mut self, element: &Value) {
        self.change(element, 1);
    }

    /// Takes out an element that was added.
    pub fn sub(&mut self, element: &Value) {
        self.change(element, -1);
    }

    fn change(&mut self, element: &Value, by: i64) {
        match element {
            Value::Null => self.nulls += by,
            Value::Error(message) => self.change_errors(message, by),
            present => {
                self.present += by;
                match self.kind {
                    Kind::Count => {}
                    Kind::Sum | Kind::Avg if by > 0 => {
                        self.total.add(std::slice::from_ref(present));
                    }
                    Kind::Sum | Kind::Avg => self.total.sub(std::slice::from_ref(present)),
                    Kind::Any | Kind::All => {
                        let Value::Bool(truth) = present else {
                            panic!("{present:?} is not a value of bool");
                        };
                        if *truth {
                            self.trues += by;
                        }
                    }
                }
            }
        }
    }

    fn change_errors(&mut self, message: &Arc<str>, by: i64) {
        let count = self.errors.entry(message.clone()).or_insert(0);
        *count += by;
        if *count == 0 {
            self.errors.remove(message);
        }
    }

    /// Takes in the elements of another accumulator of the same signature.
    pub fn merge(&mut self, other: &Accumulator) {
        assert_eq!(
            self.kind, other.kind,
            "accumulators of different aggregates"
        );
        self.present += other.present;
        self.nulls += other.nulls;
        for (message, by) in &other.errors {
            self.change_errors(message, *by);
        }
        self.trues += other.trues;
        self.total.merge(&other.total);
    }

    pub fn value(&self) -> Value {
        let error = self.errors.keys().next().cloned().map(Value::Error);
        let element = || {
            element_kind(&self.signature.element)
                .as_primitive()
                .expect("an element of numbers")
        };
        let computed = |result: Result<Value, String>| {
            result.unwrap_or_else(|message| Value::Error(message.into()))
        };
        match self.kind {
            Kind::Count => {
                let errors: i64 = self.errors.values().sum();
                Value::Int(self.present + self.nulls + errors)
            }
            Kind::Sum => {
                error.unwrap_or_else(|| computed(self.total.sum(element(), &self.signature.kernel)))
            }
            Kind::Avg => error.unwrap_or_else(|| computed(self.total.mean(element()))),
            // One element that decides does so whatever the errors.
            Kind::Any if self.trues > 0 => Value::Bool(true),
            Kind::All if self.present > self.trues => Value::Bool(false),
            Kind::Any => error.unwrap_or(Value::Bool(false)),
            Kind::All => error.unwrap_or(Value::Bool(true)),
        }
    }

    /// `{present, nulls, errors: list({message, count}), trues, total}`.
    pub fn to_value(&self) -> Value {
        let errors = self.errors.iter().map(|(message, count)| {
            Value::Struct(vec![Value::Text(message.clone()), Value::Int(*count)])
        });
        Value::Struct(vec![
            Value::Int(self.present),
            Value::Int(self.nulls),
            Value::List(errors.collect()),
            Value::Int(self.trues),
            self.total.to_value(),
        ])
    }

    /// The accumulator of `signature` that `to_value` wrote; None for another
    /// value.
    pub fn from_value(signature: &AggregateSignature, value: &Value) -> Option<Accumulator> {
        let mut accumulator = Accumulator::new(signature)?;
        let Value::Struct(fields) = value else {
            return None;
        };
        let [Value::Int(present), Value::Int(nulls), Value::List(errors), Value::Int(trues), total] =
            fields.as_slice()
        else {
            return None;
        };
        for error in errors {
            let Value::Struct(error) = error else {
                return None;
            };
            let [Value::Text(message), Value::Int(count)] = error.as_slice() else {
                return None;
            };
            accumulator.errors.insert(message.clone(), *count);
        }
        accumulator.present = *present;
        accumulator.nulls = *nulls;
        accumulator.trues = *trues;
        accumulator.total = Total::from_value(total)?;
        Some(accumulator)
    }
}
