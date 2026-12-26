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
