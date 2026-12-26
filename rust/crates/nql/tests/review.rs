//! Bugs a review of the language found, each with its siblings.

#[allow(dead_code)]
mod common;

use common::catalog;

use nql::exec::describe_result_checked;
use std::panic::AssertUnwindSafe;

use nql::plan::builder::Builder;
use nql::plan::catalog::SchemaCatalog;
use nql::plan::format::{format_lqp, TypeFormatter};
use nql::stdlib::function_catalog;
use nql::stdlib::types::type_catalog;
use nql::syntax::parser::parse;
use nql::types::decimal::Decimal;
use nql::types::domain::{Domain, Storage};
use nql::types::element::PrimitiveType;
use nql::types::ty::NqlType;
use nql::types::value::Value;

/// The result of `query` on the library's catalog with the named `queries`, on
/// one line, or the message of its error.
fn run(mut catalog: SchemaCatalog, queries: &[(&str, &str)], query: &str) -> String {
    for (name, text) in queries {
        catalog.register_query(name, parse(text).expect("a named query parses"));
    }
    let ast = match parse(query) {
        Ok(ast) => ast,
        Err(error) => return format!("parse error: {}", error.message),
    };
    let built = match Builder::new(&catalog, &function_catalog(), &type_catalog()).build(&ast) {
        Ok(built) => built,
        Err(error) => return format!("annotation error: {}", error.message),
    };
    format_lqp(&built.plan, built.root, &mut TypeFormatter::new());
    let (kind, text) = describe_result_checked(&built.plan, built.root, &catalog);
    if kind != "result" {
        return format!("{kind}: {text}");
    }
    text.lines().map(str::trim_start).collect()
}

#[track_caller]
fn check(queries: &[(&str, &str)], cases: &[(&str, &str)]) {
    compare(&|query| run(catalog(), queries, query), cases);
}

/// `check` on the catalog with `add`'s names too.
#[track_caller]
fn check_with(add: fn(&mut SchemaCatalog), cases: &[(&str, &str)]) {
    let with = |query: &str| {
        let mut catalog = catalog();
        add(&mut catalog);
        run(catalog, &[], query)
    };
    compare(&with, cases);
}

/// Values of types that a package declares.
fn unsigned(catalog: &mut SchemaCatalog) {
    let package = |name: &str, domain| {
        PrimitiveType::of_package("arrow", name, domain, Storage::UInt { bytes: 8 })
    };
    let uint64 = package(
        "uint64",
        Domain::Integer {
            min: 0,
            max: u64::MAX.into(),
        },
    );
    let ty = || NqlType::new(uint64.clone(), false);
    let huge = Value::Decimal(Decimal::from_i128(u64::MAX.into()));
    catalog.register("huge", ty(), huge);
    catalog.register("two", ty(), Value::Decimal(Decimal::from_i128(2)));
    let single = NqlType::new(package("float32", Domain::Float { bits: 32 }), false);
    catalog.register("single_precision", single, Value::Float(f64::from(0.1f32)));
}

#[track_caller]
fn compare(run: &dyn Fn(&str) -> String, cases: &[(&str, &str)]) {
    let wrong: Vec<String> = cases
        .iter()
        .filter_map(|(query, expected)| {
            let got = std::panic::catch_unwind(AssertUnwindSafe(|| run(query)))
                .unwrap_or_else(|_| "panic".to_string());
            (got != *expected).then(|| format!("{query}\n  expected {expected}\n  got      {got}"))
        })
        .collect();
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

const QUERIES: [(&str, &str); 5] = [
    ("big", "xs[it > 1]"),
    ("second", "xs[1]"),
    ("one", "1"),
    ("odd", "[10, 20, 30][it > 10]"),
    ("deep", "big[second - 1]"),
];

#[test]
fn a_named_query_first_used_in_brackets() {
    check(
        &QUERIES,
        &[
            ("xs[count(big) - 2]", "3"),
            ("xs[count(big) - 2] + count(big)", "5"),
            ("xs[one]", "1"),
            ("xs[count(xs[one:count(big)])]", "1"),
            ("xs[it > count(big)]", "[3]"),
            ("xs[it = (second ?? 0)]", "[1,1]"),
            ("xs[(deep ?? 0):]", "[1]"),
        ],
    );
}

#[test]
fn a_bracket_in_a_named_query_is_decided_for_itself() {
    check(
        &QUERIES,
        &[
            ("[second, count(odd)]", "[1,2]"),
            ("[1, 2, 3][0] + count(odd)", "3"),
            ("[count(odd), second]", "[2,1]"),
            ("xs[1] + count(big)", "3"),
            ("deep ?? 0", "3"),
        ],
    );
}

#[test]
fn an_index_may_read_the_list_it_indexes() {
    check(
        &[],
        &[
            ("xs[count(xs) - 1]", "1"),
            ("xs[xs[1]]", "1"),
            ("xs[max(xs.(it - 1))]", "2"),
            ("grid.(x => x[count(x) - 1])", "[1,null,2]"),
            ("customers.(orders[count(orders) - 1].id)", "[3,null,4]"),
            ("xs[it = count(xs)]", "[]"),
            ("xs[it > 0]", "[3,1,2,1]"),
            ("customers[top > 1].name", r#"["Ada"]"#),
        ],
    );
}

#[test]
fn decimal_results_round_where_they_have_no_room() {
    check(
        &[],
        &[
            // A quotient keeps 28 digits, which leaves a larger number no
            // room beside it: the result rounds, half to even.
            (
                "\"100000000000\"::decimal + \"1\"::decimal / 3",
                "100000000000.333333333333333333333333333",
            ),
            (
                "\"100000000000\"::decimal - \"2\"::decimal / 3",
                "99999999999.333333333333333333333333333",
            ),
            (
                "(\"1\"::decimal / 3) * \"3000000000000\"::decimal",
                "999999999999.99999999999999990000000000",
            ),
            (
                "sum([\"100000000000\"::decimal, \"1\"::decimal / 3])",
                "100000000000.333333333333333333333333333",
            ),
            (
                "avg([\"100000000000000\"::decimal, \"1\"::decimal / 3])",
                "50000000000000.16666666666667",
            ),
            (
                "\"170141183460469231731687303715884105727\"::decimal + \"1\"::decimal",
                "execution error: out of range for decimal",
            ),
        ],
    );
}

#[test]
fn a_decimal_literal_keeps_its_digits() {
    check(
        &[],
        &[
            (
                "\"0\"::decimal + 12345678901234567.89",
                "12345678901234567.89",
            ),
            (
                "12345678901234567.89 - \"0\"::decimal",
                "12345678901234567.89",
            ),
            (
                "\"0\"::decimal + -12345678901234567.89",
                "-12345678901234567.89",
            ),
            ("12345678901234567.89::decimal", "12345678901234567.89"),
            (
                "[\"0\"::decimal, 0.1234567890123456789]",
                "[0,0.1234567890123456789]",
            ),
            (
                "\"12345678901234567.89\"::decimal = 12345678901234567.89",
                "true",
            ),
            (
                "\"12345678901234567.89\"::decimal = 12345678901234567.88",
                "false",
            ),
        ],
    );
}

#[test]
fn a_literal_with_a_point_is_never_an_integer() {
    check(
        &[],
        &[
            ("xs[0] * 1.0 ?? 0", "3.0"),
            ("xs.(it * 1.0)", "[3.0,1.0,2.0,1.0]"),
        ],
    );
}

#[test]
fn an_index_or_slice_bound_of_any_integer_type() {
    // `uint64` is not one of the standard catalog's types: a source has it.
    check_with(
        unsigned,
        &[
            ("xs[two]", "2"),
            ("xs[huge]", "null"),
            ("xs[two:]", "[2,1]"),
            ("xs[:huge]", "[3,1,2,1]"),
            ("xs[huge:]", "[]"),
        ],
    );
}

#[test]
fn a_function_of_an_integer_stays_in_its_type() {
    check_with(
        unsigned,
        &[
            ("round(huge, -1)", "execution error: integer overflow"),
            ("round(two, -1)", "0"),
            ("abs(two)", "2"),
            ("floor(huge)", "18446744073709551615"),
        ],
    );
}

#[test]
fn shared_subexpressions_of_a_constant_are_read_once() {
    let mut query = String::from("{a0: 1");
    for i in 1..60 {
        query.push_str(&format!(", a{i}: a{} + a{}", i - 1, i - 1));
    }
    query.push_str("}.a0 ?? 0");
    let shared = query.replace("}.a0 ?? 0", ", out: \"1\"::decimal + a59}.out");
    check(&[], &[(&shared, "576460752303423489")]);
}

#[test]
fn a_step_that_takes_part_of_one_dynamic_value() {
    check(
        &[],
        &[
            ("{a: [1, 2, 3]}::dynamic.a[0]", "1"),
            ("({a: [1, 2, 3]}::dynamic).a[-1]", "3"),
            ("({a: [1, 2, 3]}::dynamic).a[5]", "null"),
            ("({a: [1, 2, 3]}::dynamic).a[1:]", "[2,3]"),
            ("({a: 1}::dynamic).a[0]", "null"),
            ("({a: 1}::dynamic).a[0:]", "null"),
            ("({a: \"x\"}::dynamic).b[0]", "null"),
            ("([1, 2]::list(int)::dynamic)[1]", "2"),
            ("({a: [[1, 2], [3]]}::dynamic).a[1][0]", "3"),
            ("({a: [1, 2, 3]}::dynamic).a[it::int > 1]", "[2,3]"),
        ],
    );
}

#[test]
fn a_typed_value_keeps_what_its_type_says_as_dynamic() {
    check(
        &[],
        &[
            ("created::dynamic", r#""2026-03-05T10:20:30Z""#),
            ("{t: created}::dynamic.t", r#""2026-03-05T10:20:30Z""#),
            ("created::dynamic::timestamp", r#""2026-03-05T10:20:30Z""#),
        ],
    );
    check_with(
        unsigned,
        &[
            ("single_precision::dynamic", "0.1"),
            ("kind(two::dynamic)", r#""int""#),
        ],
    );
}

#[test]
fn equal_dynamic_values_group_as_one() {
    let mixed = "[1::dynamic, 1.0::dynamic, \"1\"::dynamic, 2.5::dynamic]";
    check(
        &[],
        &[
            (&format!("distinct({mixed})"), r#"[1,"1",2.5]"#),
            (&format!("count(union({mixed}, [1.0::dynamic]))"), "3"),
            (
                "count(distinct([{a: 1}::dynamic, {a: 1, b: (xs[9])}::dynamic]))",
                "1",
            ),
            (&format!("count(group({mixed}.{{d: it}}, by: {{d}}))"), "3"),
            (
                &format!("count(recurse({mixed}, x => x, max_depth: 1))"),
                "3",
            ),
            ("kind(1.0::dynamic)", r#""int""#),
            ("kind(1.5::dynamic)", r#""float""#),
            ("1.0::dynamic::int", "1"),
        ],
    );
}
