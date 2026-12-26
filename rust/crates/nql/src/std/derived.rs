//! The signatures of operators and aggregates for types the standard ones
//! declare none for, derived from what the types hold: numbers of any domain,
//! texts, times and bytes.

use std::cmp::Ordering;

use crate::plan::derive::{common_primitive, implicitly};
use crate::plan::functions::{is_opaque, Fold, Kernel, Signature, Underived};
use crate::types::decimal::Decimal;
use crate::types::domain::{convert, holds, Domain};
use crate::types::element::PrimitiveType;
use crate::types::order::{compare, Order};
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
    is_number(ty) || is_text(ty) || is_time(ty) || is_bool(ty)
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

/// How values of `a` and of `b` compare: two of one domain as its values
/// do, so two of a one-of type by declaration; else by value.
fn order_between(a: &PrimitiveType, b: &PrimitiveType) -> Order {
    let one = (a.domain() == b.domain()).then(|| Order::of(a.domain()));
    one.flatten().unwrap_or(Order::Value)
}

fn is_nan(value: &Value) -> bool {
    matches!(value, Value::Float(x) if x.is_nan())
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
    rounding: fn(&Decimal, &Decimal) -> Option<Decimal>,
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
        // A decimal result may be rounded; an integer's may not.
        let decimals = matches!(ty.domain(), Domain::Decimal { .. });
        let apply = if decimals { rounding } else { exactly };
        exact(apply(&to_decimal(a), &to_decimal(b)), &ty)
    });
    binary(types, result, kernel)
}

pub fn add(types: &[&PrimitiveType]) -> Derived {
    arithmetic(
        types,
        Decimal::checked_add,
        Decimal::rounded_add,
        |a, b| a + b,
        None,
    )
}

pub fn mul(types: &[&PrimitiveType]) -> Derived {
    arithmetic(
        types,
        Decimal::checked_mul,
        Decimal::rounded_mul,
        |a, b| a * b,
        None,
    )
}

/// Subtraction, and negation with one operand.
pub fn sub(types: &[&PrimitiveType]) -> Derived {
    let [a] = types else {
        return arithmetic(
            types,
            Decimal::checked_sub,
            Decimal::rounded_sub,
            |a, b| a - b,
            None,
        );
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
        Decimal::checked_floor_div,
        |a, b| ((a - float_mod(a, b)) / b).round(),
        Some(DIVISION_BY_ZERO),
    )
}

pub fn modulo(types: &[&PrimitiveType]) -> Derived {
    arithmetic(
        types,
        Decimal::checked_modulo,
        Decimal::checked_modulo,
        float_mod,
        Some(MODULO_BY_ZERO),
    )
}

/// `/`: a float where one is a float, which the other must convert to, as
/// for `+ - *`; two integers give a `float`; else the common decimal type.
pub fn divide(types: &[&PrimitiveType]) -> Derived {
    let (a, b) = numbers(types)?;
    let integers = |t: &PrimitiveType| matches!(t.domain(), Domain::Integer { .. });
    let common = common_primitive(&[a.widest(), b.widest()]);
    let ty = if integers(a) && integers(b) {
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

/// A comparison, true where `holds` of the two values' order. An `ordering`
/// one takes what `comparable` does, the other what `equatable` does.
fn comparison(
    types: &[&PrimitiveType],
    ordering: bool,
    holds: fn(Option<Ordering>) -> bool,
) -> Derived {
    let [a, b] = types else {
        return Err(Underived::NotTaken);
    };
    let taken = if ordering {
        comparable(a, b)
    } else {
        equatable(a, b)
    };
    if !taken {
        // Only an ordering refuses an opaque type beside another.
        let unordered = is_opaque(a) || is_opaque(b);
        return Err(match unordered && ordering {
            true => Underived::NoOrder,
            false => Underived::NotTaken,
        });
    }
    // A date, a naive and a zoned timestamp are compared after a cast.
    if is_time(a) && is_time(b) && common_primitive(&[a, b]).is_none() {
        return Err(Underived::NoCommonType);
    }
    let order = order_between(a, b);
    let kernel = Kernel::new(move |operands: &[&Value]| {
        let (a, b) = (operands[0], operands[1]);
        // A NaN is neither before nor after anything.
        let unordered = is_nan(a) || is_nan(b);
        let found = (!unordered).then(|| compare(a, b, &order));
        Ok(Value::Bool(holds(found)))
    });
    binary(types, PrimitiveType::bool(), kernel)
}

/// `= !=` take two of one family, or of one domain.
pub(crate) fn equatable(a: &PrimitiveType, b: &PrimitiveType) -> bool {
    let bytes = |t: &PrimitiveType| matches!(t.domain(), Domain::Bytes { .. });
    let family = [is_number, is_text, is_time, is_bool, bytes]
        .iter()
        .any(|of| of(a) && of(b));
    let one = a.domain() == b.domain() && !matches!(a.domain(), Domain::Type | Domain::Dynamic);
    family || one
}

/// `< <= > >=` take two numbers, texts, times or bools.
fn comparable(a: &PrimitiveType, b: &PrimitiveType) -> bool {
    [is_number, is_text, is_time, is_bool]
        .iter()
        .any(|of| of(a) && of(b))
}

macro_rules! comparisons {
    ($($name:ident, $ordering:literal, $holds:expr;)*) => {
        $(pub fn $name(types: &[&PrimitiveType]) -> Derived {
            comparison(types, $ordering, $holds)
        })*
    };
}

comparisons! {
    eq, false, |o| o == Some(Ordering::Equal);
    ne, false, |o| o != Some(Ordering::Equal);
    lt, true, |o| o == Some(Ordering::Less);
    le, true, |o| matches!(o, Some(Ordering::Less | Ordering::Equal));
    gt, true, |o| o == Some(Ordering::Greater);
    ge, true, |o| matches!(o, Some(Ordering::Greater | Ordering::Equal));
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
        .try_fold(Decimal::ZERO, |total, v| total.rounded_add(&to_decimal(v)))
}

/// A sum and count of numbers taken a part at a time, which gives what `sum`
/// and `avg` give of all of them at once.
#[derive(Clone, Debug)]
pub struct Total {
    count: usize,
    float: f64,
    /// None once it is past what a decimal holds.
    exact: Option<Decimal>,
}

impl Default for Total {
    fn default() -> Total {
        Total {
            count: 0,
            float: 0.0,
            exact: Some(Decimal::ZERO),
        }
    }
}

impl Total {
    /// Adds the elements that are present: a null one is left out.
    pub fn add(&mut self, values: &[Value]) {
        // Left to right, one addition at a time, as the sum of them all is.
        for value in values {
            match value {
                Value::Null => continue,
                Value::Float(x) => self.float += x,
                _ => {
                    self.exact = self
                        .exact
                        .and_then(|total| total.rounded_add(&to_decimal(value)));
                }
            }
            self.count += 1;
        }
    }

    /// The sum, of elements of the type `element`, by its `sum`'s kernel.
    pub fn sum(&self, element: &PrimitiveType, kernel: &Fold) -> KernelResult {
        if is_float(element) {
            return kernel.call(&[Value::Float(self.float)]);
        }
        let overflow = || "integer overflow".to_string();
        let total = self.exact.ok_or_else(overflow)?;
        let integer = matches!(element.domain(), Domain::Integer { .. });
        let small = total.to_i128().and_then(|n| i64::try_from(n).ok());
        match (small, integer) {
            (Some(n), true) => kernel.call(&[Value::Int(n)]),
            // The standard `int`'s own kernel takes nothing wider.
            (None, true) if element.widest().qualified_name() == "int" => Err(overflow()),
            _ => kernel.call(&[Value::Decimal(total)]),
        }
    }

    /// The mean of elements of the type `element`: null of none.
    pub fn mean(&self, element: &PrimitiveType) -> KernelResult {
        if self.count == 0 {
            return Ok(Value::Null);
        }
        let count = self.count;
        if is_float(element) {
            return Ok(Value::Float(self.float / count as f64));
        }
        if matches!(element.domain(), Domain::Decimal { .. }) {
            let ty = element.widest();
            let count = Decimal::from_i128(count as i128);
            return exact(self.exact.and_then(|total| total.checked_div(&count)), ty);
        }
        let total = self.exact.ok_or_else(|| "integer overflow".to_string())?;
        Ok(Value::Float(total.to_f64() / count as f64))
    }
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
    let order = Order::of(element.domain())?;
    let fold = Fold::new(move |values: &[Value]| {
        let found = values.iter().reduce(|current, value| {
            if compare(value, current, &order) == wanted {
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
    let element = element.clone();
    let fold = Fold::new(move |values: &[Value]| {
        let mut total = Total::default();
        total.add(values);
        total.mean(&element)
    });
    Some((ty, fold))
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
