//! `abs`, `floor`, `ceil` and `round`, on ints, floats and decimals.

use std::sync::Arc;

use crate::plan::functions::{
    derived_from, DeriveSignature, Doc, ScalarFunction, ScalarKernel, Signature,
};
use crate::types::decimal::Decimal;
use crate::types::domain::Domain;
use crate::types::element::PrimitiveType;
use crate::types::value::Value;

use super::text::is_int;
use super::types::{float, int};

const OVERFLOW: &str = "integer overflow";

fn decimal() -> PrimitiveType {
    PrimitiveType::new("decimal")
}

/// The type of the result for a number of type `p`: the standard float or
/// decimal, or the type integer arithmetic on `p` is done in.
fn result_type(p: &PrimitiveType) -> Option<PrimitiveType> {
    match p.domain() {
        Domain::Integer { .. } => Some(p.widest().clone()),
        Domain::Float { .. } => Some(float()),
        Domain::Decimal { .. } => Some(decimal()),
        _ => None,
    }
}

fn pow10(exponent: u32) -> Option<i128> {
    10i128.checked_pow(exponent)
}

/// `d` rounded to `digits` after the point (before it where negative), halves
/// away from zero.
fn round_decimal(d: Decimal, digits: i64) -> Result<Decimal, String> {
    let scale = i64::from(d.scale());
    // Padded, so that `round(x, 2)` shows two digits in every row.
    if digits >= scale {
        let padded = u32::try_from(digits).ok().and_then(|n| d.rescale(n));
        return Ok(padded.unwrap_or(d));
    }
    let Some(unit) = u32::try_from(scale.saturating_sub(digits))
        .ok()
        .and_then(pow10)
    else {
        return Ok(Decimal::ZERO);
    };
    let coefficient = d.coefficient();
    let mut quotient = coefficient / unit;
    if (coefficient % unit).unsigned_abs() >= unit.unsigned_abs() - unit.unsigned_abs() / 2 {
        quotient += coefficient.signum();
    }
    let rounded = if digits >= 0 {
        Decimal::from_parts(quotient, digits as u32)
    } else {
        u32::try_from(-digits)
            .ok()
            .and_then(pow10)
            .and_then(|power| quotient.checked_mul(power))
            .map(Decimal::from_i128)
    };
    rounded.ok_or_else(|| OVERFLOW.to_string())
}

/// The floor of `d`, or its ceiling.
fn whole_decimal(d: Decimal, up: bool) -> Decimal {
    let unit = pow10(d.scale()).expect("a decimal's scale fits");
    let coefficient = d.coefficient();
    let mut quotient = coefficient.div_euclid(unit);
    if up && coefficient.rem_euclid(unit) != 0 {
        quotient += 1;
    }
    Decimal::from_i128(quotient)
}

fn round_int(n: i64, digits: i64) -> Result<i64, String> {
    let rounded = round_decimal(Decimal::from(n), digits)?;
    rounded
        .to_i128()
        .and_then(|n| i64::try_from(n).ok())
        .ok_or_else(|| OVERFLOW.to_string())
}

fn round_float(x: f64, digits: i64) -> f64 {
    match Decimal::from_f64(x) {
        Some(d) => round_decimal(d, digits).map_or(x, |d| d.to_f64()),
        // NaN, the infinities, and numbers with no digits to round.
        None => x,
    }
}

fn abs(a: &[&Value]) -> Result<Value, String> {
    match a[0] {
        Value::Int(n) => n
            .checked_abs()
            .map(Value::Int)
            .ok_or_else(|| OVERFLOW.to_string()),
        Value::Float(x) => Ok(Value::Float(x.abs())),
        Value::Decimal(d) if d.is_negative() => d
            .checked_neg()
            .map(Value::Decimal)
            .ok_or_else(|| OVERFLOW.to_string()),
        Value::Decimal(d) => Ok(Value::Decimal(*d)),
        other => panic!("abs of {other:?}"),
    }
}

fn floor(a: &[&Value]) -> Result<Value, String> {
    Ok(match a[0] {
        Value::Int(n) => Value::Int(*n),
        Value::Float(x) => Value::Float(x.floor()),
        Value::Decimal(d) => Value::Decimal(whole_decimal(*d, false)),
        other => panic!("floor of {other:?}"),
    })
}

fn ceil(a: &[&Value]) -> Result<Value, String> {
    Ok(match a[0] {
        Value::Int(n) => Value::Int(*n),
        Value::Float(x) => Value::Float(x.ceil()),
        Value::Decimal(d) => Value::Decimal(whole_decimal(*d, true)),
        other => panic!("ceil of {other:?}"),
    })
}

fn round(a: &[&Value]) -> Result<Value, String> {
    let digits = match a.get(1) {
        None => 0,
        Some(Value::Int(n)) => *n,
        Some(other) => panic!("round to {other:?} digits"),
    };
    Ok(match a[0] {
        Value::Int(n) => Value::Int(round_int(*n, digits)?),
        Value::Float(x) if a.len() == 1 => Value::Float(x.round()),
        Value::Float(x) => Value::Float(round_float(*x, digits)),
        Value::Decimal(d) => Value::Decimal(round_decimal(*d, digits)?),
        other => panic!("round of {other:?}"),
    })
}

fn unary(p: &PrimitiveType, kernel: ScalarKernel) -> Option<Signature<ScalarKernel>> {
    Some(Signature::new(
        &[("number", p.clone())],
        result_type(p)?,
        kernel,
    ))
}

fn declare(
    name: &str,
    signatures: Vec<Signature<ScalarKernel>>,
    derived: DeriveSignature,
    summary: &'static str,
    example: &'static str,
) -> Arc<ScalarFunction> {
    let mut function = ScalarFunction::new(name, signatures, false);
    function.derived = Some(derived);
    function.doc = Some(Doc { summary, example });
    Arc::new(function)
}

fn standard(kernel: ScalarKernel) -> Vec<Signature<ScalarKernel>> {
    [int(), float()]
        .iter()
        .filter_map(|p| unary(p, kernel))
        .collect()
}

pub fn scalar_functions() -> Vec<Arc<ScalarFunction>> {
    let mut round_signatures = standard(round);
    for p in [int(), float()] {
        round_signatures.push(Signature::new(
            &[("number", p.clone()), ("digits", int())],
            p,
            round as ScalarKernel,
        ));
    }
    vec![
        declare(
            "abs",
            standard(abs),
            |t| derived_from(match t {
                [p] => unary(p, abs),
                _ => None,
            }),
            "The number without its sign.",
            "abs(-3)",
        ),
        declare(
            "floor",
            standard(floor),
            |t| derived_from(match t {
                [p] => unary(p, floor),
                _ => None,
            }),
            "The largest whole number not above the number.",
            "floor(2.5)",
        ),
        declare(
            "ceil",
            standard(ceil),
            |t| derived_from(match t {
                [p] => unary(p, ceil),
                _ => None,
            }),
            "The smallest whole number not below the number.",
            "ceil(2.5)",
        ),
        declare(
            "round",
            round_signatures,
            |t| derived_from(match t {
                [p] => unary(p, round),
                [p, digits] if is_int(digits) => result_type(p).map(|result| {
                    Signature::new(
                        &[("number", (*p).clone()), ("digits", (*digits).clone())],
                        result,
                        round as ScalarKernel,
                    )
                }),
                _ => None,
            }),
            "The number rounded to `digits` after the point (none by default), halves away from zero.",
            "round(2.675, 2)",
        ),
    ]
}
