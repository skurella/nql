//! The operators of `python/nql/functions/builtins.py`, with typed kernels.
//!
//! A kernel gets present, non-error scalars of its parameter types and
//! panics on anything else (Python's `_typed` assertion), except `and` and
//! `or`, which are declared `takes_nulls` and decide on null and error
//! operands themselves. Arithmetic is checked `i64` (`integer overflow`).

use std::collections::HashMap;
use std::sync::Arc;

use crate::plan::functions::{BinaryKernel, BinaryOp, Signature, UnaryKernel, UnaryOp};
use crate::types::element::PrimitiveType;
use crate::types::value::Value;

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
/// gives null. The executor walks lists.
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

// --- Declarations -------------------------------------------------------------------

fn binary_signature(
    parameters: [PrimitiveType; 2],
    result: PrimitiveType,
    kernel: BinaryKernel,
) -> Signature<BinaryKernel> {
    Signature {
        parameters: parameters.to_vec(),
        result,
        kernel,
    }
}

/// Two ints give an int, two floats a float.
fn arithmetic(name: &str, int_kernel: BinaryKernel, float_kernel: BinaryKernel) -> BinaryOp {
    BinaryOp::new(
        name,
        false,
        vec![
            binary_signature([int(), int()], int(), int_kernel),
            binary_signature([float(), float()], float(), float_kernel),
        ],
    )
}

fn comparison_signatures(
    int_kernel: BinaryKernel,
    float_kernel: BinaryKernel,
) -> Vec<Signature<BinaryKernel>> {
    vec![
        binary_signature([int(), int()], PrimitiveType::bool(), int_kernel),
        binary_signature([float(), float()], PrimitiveType::bool(), float_kernel),
    ]
}

/// Two ints or two floats give a bool.
fn comparison(name: &str, int_kernel: BinaryKernel, float_kernel: BinaryKernel) -> BinaryOp {
    BinaryOp::new(name, false, comparison_signatures(int_kernel, float_kernel))
}

/// Two ints, two floats, two texts or two bools give a bool.
fn equality(
    name: &str,
    int_kernel: BinaryKernel,
    float_kernel: BinaryKernel,
    text_kernel: BinaryKernel,
    bool_kernel: BinaryKernel,
) -> BinaryOp {
    let mut signatures = comparison_signatures(int_kernel, float_kernel);
    signatures.push(binary_signature(
        [text(), text()],
        PrimitiveType::bool(),
        text_kernel,
    ));
    signatures.push(binary_signature(
        [PrimitiveType::bool(), PrimitiveType::bool()],
        PrimitiveType::bool(),
        bool_kernel,
    ));
    BinaryOp::new(name, false, signatures)
}

fn logical_op(name: &str, kernel: BinaryKernel) -> BinaryOp {
    BinaryOp::new(
        name,
        true,
        vec![binary_signature(
            [PrimitiveType::bool(), PrimitiveType::bool()],
            PrimitiveType::bool(),
            kernel,
        )],
    )
}

/// Every binary operator, by symbol, with the signatures of `BINARY_OPS`.
pub fn binary_operators() -> HashMap<String, Arc<BinaryOp>> {
    let ops = vec![
        arithmetic("+", add_int, add_float),
        arithmetic("-", sub_int, sub_float),
        arithmetic("*", mul_int, mul_float),
        // Two ints divide into a float, exactly rounded: `7 / 2` is `3.5`.
        BinaryOp::new(
            "/",
            false,
            vec![
                binary_signature([int(), int()], float(), div_int),
                binary_signature([float(), float()], float(), div_float),
            ],
        ),
        BinaryOp::new(
            "//",
            false,
            vec![binary_signature([int(), int()], int(), floordiv_int)],
        ),
        // Floored, like `//`, so `a = (a // b) * b + a % b` holds for ints.
        arithmetic("%", mod_int, mod_float),
        equality("=", eq_int, eq_float, eq_text, eq_bool),
        equality("!=", ne_int, ne_float, ne_text, ne_bool),
        comparison("<", lt_int, lt_float),
        comparison("<=", le_int, le_float),
        comparison(">", gt_int, gt_float),
        comparison(">=", ge_int, ge_float),
        logical_op("and", and),
        logical_op("or", or),
    ];
    ops.into_iter()
        .map(|op| (op.name.clone(), Arc::new(op)))
        .collect()
}

fn unary_signature(
    parameter: PrimitiveType,
    result: PrimitiveType,
    kernel: UnaryKernel,
) -> Signature<UnaryKernel> {
    Signature {
        parameters: vec![parameter],
        result,
        kernel,
    }
}

/// Every unary operator, by symbol, with the signatures of `UNARY_OPS`.
pub fn unary_operators() -> HashMap<String, Arc<UnaryOp>> {
    let ops = vec![
        UnaryOp::new(
            "-",
            vec![
                unary_signature(int(), int(), neg_int),
                unary_signature(float(), float(), neg_float),
            ],
        ),
        UnaryOp::new(
            "not",
            vec![unary_signature(
                PrimitiveType::bool(),
                PrimitiveType::bool(),
                not,
            )],
        ),
    ];
    ops.into_iter()
        .map(|op| (op.name.clone(), Arc::new(op)))
        .collect()
}
