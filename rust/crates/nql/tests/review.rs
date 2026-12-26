//! Bugs a review of the language found, each with its siblings.

mod common;

use common::catalog;

use nql::exec::describe_result_checked;
use nql::plan::builder::Builder;
use nql::plan::format::{format_lqp, TypeFormatter};
use nql::stdlib::function_catalog;
use nql::stdlib::types::type_catalog;
use nql::syntax::parser::parse;

/// The result of `query` on the library's catalog with the named `queries`, on
/// one line, or the message of its error.
fn run(queries: &[(&str, &str)], query: &str) -> String {
    let mut catalog = catalog();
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
    let wrong: Vec<String> = cases
        .iter()
        .filter_map(|(query, expected)| {
            let got = std::panic::catch_unwind(|| run(queries, query))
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
