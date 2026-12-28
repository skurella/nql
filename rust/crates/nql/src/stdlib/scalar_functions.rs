//! The scalar functions of `python/nql/functions/default_catalog.py`, the
//! operators among them, with their kernels.
//!
//! A kernel gets present, non-error scalars of its parameter types, except
//! those of `and` and `or`, which decide on null and error operands
//! themselves. Int arithmetic is checked (`integer overflow`).

use std::sync::Arc;

use crate::plan::functions::{Parameter, ScalarKernel, ScalarOp, Signature};
use crate::stdlib::types::{float, int, text};
use crate::stdlib::{bool_of, float_of, int_of, operands, text_of, type_of};
use crate::types::nql_type::PrimitiveType;
use crate::types::value::{Scalar, TypeValue, TypeValueKind, Value};

const OVERFLOW: &str = "integer overflow";
const DIVISION_BY_ZERO: &str = "division by zero";
const MODULO_BY_ZERO: &str = "modulo by zero";

type KernelResult = Result<Value, String>;

fn int_value(n: i64) -> Value {
    Value::Scalar(Scalar::Int(n))
}

fn float_value(x: f64) -> Value {
    Value::Scalar(Scalar::Float(x))
}

fn bool_value(b: bool) -> Value {
    Value::Scalar(Scalar::Bool(b))
}

fn type_value(kind: TypeValueKind, optional: bool) -> Value {
    Value::Scalar(Scalar::Type(TypeValue { kind, optional }))
}

/// The result of a checked int operation.
fn checked(result: Option<i64>) -> KernelResult {
    result.map(int_value).ok_or_else(|| OVERFLOW.to_string())
}

// --- Int arithmetic ----------------------------------------------------------

fn add_int(values: &[&Value]) -> KernelResult {
    let [a, b] = operands(values, int_of);
    checked(a.checked_add(b))
}

fn subtract_int(values: &[&Value]) -> KernelResult {
    let [a, b] = operands(values, int_of);
    checked(a.checked_sub(b))
}

fn multiply_int(values: &[&Value]) -> KernelResult {
    let [a, b] = operands(values, int_of);
    checked(a.checked_mul(b))
}

fn negate_int(values: &[&Value]) -> KernelResult {
    let [a] = operands(values, int_of);
    checked(a.checked_neg())
}

/// Whether a remainder of a division by `b` has the other sign than `b`, so
/// that flooring moves it.
fn against_divisor(remainder: i64, b: i64) -> bool {
    match remainder {
        0 => false,
        _ => (remainder < 0) != (b < 0),
    }
}

/// Python's `a // b` on ints: rounds toward negative infinity.
fn floor_divide_int(values: &[&Value]) -> KernelResult {
    let [a, b] = operands(values, int_of);
    if b == 0 {
        return Err(DIVISION_BY_ZERO.to_string());
    }
    // Truncated first, which overflows only for `i64::MIN // -1`.
    let Some(quotient) = a.checked_div(b) else {
        return Err(OVERFLOW.to_string());
    };
    if against_divisor(a.wrapping_rem(b), b) {
        Ok(int_value(quotient - 1))
    } else {
        Ok(int_value(quotient))
    }
}

/// Python's `a % b` on ints: the result has the sign of `b`, so that
/// `a = (a // b) * b + a % b`; `x % -1` is `0`.
fn modulo_int(values: &[&Value]) -> KernelResult {
    let [a, b] = operands(values, int_of);
    if b == 0 {
        return Err(MODULO_BY_ZERO.to_string());
    }
    let remainder = a.wrapping_rem(b);
    if against_divisor(remainder, b) {
        Ok(int_value(remainder + b))
    } else {
        Ok(int_value(remainder))
    }
}

/// The exact `a / b` of two ints, correctly rounded to the nearest float
/// (ties to even), as Python's int true division. `b` is not zero.
fn true_quotient(a: i64, b: i64) -> f64 {
    // Where both are exact floats, one IEEE division rounds correctly.
    const EXACT: u64 = 1 << 53;
    if a.unsigned_abs().max(b.unsigned_abs()) <= EXACT {
        return a as f64 / b as f64;
    }
    let negative = (a < 0) != (b < 0);
    let numerator = u128::from(a.unsigned_abs());
    let denominator = u128::from(b.unsigned_abs());
    if numerator == 0 {
        return if negative { -0.0 } else { 0.0 };
    }

    // Scale the numerator so that the quotient has at least 56 bits: the
    // sticky bit is then far under the rounding position.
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
    if negative { -magnitude } else { magnitude }
}

fn divide_int(values: &[&Value]) -> KernelResult {
    let [a, b] = operands(values, int_of);
    if b == 0 {
        return Err(DIVISION_BY_ZERO.to_string());
    }
    Ok(float_value(true_quotient(a, b)))
}

// --- Float arithmetic --------------------------------------------------------

fn add_float(values: &[&Value]) -> KernelResult {
    let [a, b] = operands(values, float_of);
    Ok(float_value(a + b))
}

fn subtract_float(values: &[&Value]) -> KernelResult {
    let [a, b] = operands(values, float_of);
    Ok(float_value(a - b))
}

fn multiply_float(values: &[&Value]) -> KernelResult {
    let [a, b] = operands(values, float_of);
    Ok(float_value(a * b))
}

fn negate_float(values: &[&Value]) -> KernelResult {
    let [a] = operands(values, float_of);
    Ok(float_value(-a))
}

fn divide_float(values: &[&Value]) -> KernelResult {
    let [a, b] = operands(values, float_of);
    if b == 0.0 {
        return Err(DIVISION_BY_ZERO.to_string());
    }
    Ok(float_value(a / b))
}

/// CPython's `float_rem`: `fmod`, moved to the sign of the divisor.
fn modulo_float(values: &[&Value]) -> KernelResult {
    let [a, b] = operands(values, float_of);
    if b == 0.0 {
        return Err(MODULO_BY_ZERO.to_string());
    }
    let remainder = a % b;
    if remainder == 0.0 {
        return Ok(float_value(0.0_f64.copysign(b)));
    }
    if (b < 0.0) != (remainder < 0.0) {
        Ok(float_value(remainder + b))
    } else {
        Ok(float_value(remainder))
    }
}

// --- Comparisons -------------------------------------------------------------

/// A kernel comparing two operands, each read by `$read`, with `$operator`.
macro_rules! compare {
    ($read:ident, $operator:tt) => {
        |values: &[&Value]| {
            let [a, b] = operands(values, $read);
            Ok(bool_value(a $operator b))
        }
    };
}

// --- Logic -------------------------------------------------------------------

/// `and` (`deciding` false) or `or` (`deciding` true) of one element per
/// side, in SQL's three-valued logic: a side equal to `deciding` gives it
/// whatever the other side is, even an error value; otherwise an error value
/// on either side gives that error (the left one first), and a null side
/// gives null (docs/language/operators.md).
fn logical(deciding: bool, values: &[&Value]) -> KernelResult {
    let sides: [&Value; 2] = operands(values, |value| value);

    // A side that decides, then an error, then a null.
    let decided = bool_value(deciding);
    if sides.contains(&&decided) {
        return Ok(decided);
    }
    for side in sides {
        if let Value::Error(_) = side {
            return Ok(side.clone());
        }
    }
    if sides.contains(&&Value::Null) {
        return Ok(Value::Null);
    }

    // Neither side decides, so both are the other bool.
    for side in sides {
        bool_of(side);
    }
    Ok(bool_value(!deciding))
}

fn and(values: &[&Value]) -> KernelResult {
    logical(false, values)
}

fn or(values: &[&Value]) -> KernelResult {
    logical(true, values)
}

fn not(values: &[&Value]) -> KernelResult {
    let [a] = operands(values, bool_of);
    Ok(bool_value(!a))
}

// --- Types -------------------------------------------------------------------

/// The optional type of a type that is not optional: `int?` of `int`. A type
/// is optional at most once, so `?` of `int?` fails.
fn optional_type(values: &[&Value]) -> KernelResult {
    let [a] = operands(values, type_of);
    if a.optional {
        return Err(format!("type '{a}' is already optional"));
    }
    Ok(type_value(a.kind.clone(), true))
}

/// The list type of items of the given type: `list(int)` of `int`.
fn list_type(values: &[&Value]) -> KernelResult {
    let [item] = operands(values, type_of);
    Ok(type_value(
        TypeValueKind::List(Box::new(item.clone())),
        false,
    ))
}

// --- Declarations ------------------------------------------------------------

/// The signature of a binary operator.
fn binary(
    left: PrimitiveType,
    right: PrimitiveType,
    result: PrimitiveType,
    kernel: ScalarKernel,
) -> Signature<ScalarKernel> {
    Signature {
        parameters: vec![
            Parameter::positional("left", left),
            Parameter::positional("right", right),
        ],
        result,
        kernel,
    }
}

/// The signature of a function of one parameter, `name`.
fn unary(
    name: &'static str,
    parameter: PrimitiveType,
    result: PrimitiveType,
    kernel: ScalarKernel,
) -> Signature<ScalarKernel> {
    Signature {
        parameters: vec![Parameter::positional(name, parameter)],
        result,
        kernel,
    }
}

/// Two ints give an int, two floats a float.
fn arithmetic(
    int_kernel: ScalarKernel,
    float_kernel: ScalarKernel,
) -> Vec<Signature<ScalarKernel>> {
    vec![
        binary(int(), int(), int(), int_kernel),
        binary(float(), float(), float(), float_kernel),
    ]
}

/// Two ints or two floats give a bool.
fn comparisons(
    int_kernel: ScalarKernel,
    float_kernel: ScalarKernel,
) -> Vec<Signature<ScalarKernel>> {
    vec![
        binary(int(), int(), PrimitiveType::Bool, int_kernel),
        binary(float(), float(), PrimitiveType::Bool, float_kernel),
    ]
}

/// Two ints, two floats, two texts or two bools give a bool.
fn equalities(
    int_kernel: ScalarKernel,
    float_kernel: ScalarKernel,
    text_kernel: ScalarKernel,
    bool_kernel: ScalarKernel,
) -> Vec<Signature<ScalarKernel>> {
    let mut signatures = comparisons(int_kernel, float_kernel);
    signatures.push(binary(text(), text(), PrimitiveType::Bool, text_kernel));
    signatures.push(binary(
        PrimitiveType::Bool,
        PrimitiveType::Bool,
        PrimitiveType::Bool,
        bool_kernel,
    ));
    signatures
}

/// `and` or `or`, which gets null and error operands.
fn connective(name: &str, kernel: ScalarKernel) -> ScalarOp {
    let signature = binary(
        PrimitiveType::Bool,
        PrimitiveType::Bool,
        PrimitiveType::Bool,
        kernel,
    );
    ScalarOp::new(name, vec![signature], true)
}

/// A function that gives an error or null operand's error or null.
fn strict(name: &str, signatures: Vec<Signature<ScalarKernel>>) -> ScalarOp {
    ScalarOp::new(name, signatures, false)
}

/// Every scalar function, in the order of `SCALAR_FUNCTIONS`.
pub fn scalar_functions() -> Vec<Arc<ScalarOp>> {
    // Subtraction, and negation with one operand.
    let mut minus = arithmetic(subtract_int, subtract_float);
    minus.push(unary("operand", int(), int(), negate_int));
    minus.push(unary("operand", float(), float(), negate_float));

    let ops = vec![
        strict("+", arithmetic(add_int, add_float)),
        strict("-", minus),
        strict("*", arithmetic(multiply_int, multiply_float)),
        // Two ints divide into a float, exactly rounded: `7 / 2` is `3.5`.
        strict(
            "/",
            vec![
                binary(int(), int(), float(), divide_int),
                binary(float(), float(), float(), divide_float),
            ],
        ),
        strict("//", vec![binary(int(), int(), int(), floor_divide_int)]),
        // Floored, like `//`, so `a = (a // b) * b + a % b` holds for ints.
        strict("%", arithmetic(modulo_int, modulo_float)),
        strict(
            "=",
            equalities(
                compare!(int_of, ==),
                compare!(float_of, ==),
                compare!(text_of, ==),
                compare!(bool_of, ==),
            ),
        ),
        strict(
            "!=",
            equalities(
                compare!(int_of, !=),
                compare!(float_of, !=),
                compare!(text_of, !=),
                compare!(bool_of, !=),
            ),
        ),
        strict("<", comparisons(compare!(int_of, <), compare!(float_of, <))),
        strict(
            "<=",
            comparisons(compare!(int_of, <=), compare!(float_of, <=)),
        ),
        strict(">", comparisons(compare!(int_of, >), compare!(float_of, >))),
        strict(
            ">=",
            comparisons(compare!(int_of, >=), compare!(float_of, >=)),
        ),
        connective("and", and),
        connective("or", or),
        strict(
            "not",
            vec![unary(
                "operand",
                PrimitiveType::Bool,
                PrimitiveType::Bool,
                not,
            )],
        ),
        strict(
            "?",
            vec![unary(
                "operand",
                PrimitiveType::Type,
                PrimitiveType::Type,
                optional_type,
            )],
        ),
        strict(
            "list",
            // The type of the list's items.
            vec![unary(
                "item",
                PrimitiveType::Type,
                PrimitiveType::Type,
                list_type,
            )],
        ),
    ];
    ops.into_iter().map(Arc::new).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::functions::{NoSignature, choose_signature};
    use crate::stdlib::tests_data::{FLOAT_ARITH, FLOAT_MOD, INT_FLOORDIV, INT_MOD, INT_TRUE_DIV};
    use crate::stdlib::types::type_catalog;
    use crate::types::nql_type::ElementKind;
    use crate::types::value::ErrorValue;

    fn function(name: &str) -> Arc<ScalarOp> {
        let mut ops = scalar_functions().into_iter();
        ops.find(|op| op.name == name).unwrap()
    }

    /// The kernel of `name`'s signature for these parameter types, applied.
    fn apply(name: &str, parameters: &[&str], values: &[&Value]) -> KernelResult {
        let op = function(name);
        let mut signatures = op.signatures.iter();
        let signature = signatures
            .find(|s| {
                let types = s.parameter_types();
                types
                    .iter()
                    .map(|p| p.name())
                    .eq(parameters.iter().copied())
            })
            .unwrap();
        (signature.kernel)(values)
    }

    fn ints(name: &str, a: i64, b: i64) -> KernelResult {
        apply(name, &["int", "int"], &[&int_value(a), &int_value(b)])
    }

    fn floats(name: &str, a: f64, b: f64) -> KernelResult {
        apply(
            name,
            &["float", "float"],
            &[&float_value(a), &float_value(b)],
        )
    }

    fn error_value(message: &str) -> Value {
        Value::Error(ErrorValue {
            message: message.into(),
        })
    }

    /// The expected result of the tables: an int, or `E:` and an error.
    fn expected_int(expected: &str) -> KernelResult {
        match expected.strip_prefix("E:") {
            Some(message) => Err(message.to_string()),
            None => Ok(int_value(expected.parse().unwrap())),
        }
    }

    /// Whether `result` has the bits `expected`, or both are NaN, whose bits
    /// are the platform's.
    fn is_float(result: &KernelResult, expected: u64) -> bool {
        let Ok(value) = result else {
            return false;
        };
        let (actual, expected) = (float_of(value), f64::from_bits(expected));
        match expected.is_nan() {
            true => actual.is_nan(),
            false => actual.to_bits() == expected.to_bits(),
        }
    }

    #[test]
    fn int_true_division_is_correctly_rounded() {
        for (a, b, expected) in INT_TRUE_DIV {
            let actual = ints("/", *a, *b);

            assert!(is_float(&actual, *expected), "{a} / {b}: {actual:?}");
        }
    }

    #[test]
    fn int_floor_division_and_modulo_match_python() {
        for (a, b, expected) in INT_FLOORDIV {
            assert_eq!(ints("//", *a, *b), expected_int(expected), "{a} // {b}");
        }
        for (a, b, expected) in INT_MOD {
            assert_eq!(ints("%", *a, *b), expected_int(expected), "{a} % {b}");
        }
    }

    #[test]
    fn int_arithmetic_is_checked() {
        let overflow = Err("integer overflow".to_string());
        let negate = |n: i64| apply("-", &["int"], &[&int_value(n)]);

        assert_eq!(ints("+", i64::MAX, 1), overflow);
        assert_eq!(ints("-", i64::MIN, 1), overflow);
        assert_eq!(ints("*", i64::MAX, 2), overflow);
        assert_eq!(ints("*", i64::MIN, -1), overflow);
        assert_eq!(ints("//", i64::MIN, -1), overflow);
        assert_eq!(negate(i64::MIN), overflow);
        assert_eq!(negate(5), Ok(int_value(-5)));
        assert_eq!(ints("+", i64::MAX, -1), Ok(int_value(i64::MAX - 1)));
        assert_eq!(ints("%", i64::MIN, -1), Ok(int_value(0)));
    }

    #[test]
    fn ints_beyond_the_precision_of_a_float_are_exact() {
        // 2^53 + 1 is no float.
        let big = (1 << 53) + 1;

        assert_eq!(ints("+", big, 0), Ok(int_value(big)));
        assert_eq!(ints("=", big, big - 1), Ok(bool_value(false)));
        assert_eq!(ints(">", big, big - 1), Ok(bool_value(true)));
    }

    #[test]
    fn division_by_zero_messages() {
        let division = Err("division by zero".to_string());
        let modulo = Err("modulo by zero".to_string());

        assert_eq!(ints("/", 1, 0), division);
        assert_eq!(ints("//", 1, 0), division);
        assert_eq!(ints("%", 1, 0), modulo);
        for zero in [0.0, -0.0] {
            assert_eq!(floats("/", 1.0, zero), division);
            assert_eq!(floats("%", 1.0, zero), modulo);
        }
    }

    #[test]
    fn float_arithmetic_and_modulo_match_python() {
        for (a, b, quotient, product, sum, difference) in FLOAT_ARITH {
            let (x, y) = (f64::from_bits(*a), f64::from_bits(*b));

            assert!(is_float(&floats("*", x, y), *product), "{x:e} * {y:e}");
            assert!(is_float(&floats("+", x, y), *sum), "{x:e} + {y:e}");
            assert!(is_float(&floats("-", x, y), *difference), "{x:e} - {y:e}");
            if y != 0.0 {
                assert!(is_float(&floats("/", x, y), *quotient), "{x:e} / {y:e}");
            }
        }
        for (a, b, expected) in FLOAT_MOD {
            let (x, y) = (f64::from_bits(*a), f64::from_bits(*b));

            assert!(is_float(&floats("%", x, y), *expected), "{x:e} % {y:e}");
        }
    }

    #[test]
    fn a_float_remainder_has_the_sign_of_the_divisor() {
        let cases = [
            (-4.0, 2.0, 0.0),
            (4.0, -2.0, -0.0),
            (5.0, f64::NEG_INFINITY, f64::NEG_INFINITY),
            (f64::INFINITY, 2.0, f64::NAN),
            (f64::NAN, 2.0, f64::NAN),
        ];

        for (a, b, expected) in cases {
            let actual = floats("%", a, b);

            assert!(is_float(&actual, expected.to_bits()), "{a} % {b}");
        }
    }

    #[test]
    fn comparisons_of_each_type() {
        let (t, f) = (Ok(bool_value(true)), Ok(bool_value(false)));
        let text = |s: &str| Value::Scalar(Scalar::Text(s.into()));
        let texts = |name, a, b| apply(name, &["text", "text"], &[&text(a), &text(b)]);
        let bools = |name, a, b| apply(name, &["bool", "bool"], &[&bool_value(a), &bool_value(b)]);

        assert_eq!(floats("=", f64::NAN, f64::NAN), f);
        assert_eq!(floats("!=", f64::NAN, f64::NAN), t);
        assert_eq!(floats("<", f64::NAN, 1.0), f);
        assert_eq!(floats(">=", f64::NAN, 1.0), f);
        assert_eq!(floats("=", 0.0, -0.0), t);
        assert_eq!(ints("<=", 2, 2), t);
        assert_eq!(ints(">", 2, 2), f);
        assert_eq!(texts("=", "a", "b"), f);
        assert_eq!(texts("!=", "a", "b"), t);
        assert_eq!(bools("=", true, true), t);
        assert_eq!(bools("!=", true, true), f);
        assert_eq!(apply("not", &["bool"], &[&bool_value(true)]), f);
    }

    #[test]
    fn and_or_decide_on_null_and_error_operands() {
        let t = bool_value(true);
        let f = bool_value(false);
        let n = Value::Null;
        let e1 = error_value("first");
        let e2 = error_value("second");
        let cases = [
            // (left, right, and, or)
            (&t, &t, &t, &t),
            (&t, &f, &f, &t),
            (&f, &t, &f, &t),
            (&f, &f, &f, &f),
            (&t, &n, &n, &t),
            (&n, &t, &n, &t),
            (&f, &n, &f, &n),
            (&n, &f, &f, &n),
            (&n, &n, &n, &n),
            (&t, &e1, &e1, &t),
            (&e1, &t, &e1, &t),
            (&f, &e1, &f, &e1),
            (&e1, &f, &f, &e1),
            (&n, &e1, &e1, &e1),
            (&e1, &n, &e1, &e1),
            (&e1, &e2, &e1, &e1),
            (&e2, &e1, &e2, &e2),
        ];
        let bools = ["bool", "bool"];

        for (a, b, and, or) in cases {
            assert_eq!(
                apply("and", &bools, &[a, b]).as_ref(),
                Ok(and),
                "{a:?} {b:?}"
            );
            assert_eq!(apply("or", &bools, &[a, b]).as_ref(), Ok(or), "{a:?} {b:?}");
        }
    }

    #[test]
    fn only_and_and_or_get_null_and_error_elements() {
        for op in scalar_functions() {
            let connective = ["and", "or"].contains(&op.name.as_str());

            assert_eq!(op.takes_null_and_error_elements, connective, "{}", op.name);
        }
    }

    #[test]
    fn a_type_is_made_optional_once_and_listed() {
        let scalar = |kind, optional| type_value(kind, optional);
        let int_kind = TypeValueKind::Primitive(int());
        let int_type = scalar(int_kind.clone(), false);
        let optional = |value: &Value| apply("?", &["type"], &[value]);
        let list = |value: &Value| apply("list", &["type"], &[value]);

        let maybe_int = optional(&int_type).unwrap();
        let ints = list(&maybe_int).unwrap();
        let maybe_ints = optional(&ints).unwrap();

        assert_eq!(maybe_int, scalar(int_kind, true));
        assert_eq!(type_of(&ints).to_string(), "list(int?)");
        assert_eq!(type_of(&maybe_ints).to_string(), "list(int?)?");
        assert_eq!(
            optional(&maybe_int),
            Err("type 'int?' is already optional".to_string())
        );
        assert_eq!(
            optional(&maybe_ints),
            Err("type 'list(int?)?' is already optional".to_string())
        );
        assert_eq!(function("list").signatures[0].parameters[0].name, "item");
    }

    /// The signature chosen for arguments of these types, by its index, and
    /// which arguments are converted.
    fn choice(name: &str, arguments: &[&str]) -> Result<(usize, Vec<bool>), NoSignature> {
        let op = function(name);
        let primitives: Vec<PrimitiveType> = arguments
            .iter()
            .map(|name| PrimitiveType::from_name(name))
            .collect();
        let kinds: Vec<ElementKind<'_>> = primitives.iter().map(ElementKind::Primitive).collect();
        choose_signature(&op.signatures, &kinds, &type_catalog()).map(|choice| {
            let converted = choice.conversions.iter().map(Option::is_some).collect();
            (choice.index, converted)
        })
    }

    #[test]
    fn a_signature_is_chosen_with_the_default_type_catalog() {
        let none = Err(NoSignature::NoneFits);

        assert_eq!(choice("+", &["int", "int"]), Ok((0, vec![false, false])));
        assert_eq!(choice("+", &["int", "float"]), Ok((1, vec![true, false])));
        assert_eq!(choice("+", &["float", "int"]), Ok((1, vec![false, true])));
        assert_eq!(
            choice("+", &["float", "float"]),
            Ok((1, vec![false, false]))
        );
        assert_eq!(choice("+", &["text", "text"]), none);
        assert_eq!(choice("-", &["int", "int"]), Ok((0, vec![false, false])));
        assert_eq!(choice("-", &["int"]), Ok((2, vec![false])));
        assert_eq!(choice("-", &["float"]), Ok((3, vec![false])));
        assert_eq!(choice("-", &["text"]), none);
        assert_eq!(choice("/", &["int", "int"]), Ok((0, vec![false, false])));
        // `//` is declared for ints only.
        assert_eq!(choice("//", &["float", "float"]), none);
        assert_eq!(choice("//", &["int", "float"]), none);
        assert_eq!(choice("<", &["bool", "bool"]), none);
        assert_eq!(choice("=", &["text", "text"]), Ok((2, vec![false, false])));
        assert_eq!(choice("=", &["bool", "bool"]), Ok((3, vec![false, false])));
        assert_eq!(choice("=", &["int", "text"]), none);
        assert_eq!(choice("=", &["timestamp", "timestamp"]), none);
        assert_eq!(
            choice("and", &["bool", "bool"]),
            Ok((0, vec![false, false]))
        );
        assert_eq!(choice("and", &["int", "bool"]), none);
        assert_eq!(choice("?", &["type"]), Ok((0, vec![false])));
        assert_eq!(choice("list", &["int"]), none);
    }
}
