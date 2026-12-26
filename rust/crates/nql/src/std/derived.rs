//! The signatures of operators and aggregates for types the standard ones
//! declare none for, derived from what the types hold: numbers of any domain,
//! texts, times and bytes.

use std::cmp::Ordering;

use crate::plan::derive::{common_primitive, implicitly};
use crate::plan::functions::{Fold, Kernel, Signature, Underived};
use crate::types::decimal::Decimal;
use crate::types::domain::{convert, holds, Domain};
use crate::types::element::PrimitiveType;
use crate::types::time::Timestamp;
use crate::types::value::Value;

use super::operators::{float_mod, logical};
use super::types::float;

type KernelResult = Result<Value, String>;
type Derived = Result<Signature<Kernel>, Underived>;

const DIVISION_BY_ZERO: &str = "division by zero";
const MODULO_BY_ZERO: &str = "modulo by zero";

// --- What a domain is ----------------------------------------------------------

fn is_float(ty: &PrimitiveType) -> bool {
    matches!(ty.domain(), Domain::Float { .. })
}

fn is_number(ty: &PrimitiveType) -> bool {
    matches!(
        ty.domain(),
        Domain::Integer { .. } | Domain::Decimal { .. } | Domain::Float { .. }
    )
}

fn is_text(ty: &PrimitiveType) -> bool {
    matches!(ty.domain(), Domain::Text { .. } | Domain::OneOf(_))
}

fn is_time(ty: &PrimitiveType) -> bool {
    matches!(ty.domain(), Domain::Date | Domain::Timestamp { .. })
}

fn is_bool(ty: &PrimitiveType) -> bool {
    *ty.domain() == Domain::Bool
}

fn is_ordered(ty: &PrimitiveType) -> bool {
    is_number(ty) || is_text(ty) || is_time(ty)
}

// --- Values ----------------------------------------------------------------------

fn to_float(value: &Value) -> f64 {
    match value {
        Value::Int(n) => *n as f64,
        Value::Float(x) => *x,
        Value::Decimal(d) => d.to_f64(),
        other => panic!("{other:?} is not a number"),
    }
}

fn to_decimal(value: &Value) -> Decimal {
    match value {
        Value::Int(n) => Decimal::from(*n),
        Value::Decimal(d) => *d,
        other => panic!("{other:?} is not an exact number"),
    }
}

/// How two values of types that compare are ordered; None with a NaN. Exact
/// numbers compare by value, with a float both are floats; a date is the
/// timestamp of its midnight.
fn order(a: &Value, b: &Value) -> Option<Ordering> {
    use Value as V;
    let time = |value: &Value| match value {
        V::Date(days) => Timestamp::from_date(*days),
        V::Timestamp(t) => *t,
        other => panic!("{other:?} is not a time"),
    };
    match (a, b) {
        (V::Text(a), V::Text(b)) => Some(a.cmp(b)),
        (V::Bytes(a), V::Bytes(b)) => Some(a.cmp(b)),
        (V::Bool(a), V::Bool(b)) => Some(a.cmp(b)),
        (V::Date(_) | V::Timestamp(_), _) => Some(time(a).cmp(&time(b))),
        (V::Float(_), _) | (_, V::Float(_)) => to_float(a).partial_cmp(&to_float(b)),
        _ => Some(to_decimal(a).cmp(&to_decimal(b))),
    }
}

/// What an exact result outside `ty`'s domain says.
fn out_of_range(ty: &PrimitiveType) -> String {
    match ty.domain() {
        Domain::Integer { .. } => "integer overflow".to_string(),
        _ => format!("out of range for {}", ty.qualified_name()),
    }
}

/// The exact number `d`, None for one that no decimal holds, as `ty` holds it.
fn exact(d: Option<Decimal>, ty: &PrimitiveType) -> KernelResult {
    let value = Value::Decimal(d.ok_or_else(|| out_of_range(ty))?);
    if !holds(ty.domain(), &value) {
        return Err(out_of_range(ty));
    }
    convert(&value, &Domain::decimal(), ty.domain(), ty.qualified_name())
}

/// The float `x` as `ty`, a float type, holds it.
fn inexact(x: f64, ty: &PrimitiveType) -> Value {
    match ty.domain() {
        Domain::Float { bits: 32 } => Value::Float(f64::from(x as f32)),
        _ => Value::Float(x),
    }
}

// --- Operators -------------------------------------------------------------------

fn binary(types: &[&PrimitiveType], result: PrimitiveType, kernel: Kernel) -> Derived {
    let [left, right] = types else {
        return Err(Underived::NotTaken);
    };
    Ok(Signature::new(
        &[("left", (*left).clone()), ("right", (*right).clone())],
        result,
        kernel,
    ))
}

fn unary(operand: &PrimitiveType, result: PrimitiveType, kernel: Kernel) -> Derived {
    Ok(Signature::new(
        &[("operand", operand.clone())],
        result,
        kernel,
    ))
}

/// The two operands of a binary arithmetic operator, both numbers.
fn numbers<'t>(
    types: &[&'t PrimitiveType],
) -> Result<(&'t PrimitiveType, &'t PrimitiveType), Underived> {
    match types {
        [a, b] if is_number(a) && is_number(b) => Ok((a, b)),
        _ => Err(Underived::NotTaken),
    }
}

/// `+ - * // %` of two numbers, in the common type of the types they widen to.
fn arithmetic(
    types: &[&PrimitiveType],
    exactly: fn(&Decimal, &Decimal) -> Option<Decimal>,
    floating: fn(f64, f64) -> f64,
    by_zero: Option<&'static str>,
) -> Derived {
    let (a, b) = numbers(types)?;
    let ty = common_primitive(&[a.widest(), b.widest()]).ok_or(Underived::NoCommonType)?;
    let result = ty.clone();
    let kernel = Kernel::new(move |operands: &[&Value]| {
        let (a, b) = (operands[0], operands[1]);
        if let Some(message) = by_zero {
            if to_float(b) == 0.0 {
                return Err(message.to_string());
            }
        }
        if is_float(&ty) {
            return Ok(inexact(floating(to_float(a), to_float(b)), &ty));
        }
        exact(exactly(&to_decimal(a), &to_decimal(b)), &ty)
    });
    binary(types, result, kernel)
}

pub fn add(types: &[&PrimitiveType]) -> Derived {
    arithmetic(types, Decimal::checked_add, |a, b| a + b, None)
}

pub fn mul(types: &[&PrimitiveType]) -> Derived {
    arithmetic(types, Decimal::checked_mul, |a, b| a * b, None)
}

/// Subtraction, and negation with one operand.
pub fn sub(types: &[&PrimitiveType]) -> Derived {
    let [a] = types else {
        return arithmetic(types, Decimal::checked_sub, |a, b| a - b, None);
    };
    if !is_number(a) {
        return Err(Underived::NotTaken);
    }
    let ty = a.widest().clone();
    let result = ty.clone();
    let kernel = Kernel::new(move |operands: &[&Value]| {
        if is_float(&ty) {
            return Ok(inexact(-to_float(operands[0]), &ty));
        }
        exact(to_decimal(operands[0]).checked_neg(), &ty)
    });
    unary(a, result, kernel)
}

pub fn floor_div(types: &[&PrimitiveType]) -> Derived {
    arithmetic(
        types,
        Decimal::checked_floor_div,
        |a, b| ((a - float_mod(a, b)) / b).round(),
        Some(DIVISION_BY_ZERO),
    )
}

pub fn modulo(types: &[&PrimitiveType]) -> Derived {
    arithmetic(
        types,
        Decimal::checked_modulo,
        float_mod,
        Some(MODULO_BY_ZERO),
    )
}

/// `/`: a float where one is a float; two integers give a `float`; else the
/// common decimal type.
pub fn divide(types: &[&PrimitiveType]) -> Derived {
    let (a, b) = numbers(types)?;
    let integers = |t: &PrimitiveType| matches!(t.domain(), Domain::Integer { .. });
    let common = common_primitive(&[a.widest(), b.widest()]);
    let ty = if is_float(a) || is_float(b) {
        match common.filter(is_float) {
            Some(common) => common,
            None if is_float(a) => a.widest().clone(),
            None => b.widest().clone(),
        }
    } else if integers(a) && integers(b) {
        float()
    } else {
        common.ok_or(Underived::NoCommonType)?
    };
    let result = ty.clone();
    let kernel = Kernel::new(move |operands: &[&Value]| {
        let (a, b) = (operands[0], operands[1]);
        if to_float(b) == 0.0 {
            return Err(DIVISION_BY_ZERO.to_string());
        }
        if is_float(&ty) {
            return Ok(inexact(to_float(a) / to_float(b), &ty));
        }
        exact(to_decimal(a).checked_div(&to_decimal(b)), &ty)
    });
    binary(types, result, kernel)
}

/// A comparison of two operands that `taken` accepts, true where `holds` of
/// their order.
fn comparison(
    types: &[&PrimitiveType],
    taken: fn(&PrimitiveType, &PrimitiveType) -> bool,
    holds: fn(Option<Ordering>) -> bool,
) -> Derived {
    let [a, b] = types else {
        return Err(Underived::NotTaken);
    };
    if !taken(a, b) {
        return Err(Underived::NotTaken);
    }
    let kernel = Kernel::new(move |operands: &[&Value]| {
        Ok(Value::Bool(holds(order(operands[0], operands[1]))))
    });
    binary(types, PrimitiveType::bool(), kernel)
}

/// `= !=` take two of one family, or of one domain.
fn equatable(a: &PrimitiveType, b: &PrimitiveType) -> bool {
    let bytes = |t: &PrimitiveType| matches!(t.domain(), Domain::Bytes { .. });
    let family = [is_number, is_text, is_time, is_bool, bytes]
        .iter()
        .any(|of| of(a) && of(b));
    let one = a.domain() == b.domain() && !matches!(a.domain(), Domain::Type | Domain::Dynamic);
    family || one
}

/// `< <= > >=` take two numbers, texts or times.
fn comparable(a: &PrimitiveType, b: &PrimitiveType) -> bool {
    [is_number, is_text, is_time]
        .iter()
        .any(|of| of(a) && of(b))
}

macro_rules! comparisons {
    ($($name:ident, $taken:ident, $holds:expr;)*) => {
        $(pub fn $name(types: &[&PrimitiveType]) -> Derived {
            comparison(types, $taken, $holds)
        })*
    };
}

comparisons! {
    eq, equatable, |o| o == Some(Ordering::Equal);
    ne, equatable, |o| o != Some(Ordering::Equal);
    lt, comparable, |o| o == Some(Ordering::Less);
    le, comparable, |o| matches!(o, Some(Ordering::Less | Ordering::Equal));
    gt, comparable, |o| o == Some(Ordering::Greater);
    ge, comparable, |o| matches!(o, Some(Ordering::Greater | Ordering::Equal));
}

/// `and` and `or` of two bools of any package.
fn connective(types: &[&PrimitiveType], deciding: bool) -> Derived {
    let [a, b] = types else {
        return Err(Underived::NotTaken);
    };
    if !(is_bool(a) && is_bool(b)) {
        return Err(Underived::NotTaken);
    }
    let kernel =
        Kernel::new(move |operands: &[&Value]| logical(deciding, operands[0], operands[1]));
    binary(types, PrimitiveType::bool(), kernel)
}

pub fn and(types: &[&PrimitiveType]) -> Derived {
    connective(types, false)
}

pub fn or(types: &[&PrimitiveType]) -> Derived {
    connective(types, true)
}

pub fn not(types: &[&PrimitiveType]) -> Derived {
    let [a] = types else {
        return Err(Underived::NotTaken);
    };
    if !is_bool(a) {
        return Err(Underived::NotTaken);
    }
    let kernel = Kernel::new(|operands: &[&Value]| super::operators::not(operands[0]));
    unary(a, PrimitiveType::bool(), kernel)
}

// --- Aggregates ------------------------------------------------------------------

/// An aggregate's derived signature for elements of one type: the result's
/// element type and the fold.
pub type DeriveFold = fn(&PrimitiveType) -> Option<(PrimitiveType, Fold)>;

fn float_total(values: &[Value]) -> f64 {
    values.iter().fold(0.0, |total, v| total + to_float(v))
}

fn exact_total(values: &[Value]) -> Option<Decimal> {
    values
        .iter()
        .try_fold(Decimal::ZERO, |total, v| total.checked_add(&to_decimal(v)))
}

/// The sum of numbers, in the type the element widens to.
pub fn sum(element: &PrimitiveType) -> Option<(PrimitiveType, Fold)> {
    if !is_number(element) {
        return None;
    }
    let ty = element.widest().clone();
    let result = ty.clone();
    let fold = Fold::new(move |values: &[Value]| {
        if is_float(&ty) {
            return Ok(inexact(float_total(values), &ty));
        }
        exact(exact_total(values), &ty)
    });
    Some((result, fold))
}

/// The first of the least (`wanted` `Less`) or greatest elements.
fn extreme(element: &PrimitiveType, wanted: Ordering) -> Option<(PrimitiveType, Fold)> {
    if !is_ordered(element) {
        return None;
    }
    let fold = Fold::new(move |values: &[Value]| {
        let found = values.iter().reduce(|current, value| {
            if order(value, current) == Some(wanted) {
                value
            } else {
                current
            }
        });
        Ok(found.cloned().unwrap_or(Value::Null))
    });
    Some((element.clone(), fold))
}

pub fn min(element: &PrimitiveType) -> Option<(PrimitiveType, Fold)> {
    extreme(element, Ordering::Less)
}

pub fn max(element: &PrimitiveType) -> Option<(PrimitiveType, Fold)> {
    extreme(element, Ordering::Greater)
}

/// The mean: exact in the type decimals widen to, else a `float`.
pub fn avg(element: &PrimitiveType) -> Option<(PrimitiveType, Fold)> {
    if !is_number(element) {
        return None;
    }
    let decimal = matches!(element.domain(), Domain::Decimal { .. });
    let ty = if decimal {
        element.widest().clone()
    } else {
        float()
    };
    // Integers are summed exactly, then divided as floats.
    let floats = is_float(element);
    let result = ty.clone();
    let fold = Fold::new(move |values: &[Value]| {
        if values.is_empty() {
            return Ok(Value::Null);
        }
        let count = values.len();
        if floats {
            return Ok(Value::Float(float_total(values) / count as f64));
        }
        let total = exact_total(values);
        if decimal {
            let count = Decimal::from_i128(count as i128);
            return exact(total.and_then(|total| total.checked_div(&count)), &ty);
        }
        let total = total.ok_or_else(|| "integer overflow".to_string())?;
        Ok(Value::Float(total.to_f64() / count as f64))
    });
    Some((result, fold))
}

/// `any` and `all` of the bools of any package.
fn quantifier(element: &PrimitiveType, deciding: bool) -> Option<(PrimitiveType, Fold)> {
    if !implicitly(element, &PrimitiveType::bool()) {
        return None;
    }
    let fold = Fold::new(move |values: &[Value]| super::aggregates::fold_logical(values, deciding));
    Some((PrimitiveType::bool(), fold))
}

pub fn any(element: &PrimitiveType) -> Option<(PrimitiveType, Fold)> {
    quantifier(element, true)
}

pub fn all(element: &PrimitiveType) -> Option<(PrimitiveType, Fold)> {
    quantifier(element, false)
}
