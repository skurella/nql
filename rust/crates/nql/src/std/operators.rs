//! The scalar functions of `python/nql/functions/default_catalog.py`, the
//! operators among them, with typed kernels.
//!
//! A kernel gets present, non-error scalars of its parameter types and
//! panics on anything else (Python's `_typed` assertion), except `and` and
//! `or`, which are declared to take null and error elements and decide what
//! they mean. Arithmetic is checked `i64` (`integer overflow`).

use std::sync::Arc;

use crate::plan::functions::{Doc, Monotone, ScalarFunction, ScalarKernel, Signature};
use crate::types::element::PrimitiveType;
use crate::types::value::{TypeKind, TypeValue, Value};

use super::derived;
use super::types::{float, int, text};

const OVERFLOW: &str = "integer overflow";
const DIVISION_BY_ZERO: &str = "division by zero";
const MODULO_BY_ZERO: &str = "modulo by zero";

type KernelResult = Result<Value, String>;

fn ints(a: &Value, b: &Value) -> (i64, i64) {
    match (a, b) {
        (Value::Int(a), Value::Int(b)) => (*a, *b),
        _ => panic!("{a:?} and {b:?} are not values of int"),
    }
}

fn floats(a: &Value, b: &Value) -> (f64, f64) {
    match (a, b) {
        (Value::Float(a), Value::Float(b)) => (*a, *b),
        _ => panic!("{a:?} and {b:?} are not values of float"),
    }
}

fn texts<'a>(a: &'a Value, b: &'a Value) -> (&'a str, &'a str) {
    match (a, b) {
        (Value::Text(a), Value::Text(b)) => (a, b),
        _ => panic!("{a:?} and {b:?} are not values of text"),
    }
}

fn bools(a: &Value, b: &Value) -> (bool, bool) {
    match (a, b) {
        (Value::Bool(a), Value::Bool(b)) => (*a, *b),
        _ => panic!("{a:?} and {b:?} are not values of bool"),
    }
}

// --- Integer arithmetic ------------------------------------------------------

pub fn add_int(a: &Value, b: &Value) -> KernelResult {
    let (a, b) = ints(a, b);
    a.checked_add(b)
        .map(Value::Int)
        .ok_or_else(|| OVERFLOW.to_string())
}

pub fn sub_int(a: &Value, b: &Value) -> KernelResult {
    let (a, b) = ints(a, b);
    a.checked_sub(b)
        .map(Value::Int)
        .ok_or_else(|| OVERFLOW.to_string())
}

pub fn mul_int(a: &Value, b: &Value) -> KernelResult {
    let (a, b) = ints(a, b);
    a.checked_mul(b)
        .map(Value::Int)
        .ok_or_else(|| OVERFLOW.to_string())
}

/// Python's `a // b` on ints: rounds toward negative infinity.
pub fn floordiv_int(a: &Value, b: &Value) -> KernelResult {
    let (a, b) = ints(a, b);
    if b == 0 {
        return Err(DIVISION_BY_ZERO.to_string());
    }
    let Some(quotient) = a.checked_div(b) else {
        return Err(OVERFLOW.to_string());
    };
    let remainder = a.wrapping_rem(b);
    if remainder != 0 && ((remainder < 0) != (b < 0)) {
        Ok(Value::Int(quotient - 1))
    } else {
        Ok(Value::Int(quotient))
    }
}

/// Python's `a % b` on ints: the result has the sign of `b`, so that
/// `a = (a // b) * b + a % b`; `x % -1` is `0`.
pub fn mod_int(a: &Value, b: &Value) -> KernelResult {
    let (a, b) = ints(a, b);
    if b == 0 {
        return Err(MODULO_BY_ZERO.to_string());
    }
    let remainder = a.wrapping_rem(b);
    if remainder != 0 && ((remainder < 0) != (b < 0)) {
        Ok(Value::Int(remainder + b))
    } else {
        Ok(Value::Int(remainder))
    }
}

/// The exact `a / b` of two ints, correctly rounded to the nearest float
/// (ties to even), as Python's int true division. `b` is not zero.
pub fn int_true_div(a: i64, b: i64) -> f64 {
    const EXACT: u64 = 1 << 53;
    if a.unsigned_abs() <= EXACT && b.unsigned_abs() <= EXACT {
        // Both are exact floats, so one IEEE division rounds correctly.
        return a as f64 / b as f64;
    }
    let negative = (a < 0) != (b < 0);
    let numerator = u128::from(a.unsigned_abs());
    let denominator = u128::from(b.unsigned_abs());
    if numerator == 0 {
        return if negative { -0.0 } else { 0.0 };
    }
    // Scale the numerator so that the quotient has at least 56 bits: the
    // sticky bit below is then far under the rounding position.
    let numerator_bits = 128 - numerator.leading_zeros() as i32;
    let denominator_bits = 128 - denominator.leading_zeros() as i32;
    let shift = (56 + denominator_bits - numerator_bits).max(0) as u32;
    let scaled = numerator << shift;
    let mut quotient = scaled / denominator;
    if !scaled.is_multiple_of(denominator) {
        quotient |= 1;
    }
    // `u128 as f64` rounds to nearest, ties to even; 2^-shift is exact.
    let power = f64::from_bits(((1023 - i64::from(shift)) as u64) << 52);
    let magnitude = quotient as f64 * power;
    if negative {
        -magnitude
    } else {
        magnitude
    }
}

pub fn div_int(a: &Value, b: &Value) -> KernelResult {
    let (a, b) = ints(a, b);
    if b == 0 {
        return Err(DIVISION_BY_ZERO.to_string());
    }
    Ok(Value::Float(int_true_div(a, b)))
}

// --- Float arithmetic --------------------------------------------------------

pub fn add_float(a: &Value, b: &Value) -> KernelResult {
    let (a, b) = floats(a, b);
    Ok(Value::Float(a + b))
}

pub fn sub_float(a: &Value, b: &Value) -> KernelResult {
    let (a, b) = floats(a, b);
    Ok(Value::Float(a - b))
}

pub fn mul_float(a: &Value, b: &Value) -> KernelResult {
    let (a, b) = floats(a, b);
    Ok(Value::Float(a * b))
}

pub fn div_float(a: &Value, b: &Value) -> KernelResult {
    let (a, b) = floats(a, b);
    if b == 0.0 {
        return Err(DIVISION_BY_ZERO.to_string());
    }
    Ok(Value::Float(a / b))
}

/// CPython's `float_rem`: `fmod`, moved to the sign of the divisor.
pub fn float_mod(a: f64, b: f64) -> f64 {
    let m = a % b;
    if m != 0.0 {
        if (b < 0.0) != (m < 0.0) {
            m + b
        } else {
            m
        }
    } else {
        0.0_f64.copysign(b)
    }
}

pub fn mod_float(a: &Value, b: &Value) -> KernelResult {
    let (a, b) = floats(a, b);
    if b == 0.0 {
        return Err(MODULO_BY_ZERO.to_string());
    }
    Ok(Value::Float(float_mod(a, b)))
}

// --- Comparisons ---------------------------------------------------------------

macro_rules! comparison {
    ($int:ident, $float:ident, $op:tt) => {
        pub fn $int(a: &Value, b: &Value) -> KernelResult {
            let (a, b) = ints(a, b);
            Ok(Value::Bool(a $op b))
        }

        pub fn $float(a: &Value, b: &Value) -> KernelResult {
            let (a, b) = floats(a, b);
            Ok(Value::Bool(a $op b))
        }
    };
}

comparison!(eq_int, eq_float, ==);
comparison!(ne_int, ne_float, !=);
comparison!(lt_int, lt_float, <);
comparison!(le_int, le_float, <=);
comparison!(gt_int, gt_float, >);
comparison!(ge_int, ge_float, >=);

pub fn eq_text(a: &Value, b: &Value) -> KernelResult {
    let (a, b) = texts(a, b);
    Ok(Value::Bool(a == b))
}

pub fn ne_text(a: &Value, b: &Value) -> KernelResult {
    let (a, b) = texts(a, b);
    Ok(Value::Bool(a != b))
}

pub fn eq_bool(a: &Value, b: &Value) -> KernelResult {
    let (a, b) = bools(a, b);
    Ok(Value::Bool(a == b))
}

pub fn ne_bool(a: &Value, b: &Value) -> KernelResult {
    let (a, b) = bools(a, b);
    Ok(Value::Bool(a != b))
}

// --- Logic -----------------------------------------------------------------------

/// `and` (`deciding` false) or `or` (`deciding` true), on one pair of
/// scalars, in SQL's three-valued logic: a side equal to `deciding` gives it
/// whatever the other side is, even an error value; otherwise an error value
/// on either side gives that error (the left one first), and a null side
/// gives null.
pub fn logical(deciding: bool, a: &Value, b: &Value) -> KernelResult {
    if *a == Value::Bool(deciding) || *b == Value::Bool(deciding) {
        return Ok(Value::Bool(deciding));
    }
    for operand in [a, b] {
        if let Value::Error(_) = operand {
            return Ok(operand.clone());
        }
    }
    if *a == Value::Null || *b == Value::Null {
        return Ok(Value::Null);
    }
    assert!(
        matches!((a, b), (Value::Bool(_), Value::Bool(_))),
        "{a:?} and {b:?} are not values of bool"
    );
    Ok(Value::Bool(!deciding))
}

pub fn and(a: &Value, b: &Value) -> KernelResult {
    logical(false, a, b)
}

pub fn or(a: &Value, b: &Value) -> KernelResult {
    logical(true, a, b)
}

// --- Unary -------------------------------------------------------------------------

pub fn neg_int(a: &Value) -> KernelResult {
    match a {
        Value::Int(n) => n
            .checked_neg()
            .map(Value::Int)
            .ok_or_else(|| OVERFLOW.to_string()),
        other => panic!("{other:?} is not a value of int"),
    }
}

pub fn neg_float(a: &Value) -> KernelResult {
    match a {
        Value::Float(x) => Ok(Value::Float(-x)),
        other => panic!("{other:?} is not a value of float"),
    }
}

pub fn not(a: &Value) -> KernelResult {
    match a {
        Value::Bool(b) => Ok(Value::Bool(!b)),
        other => panic!("{other:?} is not a value of bool"),
    }
}

// --- Types ---------------------------------------------------------------------------

fn type_of(value: &Value) -> &Arc<TypeValue> {
    match value {
        Value::Type(t) => t,
        other => panic!("{other:?} is not a value of type"),
    }
}

/// `list(T)`: the list type of items of type `T`.
pub fn list_of(item: &Value) -> KernelResult {
    let item = type_of(item).clone();
    Ok(Value::Type(Arc::new(TypeValue {
        kind: TypeKind::List(item),
        optional: false,
    })))
}

/// `T?`: the optional type of a type that is not optional. A type is optional
/// at most once, so `?` of `int?` fails.
pub fn optional(type_value: &Value) -> KernelResult {
    let type_value = type_of(type_value);
    if type_value.optional {
        return Err(format!("type '{type_value}' is already optional"));
    }
    Ok(Value::Type(Arc::new(TypeValue {
        kind: type_value.kind.clone(),
        optional: true,
    })))
}

// --- Declarations -------------------------------------------------------------------

/// A signature of a binary operator, over `left` and `right`.
fn binary(
    operand: PrimitiveType,
    result: PrimitiveType,
    kernel: ScalarKernel,
) -> Signature<ScalarKernel> {
    Signature::new(
        &[("left", operand.clone()), ("right", operand)],
        result,
        kernel,
    )
}

/// A signature of a unary operator.
fn unary(
    operand: PrimitiveType,
    result: PrimitiveType,
    kernel: ScalarKernel,
) -> Signature<ScalarKernel> {
    Signature::new(&[("operand", operand)], result, kernel)
}

/// A kernel of one operand, or of two, as a `ScalarKernel`.
macro_rules! kernel {
    ($kernel:ident, 1) => {
        |operands: &[&Value]| $kernel(operands[0])
    };
    ($kernel:ident, 2) => {
        |operands: &[&Value]| $kernel(operands[0], operands[1])
    };
}

/// Two ints give an int, two floats a float.
macro_rules! arithmetic {
    ($int_kernel:ident, $float_kernel:ident) => {
        vec![
            binary(int(), int(), kernel!($int_kernel, 2)),
            binary(float(), float(), kernel!($float_kernel, 2)),
        ]
    };
}

/// Two ints or two floats give a bool.
macro_rules! comparisons {
    ($int_kernel:ident, $float_kernel:ident) => {
        vec![
            binary(int(), PrimitiveType::bool(), kernel!($int_kernel, 2)),
            binary(float(), PrimitiveType::bool(), kernel!($float_kernel, 2)),
        ]
    };
}

/// Two ints, two floats, two texts or two bools give a bool.
macro_rules! equality {
    ($int_kernel:ident, $float_kernel:ident, $text_kernel:ident, $bool_kernel:ident) => {{
        let mut signatures = comparisons!($int_kernel, $float_kernel);
        signatures.push(binary(
            text(),
            PrimitiveType::bool(),
            kernel!($text_kernel, 2),
        ));
        signatures.push(binary(
            PrimitiveType::bool(),
            PrimitiveType::bool(),
            kernel!($bool_kernel, 2),
        ));
        signatures
    }};
}

/// Every scalar function, by name, with the signatures of `SCALAR_FUNCTIONS`.
/// A sum grows with either number and a difference with the first.
fn monotone(name: &str) -> Option<Monotone> {
    let arguments: &[usize] = match name {
        "+" => &[0, 1],
        "-" => &[0],
        _ => return None,
    };
    Some(Monotone {
        parameters: 2,
        arguments,
    })
}

pub fn scalar_functions() -> Vec<Arc<ScalarFunction>> {
    let function = |name: &str, signatures, derive| {
        Arc::new(ScalarFunction::new(name, signatures, false).with_derived(derive))
    };
    let declared = |name: &str, signatures| Arc::new(ScalarFunction::new(name, signatures, false));
    let logical_function = |name: &str, kernel, derive| {
        let signature = binary(PrimitiveType::bool(), PrimitiveType::bool(), kernel);
        Arc::new(ScalarFunction::new(name, vec![signature], true).with_derived(derive))
    };
    // Subtraction, and negation with one operand.
    let mut minus = arithmetic!(sub_int, sub_float);
    minus.push(unary(int(), int(), kernel!(neg_int, 1)));
    minus.push(unary(float(), float(), kernel!(neg_float, 1)));
    let functions = vec![
        function("+", arithmetic!(add_int, add_float), derived::add),
        function("-", minus, derived::sub),
        function("*", arithmetic!(mul_int, mul_float), derived::mul),
        // Two ints divide into a float, exactly rounded: `7 / 2` is `3.5`.
        function(
            "/",
            vec![
                binary(int(), float(), kernel!(div_int, 2)),
                binary(float(), float(), kernel!(div_float, 2)),
            ],
            derived::divide,
        ),
        function(
            "//",
            vec![binary(int(), int(), kernel!(floordiv_int, 2))],
            derived::floor_div,
        ),
        // Floored, like `//`, so `a = (a // b) * b + a % b` holds for ints.
        function("%", arithmetic!(mod_int, mod_float), derived::modulo),
        function(
            "=",
            equality!(eq_int, eq_float, eq_text, eq_bool),
            derived::eq,
        ),
        function(
            "!=",
            equality!(ne_int, ne_float, ne_text, ne_bool),
            derived::ne,
        ),
        function("<", comparisons!(lt_int, lt_float), derived::lt),
        function("<=", comparisons!(le_int, le_float), derived::le),
        function(">", comparisons!(gt_int, gt_float), derived::gt),
        function(">=", comparisons!(ge_int, ge_float), derived::ge),
        logical_function("and", kernel!(and, 2), derived::and),
        logical_function("or", kernel!(or, 2), derived::or),
        function(
            "not",
            vec![unary(
                PrimitiveType::bool(),
                PrimitiveType::bool(),
                kernel!(not, 1),
            )],
            derived::not,
        ),
        declared(
            "?",
            vec![unary(
                PrimitiveType::type_(),
                PrimitiveType::type_(),
                kernel!(optional, 1),
            )],
        ),
        declared(
            "list",
            vec![Signature::new(
                // The type of the list's items.
                &[("item", PrimitiveType::type_())],
                PrimitiveType::type_(),
                kernel!(list_of, 1) as ScalarKernel,
            )],
        ),
    ];
    functions
        .into_iter()
        .map(|mut function| {
            let new = Arc::get_mut(&mut function).expect("just made");
            new.doc = operator_doc(&new.name);
            new.monotone = monotone(&new.name);
            function
        })
        .collect()
}

/// What tooling lists an operator by.
fn operator_doc(name: &str) -> Option<Doc> {
    let (summary, example) = match name {
        "+" => ("Addition.", "1 + 2"),
        "-" => ("Subtraction, and negation.", "5 - 7"),
        "*" => ("Multiplication.", "[1, 2].(it * 10)"),
        "/" => ("Division; two ints give a float.", "7 / 2"),
        "//" => ("Division rounded down.", "7 // 2"),
        "%" => ("The remainder of //.", "7 % 3"),
        "=" => ("Whether two values are equal.", "[1, 2, 3][it = 2]"),
        "!=" => ("Whether two values differ.", "[1, 2, 3][it != 2]"),
        "<" => ("Less than.", "[1, 2, 3][it < 2]"),
        "<=" => ("Less than or equal.", "[1, 2, 3][it <= 2]"),
        ">" => ("Greater than.", "[1, 2, 3][it > 2]"),
        ">=" => ("Greater than or equal.", "[1, 2, 3][it >= 2]"),
        "and" => ("True where both are.", "[1, 2, 3][it > 1 and it < 3]"),
        "or" => ("True where either is.", "[1, 2, 3][it < 2 or it > 2]"),
        "not" => ("The other truth value.", "[1, 2, 3][not (it = 2)]"),
        "?" => ("The optional form of a type.", "1::int?"),
        "list" => ("The type of a list of a type.", "[1, 2]::list(float)"),
        _ => return None,
    };
    Some(Doc { summary, example })
}
