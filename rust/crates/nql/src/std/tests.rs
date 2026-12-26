//! Tests of the standard catalogs. Expected values in `tests_data.rs` were
//! computed by `python3` (CPython's `int`, `float` and builtin operators).

mod data {
    include!("tests_data.rs");
}

use super::conforms::conforms;
use super::corpus::load_catalogs;
use super::operators::*;
use super::time_functions::windows;
use super::types::{float, int, text, type_catalog};
use super::{aggregates, function_catalog};
use crate::plan::catalog::{check_type_catalog, TypeCatalog};
use crate::plan::functions::{
    choose_signature, Function, NoSignature, ScalarFunction, ScalarSignature,
};
use crate::types::cardinality::{Alignment, Origin};
use crate::types::element::{FieldDef, Kind, PrimitiveType};
use crate::types::time::Timestamp;
use crate::types::ty::{cardinality_of, NqlType};
use crate::types::value::{LiteralForm, Value};

fn f(bits: u64) -> Value {
    Value::Float(f64::from_bits(bits))
}

fn same_float(actual: &Value, expected: u64) -> bool {
    let Value::Float(actual) = actual else {
        return false;
    };
    let expected = f64::from_bits(expected);
    (actual.is_nan() && expected.is_nan()) || actual.to_bits() == expected.to_bits()
}

fn int_result(result: Result<Value, String>) -> String {
    match result {
        Ok(Value::Int(n)) => n.to_string(),
        Ok(other) => panic!("not an int: {other:?}"),
        Err(message) => format!("E:{message}"),
    }
}

// --- Kernels -----------------------------------------------------------------

#[test]
fn int_true_division_is_correctly_rounded() {
    for (a, b, expected) in data::INT_TRUE_DIV {
        let actual = div_int(&Value::Int(*a), &Value::Int(*b)).unwrap();
        assert!(same_float(&actual, *expected), "{a} / {b}: {actual:?}");
    }
}

#[test]
fn int_floor_division_and_modulo_match_python() {
    for (a, b, expected) in data::INT_FLOORDIV {
        let actual = int_result(floordiv_int(&Value::Int(*a), &Value::Int(*b)));
        assert_eq!(actual, *expected, "{a} // {b}");
    }
    for (a, b, expected) in data::INT_MOD {
        let actual = int_result(mod_int(&Value::Int(*a), &Value::Int(*b)));
        assert_eq!(actual, *expected, "{a} % {b}");
    }
}

#[test]
fn int_arithmetic_is_checked() {
    let max = Value::Int(i64::MAX);
    let min = Value::Int(i64::MIN);
    let one = Value::Int(1);
    assert_eq!(add_int(&max, &one), Err("integer overflow".to_string()));
    assert_eq!(sub_int(&min, &one), Err("integer overflow".to_string()));
    assert_eq!(
        mul_int(&max, &Value::Int(2)),
        Err("integer overflow".to_string())
    );
    assert_eq!(
        mul_int(&min, &Value::Int(-1)),
        Err("integer overflow".to_string())
    );
    assert_eq!(neg_int(&min), Err("integer overflow".to_string()));
    assert_eq!(neg_int(&Value::Int(5)), Ok(Value::Int(-5)));
    assert_eq!(add_int(&max, &Value::Int(-1)), Ok(Value::Int(i64::MAX - 1)));
    assert_eq!(
        floordiv_int(&min, &Value::Int(-1)),
        Err("integer overflow".to_string())
    );
    assert_eq!(mod_int(&min, &Value::Int(-1)), Ok(Value::Int(0)));
}

#[test]
fn division_by_zero_messages() {
    let zero = Value::Int(0);
    let one = Value::Int(1);
    assert_eq!(div_int(&one, &zero), Err("division by zero".to_string()));
    assert_eq!(
        floordiv_int(&one, &zero),
        Err("division by zero".to_string())
    );
    assert_eq!(mod_int(&one, &zero), Err("modulo by zero".to_string()));
    for zero in [0.0, -0.0] {
        let (one, zero) = (Value::Float(1.0), Value::Float(zero));
        assert_eq!(div_float(&one, &zero), Err("division by zero".to_string()));
        assert_eq!(mod_float(&one, &zero), Err("modulo by zero".to_string()));
    }
}

#[test]
fn float_arithmetic_and_modulo_match_python() {
    for (a, b, quotient, product, sum, difference) in data::FLOAT_ARITH {
        let (x, y) = (f(*a), f(*b));
        assert!(
            same_float(&mul_float(&x, &y).unwrap(), *product),
            "{a:#x} * {b:#x}"
        );
        assert!(
            same_float(&add_float(&x, &y).unwrap(), *sum),
            "{a:#x} + {b:#x}"
        );
        assert!(
            same_float(&sub_float(&x, &y).unwrap(), *difference),
            "{a:#x} - {b:#x}"
        );
        if f64::from_bits(*b) != 0.0 {
            assert!(
                same_float(&div_float(&x, &y).unwrap(), *quotient),
                "{a:#x} / {b:#x}"
            );
        }
    }
    for (a, b, expected) in data::FLOAT_MOD {
        let actual = mod_float(&f(*a), &f(*b)).unwrap();
        assert!(
            same_float(&actual, *expected),
            "{a:#x} % {b:#x}: {actual:?}"
        );
    }
    // The cases the spike plan names.
    let m = |a: f64, b: f64| float_mod(a, b);
    assert_eq!(m(-4.0, 2.0).to_bits(), 0.0_f64.to_bits());
    assert_eq!(m(4.0, -2.0).to_bits(), (-0.0_f64).to_bits());
    assert_eq!(m(5.0, f64::NEG_INFINITY), f64::NEG_INFINITY);
    assert!(m(f64::INFINITY, 2.0).is_nan());
    assert!(m(f64::NAN, 2.0).is_nan());
}

#[test]
fn int_to_float_rounds_to_nearest_even() {
    let types = type_catalog();
    let conversion = types.conversion(&int(), &float()).unwrap();
    assert!(conversion.implicit);
    for (n, expected) in data::INT_TO_FLOAT {
        let actual = conversion.apply(&Value::Int(*n)).unwrap();
        assert!(same_float(&actual, *expected), "float({n})");
    }
}

#[test]
fn comparisons() {
    let nan = Value::Float(f64::NAN);
    let one = Value::Float(1.0);
    assert_eq!(eq_float(&nan, &nan), Ok(Value::Bool(false)));
    assert_eq!(ne_float(&nan, &nan), Ok(Value::Bool(true)));
    assert_eq!(lt_float(&nan, &one), Ok(Value::Bool(false)));
    assert_eq!(ge_float(&nan, &one), Ok(Value::Bool(false)));
    assert_eq!(
        eq_float(&Value::Float(0.0), &Value::Float(-0.0)),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        le_int(&Value::Int(2), &Value::Int(2)),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        gt_int(&Value::Int(2), &Value::Int(2)),
        Ok(Value::Bool(false))
    );
    let (a, b): (Value, Value) = (Value::Text("a".into()), Value::Text("b".into()));
    assert_eq!(eq_text(&a, &b), Ok(Value::Bool(false)));
    assert_eq!(ne_text(&a, &b), Ok(Value::Bool(true)));
    assert_eq!(
        eq_bool(&Value::Bool(true), &Value::Bool(true)),
        Ok(Value::Bool(true))
    );
    assert_eq!(not(&Value::Bool(true)), Ok(Value::Bool(false)));
}

#[test]
#[should_panic(expected = "are not values of int")]
fn kernels_assert_their_operand_types() {
    let _ = add_int(&Value::Int(1), &Value::Float(1.0));
}

#[test]
fn and_or_decide_on_null_and_error_operands() {
    let t = Value::Bool(true);
    let fa = Value::Bool(false);
    let n = Value::Null;
    let e1 = Value::Error("first".into());
    let e2 = Value::Error("second".into());
    let cases = [
        // (a, b, and, or), as SQL's three-valued logic with errors.
        (&t, &t, &t, &t),
        (&t, &fa, &fa, &t),
        (&fa, &t, &fa, &t),
        (&fa, &fa, &fa, &fa),
        (&t, &n, &n, &t),
        (&n, &t, &n, &t),
        (&fa, &n, &fa, &n),
        (&n, &fa, &fa, &n),
        (&n, &n, &n, &n),
        (&t, &e1, &e1, &t),
        (&e1, &t, &e1, &t),
        (&fa, &e1, &fa, &e1),
        (&e1, &fa, &fa, &e1),
        (&n, &e1, &e1, &e1),
        (&e1, &n, &e1, &e1),
        (&e1, &e2, &e1, &e1),
        (&e2, &e1, &e2, &e2),
    ];
    for (a, b, and_expected, or_expected) in cases {
        assert_eq!(&and(a, b).unwrap(), and_expected, "{a:?} and {b:?}");
        assert_eq!(&or(a, b).unwrap(), or_expected, "{a:?} or {b:?}");
    }
}

// --- Aggregates ----------------------------------------------------------------

#[test]
fn count_and_single() {
    use aggregates::{count, single};
    let values = vec![Value::Null, Value::Error("x".into()), Value::Int(1)];
    assert_eq!(count(&values), Ok(Value::Int(3)));
    assert_eq!(count(&[]), Ok(Value::Int(0)));
    assert_eq!(single(&[Value::Int(4)]), Ok(Value::Int(4)));
    assert_eq!(
        single(&[Value::Error("x".into())]),
        Ok(Value::Error("x".into()))
    );
    assert_eq!(
        single(&[]),
        Err("single needs exactly one element, got 0 elements".to_string())
    );
    assert_eq!(
        single(&values),
        Err("single needs exactly one element, got 3 elements".to_string())
    );
}

#[test]
fn int_folds() {
    use aggregates::*;
    let xs: Vec<Value> = [3, -1, 7, 7, 2].iter().map(|n| Value::Int(*n)).collect();
    assert_eq!(sum_int(&xs), Ok(Value::Int(18)));
    assert_eq!(sum_int(&[]), Ok(Value::Int(0)));
    assert_eq!(min_int(&xs), Ok(Value::Int(-1)));
    assert_eq!(max_int(&xs), Ok(Value::Int(7)));
    assert_eq!(min_int(&[]), Ok(Value::Null));
    assert_eq!(max_int(&[]), Ok(Value::Null));
    assert_eq!(
        sum_int(&[Value::Int(i64::MAX), Value::Int(1)]),
        Err("integer overflow".to_string())
    );
    // Only the final sum is checked, as in Python: an intermediate total
    // beyond i64 is fine when the result fits.
    assert_eq!(
        sum_int(&[Value::Int(i64::MAX), Value::Int(1), Value::Int(-1)]),
        Ok(Value::Int(i64::MAX))
    );
    assert_eq!(
        sum_int(&[
            Value::Int(i64::MAX),
            Value::Int(1),
            Value::Int(1),
            Value::Int(-1)
        ]),
        Err("integer overflow".to_string())
    );
}

#[test]
fn float_folds_match_python() {
    use aggregates::*;
    for (elements, sum, min, max, average) in data::FLOAT_LISTS {
        let values: Vec<Value> = elements.iter().map(|b| f(*b)).collect();
        assert!(
            same_float(&sum_float(&values).unwrap(), *sum),
            "sum {elements:x?}"
        );
        // With a NaN, `min` and `max` follow the one order of values, not
        // Python's: NaN is after every other float.
        let numbers: Vec<f64> = elements.iter().map(|b| f64::from_bits(*b)).collect();
        if numbers.iter().any(|x| x.is_nan()) {
            let Value::Float(least) = min_float(&values).unwrap() else {
                panic!("min {elements:x?}");
            };
            assert_eq!(least.is_nan(), numbers.iter().all(|x| x.is_nan()));
            assert!(matches!(max_float(&values), Ok(Value::Float(x)) if x.is_nan()));
            continue;
        }
        for (name, actual, expected) in [
            ("min", min_float(&values).unwrap(), min),
            ("max", max_float(&values).unwrap(), max),
            ("avg", avg(&values).unwrap(), average),
        ] {
            match expected {
                None => assert_eq!(actual, Value::Null, "{name} {elements:x?}"),
                Some(bits) => assert!(
                    same_float(&actual, *bits),
                    "{name} {elements:x?}: {actual:?}"
                ),
            }
        }
    }
}

#[test]
fn any_and_all_are_three_valued() {
    use aggregates::{all, any};
    let t = Value::Bool(true);
    let fa = Value::Bool(false);
    let e = Value::Error("boom".into());
    assert_eq!(any(&[]), Ok(Value::Bool(false)));
    assert_eq!(all(&[]), Ok(Value::Bool(true)));
    assert_eq!(any(&[fa.clone(), t.clone()]), Ok(t.clone()));
    assert_eq!(any(&[e.clone(), t.clone()]), Ok(t.clone()));
    assert_eq!(any(&[e.clone(), fa.clone()]), Ok(e.clone()));
    assert_eq!(any(&[fa.clone(), fa.clone()]), Ok(fa.clone()));
    assert_eq!(all(&[t.clone(), fa.clone(), e.clone()]), Ok(fa.clone()));
    assert_eq!(all(&[t.clone(), e.clone()]), Ok(e.clone()));
    assert_eq!(all(&[t.clone(), t.clone()]), Ok(t));
}

/// A primitive under `axes` list levels.
fn list_type(name: &str, optional: bool, axes: usize) -> NqlType {
    (0..axes).fold(scalar(name, optional), |item, _| {
        NqlType::list(
            Alignment::minted(crate::types::cardinality::Minted::Rows),
            item,
            false,
        )
    })
}

fn scalar(name: &str, optional: bool) -> NqlType {
    NqlType::new(PrimitiveType::new(name), optional)
}

fn signature_for(
    name: &str,
    element: &NqlType,
) -> Result<crate::plan::functions::AggregateSignature, String> {
    let aggregate = aggregates::aggregates()
        .into_iter()
        .find(|a| a.name() == name)
        .unwrap();
    aggregate.signature_for(element, &type_catalog())
}

#[test]
fn signature_for_picks_types_and_results() {
    let sum_int = signature_for("sum", &scalar("int", false)).unwrap();
    assert_eq!(sum_int.element, scalar("int", false));
    assert_eq!(sum_int.result, scalar("int", false));
    let min_float = signature_for("min", &scalar("float", false)).unwrap();
    assert_eq!(min_float.result, scalar("float", true));
    // avg of ints converts them to floats.
    let avg = signature_for("avg", &scalar("int", false)).unwrap();
    assert_eq!(avg.element, scalar("float", false));
    assert_eq!(avg.result, scalar("float", true));
    let any = signature_for("any", &scalar("bool", false)).unwrap();
    assert_eq!(any.result, scalar("bool", false));
    // count takes anything and gives a non-optional int; single gives it back.
    let odd = list_type("text", true, 2);
    let count = signature_for("count", &odd).unwrap();
    assert_eq!(count.element, odd);
    assert_eq!(count.result, scalar("int", false));
    let single = signature_for("single", &odd).unwrap();
    assert_eq!(single.result, odd);
}

#[test]
fn signature_for_messages() {
    let message = |name: &str, element: NqlType| signature_for(name, &element).unwrap_err();
    assert_eq!(
        message("sum", scalar("text", false)),
        "aggregate 'sum' not supported for this type"
    );
    assert_eq!(
        message("avg", scalar("bool", false)),
        "aggregate 'avg' not supported for this type"
    );
    let strukt = NqlType::structure(vec![FieldDef::new("x", scalar("int", false))], false);
    assert_eq!(
        message("max", strukt),
        "aggregate 'max' not supported for this type"
    );
    assert_eq!(
        message("sum", list_type("int", false, 1)),
        "aggregate 'sum' takes a list of scalar elements, but each element here is a list; \
         flatten first: sum(flatten(...))"
    );
    // An element that may be null is skipped, not refused.
    assert!(signature_for("min", &scalar("int", true)).is_ok());
    // A list of optional values is checked after the list check.
    assert_eq!(
        message("any", list_type("bool", true, 1)),
        "aggregate 'any' takes a list of scalar elements, but each element here is a list; \
         flatten first: any(flatten(...))"
    );
}

// --- Catalogs --------------------------------------------------------------------

#[test]
fn default_type_catalog() {
    let types = type_catalog();
    check_type_catalog(&types);
    let names: Vec<&str> = types.primitives().iter().map(|p| p.name()).collect();
    assert_eq!(
        names,
        [
            "int",
            "float",
            "text",
            "timestamp",
            "bytes",
            "decimal",
            "date"
        ]
    );
    let (ty, value) = types.literal(LiteralForm::Int, &Value::Int(3));
    assert_eq!(ty, scalar("int", false));
    assert_eq!(value, Value::Int(3));
    let (ty, _) = types.literal(LiteralForm::Float, &Value::Float(3.0));
    assert_eq!(ty, scalar("float", false));
    let (ty, _) = types.literal(LiteralForm::Text, &Value::Text("a".into()));
    assert_eq!(ty, scalar("text", false));
    assert!(types
        .implicit_conversion(&Kind::primitive("int"), &Kind::primitive("float"))
        .is_some());
    assert!(types
        .implicit_conversion(&Kind::primitive("float"), &Kind::primitive("int"))
        .is_none());
    assert!(!types.conversion(&float(), &int()).unwrap().implicit);
    // Not declared: it follows from the domains, and only a cast may use it.
    assert!(!types.conversion(&text(), &int()).unwrap().implicit);
}

#[test]
fn function_catalog_holds_every_function() {
    let catalog = function_catalog();
    let names: Vec<&str> = catalog.functions.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        [
            "!=",
            "%",
            "*",
            "+",
            "-",
            "/",
            "//",
            "<",
            "<=",
            "=",
            ">",
            ">=",
            "?",
            "abs",
            "add",
            "add_days",
            "add_seconds",
            "all",
            "and",
            "any",
            "asc",
            "avg",
            "ceil",
            "concat",
            "contains",
            "count",
            "date",
            "day",
            "desc",
            "distinct",
            "ends_with",
            "entries",
            "epoch",
            "extract",
            "flatten",
            "floor",
            "group",
            "has_value",
            "hour",
            "join",
            "kind",
            "length",
            "list",
            "lower",
            "matches",
            "max",
            "min",
            "minute",
            "month",
            "not",
            "or",
            "quarter",
            "recurse",
            "replace",
            "round",
            "second",
            "seconds_between",
            "sessions",
            "single",
            "slice",
            "sort",
            "split",
            "starts_with",
            "sum",
            "trim",
            "truncate",
            "union",
            "union_all",
            "upper",
            "weekday",
            "windows",
            "year",
        ]
    );
}

fn scalar_function(name: &str) -> std::sync::Arc<ScalarFunction> {
    function_catalog()
        .function(name)
        .and_then(Function::as_scalar)
        .expect("a scalar function")
}

fn choice(symbol: &str, arguments: &[&str]) -> Result<(usize, Vec<bool>), NoSignature> {
    let function = scalar_function(symbol);
    let kinds: Vec<Kind> = arguments.iter().map(|n| Kind::primitive(n)).collect();
    let kinds: Vec<&Kind> = kinds.iter().collect();
    choose_signature(&function.signatures, &kinds, &type_catalog())
        .map(|c| (c.index, c.conversions.iter().map(Option::is_some).collect()))
}

#[test]
fn choose_signature_with_the_real_catalog() {
    // int + float picks the float signature, converting the int.
    assert_eq!(choice("+", &["int", "float"]), Ok((1, vec![true, false])));
    assert_eq!(choice("+", &["float", "int"]), Ok((1, vec![false, true])));
    assert_eq!(choice("+", &["int", "int"]), Ok((0, vec![false, false])));
    assert_eq!(
        choice("+", &["float", "float"]),
        Ok((1, vec![false, false]))
    );
    assert_eq!(choice("+", &["text", "text"]), Err(NoSignature::NoneFits));
    assert_eq!(choice("<", &["bool", "bool"]), Err(NoSignature::NoneFits));
    assert_eq!(choice("=", &["text", "text"]), Ok((2, vec![false, false])));
    // `-` is negation too.
    assert_eq!(choice("-", &["int"]), Ok((2, vec![false])));
}

#[test]
fn explicit_conversions_as_pythons() {
    let types = type_catalog();
    let convert = |source: &PrimitiveType, target: &PrimitiveType, value: Value| {
        let conversion = types.conversion(source, target).expect("declared");
        conversion.apply(&value)
    };
    assert_eq!(
        convert(&float(), &int(), Value::Float(3.0)),
        Ok(Value::Int(3))
    );
    assert_eq!(
        convert(&float(), &int(), Value::Float(1.5)),
        Err("cannot cast 1.5 to int".to_string())
    );
    assert_eq!(
        convert(&float(), &int(), Value::Float(f64::INFINITY)),
        Err("cannot cast inf to int".to_string())
    );
    assert_eq!(
        convert(&float(), &int(), Value::Float(1e300)),
        Err("integer overflow".to_string())
    );
    assert_eq!(
        convert(&int(), &text(), Value::Int(-7)),
        Ok(Value::Text("-7".into()))
    );
    assert_eq!(
        convert(&PrimitiveType::bool(), &text(), Value::Bool(true)),
        Ok(Value::Text("true".into()))
    );
}

// --- Corpus ------------------------------------------------------------------------

const CORPUS: &str = include_str!("../../../../corpus/corpus.json");

#[test]
fn every_corpus_value_conforms_to_its_type() {
    let catalogs = load_catalogs(CORPUS);
    let names: Vec<&str> = catalogs.keys().map(String::as_str).collect();
    assert_eq!(names, ["casts", "optional", "sample", "university"]);
    let mut checked = 0;
    for (catalog_name, catalog) in &catalogs {
        for name in catalog.names() {
            let ty = catalog.get_type(name).unwrap();
            let value = catalog.get_value(name).unwrap();
            assert_eq!(
                conforms(value, ty),
                None,
                "{catalog_name}.{name}: {value:?} against {ty:?}"
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 8 + 22 + 8 + 1);
}

#[test]
fn corpus_values_are_read_by_their_type() {
    let catalogs = load_catalogs(CORPUS);
    let casts = &catalogs["casts"];
    // The int beyond 2^53 survives, and a null stays a null.
    let big = casts.get_value("big").unwrap();
    assert_eq!(big, &Value::Int(9007199254740993));
    let optional = &catalogs["optional"];
    assert_eq!(optional.get_value("mark"), Some(&Value::Null));
    assert_eq!(
        casts.names(),
        ["rows", "big", "zs", "zn", "ys", "xss", "posts", "visits"]
    );
}

fn alignments_in(ty: &NqlType) -> Vec<Alignment> {
    crate::types::alignments::alignments_of(ty)
}

#[test]
fn corpus_alignments_are_shared_by_name() {
    let catalogs = load_catalogs(CORPUS);
    // `casts` makes several alignments with one path: `path#2` is distinct,
    // with origin `path`.
    let mut found_distinct_same_path = false;
    for catalog in catalogs.values() {
        let mut all: Vec<Alignment> = Vec::new();
        for name in catalog.names() {
            all.extend(alignments_in(catalog.get_type(name).unwrap()));
        }
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                if a != b && a.origin == b.origin {
                    found_distinct_same_path = true;
                }
            }
        }
        for a in &all {
            assert!(matches!(&a.origin, Origin::Catalog(path) if !path.contains('#')));
        }
    }
    assert!(found_distinct_same_path);
}

fn mini_catalog() -> String {
    let list = |alignment: &str| {
        format!(
            r#"{{"kind": {{"list": {{"alignment": "{alignment}", "item": {{"kind": {{"primitive": "int"}}, "optional": false}}}}}}, "optional": false}}"#
        )
    };
    format!(
        r#"{{"catalogs": {{"mini": [
            {{"name": "a", "type": {}, "value": [1, 2]}},
            {{"name": "b", "type": {}, "value": [3, 4]}},
            {{"name": "c", "type": {}, "value": [5]}},
            {{"name": "d", "type": {}, "value": []}}
        ]}}}}"#,
        list("rows"),
        list("rows"),
        list("rows#2"),
        list("other"),
    )
}

#[test]
fn same_alignment_string_is_one_alignment_and_hash_n_is_distinct() {
    let catalogs = load_catalogs(&mini_catalog());
    let catalog = &catalogs["mini"];
    let axis = |name: &str| {
        cardinality_of(catalog.get_type(name).unwrap())[0]
            .alignment
            .clone()
    };
    assert_eq!(axis("a"), axis("b"));
    assert_ne!(axis("a"), axis("c"));
    assert_ne!(axis("a"), axis("d"));
    assert_eq!(axis("a").origin, Origin::Catalog("rows".to_string()));
    assert_eq!(axis("c").origin, Origin::Catalog("rows".to_string()));
    assert_eq!(axis("d").origin, Origin::Catalog("other".to_string()));
    // Another load makes new alignments.
    let again = load_catalogs(&mini_catalog());
    assert_ne!(
        cardinality_of(again["mini"].get_type("a").unwrap())[0].alignment,
        axis("a")
    );
}

#[test]
fn floats_in_json_are_read_exactly() {
    let json = r#"{"catalogs": {"f": [
        {"name": "x", "type": {"kind": {"list": {"alignment": "x",
            "item": {"kind": {"primitive": "float"}, "optional": false}}}, "optional": false},
         "value": [{"float": 0.1}, {"float": 5e-324}, {"float": 1.7976931348623157e308},
                   {"float": "inf"}, {"float": "-inf"}, {"float": "nan"}, {"float": 3.0}]}
    ]}}"#;
    let catalogs = load_catalogs(json);
    let Value::List(items) = catalogs["f"].get_value("x").unwrap() else {
        panic!("a list");
    };
    let expected = [
        0.1,
        5e-324,
        f64::MAX,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
        3.0,
    ];
    for (item, expected) in items.iter().zip(expected) {
        let Value::Float(x) = item else {
            panic!("a float")
        };
        assert!(x.to_bits() == expected.to_bits() || (x.is_nan() && expected.is_nan()));
    }
}

// --- conforms ----------------------------------------------------------------------

#[test]
fn conforms_reports_what_does_not_fit() {
    let strukt = |fields: &[(&str, NqlType)]| {
        let fields = fields
            .iter()
            .map(|(n, t)| FieldDef::new(n, t.clone()))
            .collect();
        NqlType::list(
            Alignment::catalog("s"),
            NqlType::structure(fields, false),
            false,
        )
    };
    let ty = strukt(&[("a", scalar("int", false)), ("b", scalar("text", true))]);
    let row = |a: Value, b: Value| Value::Struct(vec![a, b]);
    let ok = Value::List(vec![
        row(Value::Int(1), Value::Null),
        row(Value::Int(2), Value::Text("x".into())),
        Value::Error("e".into()),
    ]);
    assert_eq!(conforms(&ok, &ty), None);
    assert_eq!(
        conforms(&Value::Null, &ty),
        Some("null at level 0 of a non-optional".to_string())
    );
    assert!(conforms(&Value::Int(1), &ty)
        .unwrap()
        .starts_with("expected a list at level 0"));
    let bad_null = Value::List(vec![row(Value::Null, Value::Null)]);
    assert_eq!(
        conforms(&bad_null, &ty),
        Some("a: null at level 0 of a non-optional".to_string())
    );
    let bad_float = Value::List(vec![row(Value::Float(1.0), Value::Null)]);
    assert!(conforms(&bad_float, &ty)
        .unwrap()
        .starts_with("a: Float(1.0) is not a int"));
    let short = Value::List(vec![Value::Struct(vec![Value::Int(1)])]);
    assert!(conforms(&short, &ty)
        .unwrap()
        .starts_with("expected struct with"));
    // An int is not a float, a text is not a timestamp, an element list may
    // hold null where optional.
    assert!(conforms(&Value::Int(1), &scalar("float", false)).is_some());
    let timestamp = scalar("timestamp", false);
    assert!(conforms(&Value::Text("2020-01-01".into()), &timestamp).is_some());
    assert_eq!(
        conforms(&Value::Timestamp(Timestamp::from_date(0)), &timestamp),
        None
    );
    assert_eq!(conforms(&Value::Null, &scalar("int", true)), None);
    let optional_list = NqlType::list(Alignment::catalog("l"), scalar("int", false), true);
    assert_eq!(conforms(&Value::Null, &optional_list), None);
    assert!(conforms(&Value::List(vec![Value::Null]), &optional_list).is_some());
}

// --- Times ---------------------------------------------------------------------

fn monotone(name: &str, index: usize) -> &'static [usize] {
    let function = function_catalog()
        .function(name)
        .and_then(Function::as_scalar);
    ScalarSignature::new(function.expect("a scalar function"), index).monotone_in()
}

#[test]
fn what_is_declared_monotone() {
    assert_eq!(monotone("truncate", 0), [0]);
    assert_eq!(monotone("add_seconds", 0), [0, 1]);
    assert_eq!(monotone("add", 0), [0]);
    for name in ["date", "year", "epoch"] {
        assert_eq!(monotone(name, 0), [0], "{name}");
    }
    for name in ["hour", "weekday", "month", "day", "quarter", "*"] {
        assert_eq!(monotone(name, 0), [0; 0], "{name}");
    }
    assert_eq!(monotone("+", 0), [0, 1]);
    // `-` as a subtraction, then as a negation.
    assert_eq!(monotone("-", 0), [0]);
    assert_eq!(monotone("-", 2), [0; 0]);

    let catalog = type_catalog();
    let casts = |from: &str, to: &str| {
        let [from, to] = [from, to].map(PrimitiveType::new);
        catalog.conversion(&from, &to).map(|c| c.monotone())
    };
    assert_eq!(casts("timestamp", "date"), Some(true));
    assert_eq!(casts("int", "float"), Some(true));
    assert_eq!(casts("int", "text"), Some(false));
}

/// Against the definition: a window holds a time from its start to its size
/// later, and `windows` gives all those that do.
#[test]
fn windows_hold_their_time() {
    let texts = |text: &str| Value::Text(text.into());
    let lengths = [
        "1 second",
        "7 seconds",
        "1 minute",
        "15 minutes",
        "1 hour",
        "1 day",
        "2 weeks",
    ];
    let seconds = [1, 7, 60, 900, 3600, 86_400, 1_209_600];
    for time in [-86_401, -1, 0, 1, 1_772_706_030] {
        let at = Timestamp {
            secs: time,
            nanos: 5,
        };
        for (size, size_seconds) in lengths.iter().zip(seconds) {
            for (every, step) in lengths.iter().zip(seconds) {
                if size_seconds / step > 2000 {
                    continue;
                }
                let found = windows(&Value::Timestamp(at), &texts(size), &texts(every));
                let Value::List(found) = found else {
                    panic!("{found:?}");
                };
                let origin = if step % 604_800 == 0 { -259_200 } else { 0 };
                let mut start = time - (time - origin).rem_euclid(step);
                let mut expected = Vec::new();
                while start + size_seconds > time {
                    expected.push(Value::Timestamp(Timestamp {
                        secs: start,
                        nanos: 0,
                    }));
                    start -= step;
                }
                expected.reverse();
                assert_eq!(found, expected, "{time} {size} {every}");
            }
        }
    }
}
