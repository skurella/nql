mod common;

use common::{catalog, check, run};

use nql::plan::builder::Builder;
use nql::plan::format::{format_lqp, TypeFormatter};
use nql::stdlib::function_catalog;
use nql::stdlib::types::type_catalog;
use nql::syntax::parser::parse;
use nql::tooling::plan_graph::plan_graph;

#[test]
fn text_functions() {
    check(&[
        (r#"lower("ÀdA")"#, r#""\u00e0da""#),
        ("upper(customers.name)", r#"["ADA","BOB","CY"]"#),
        (r#"trim("  a b  ")"#, r#""a b""#),
        (r#"length("héllo")"#, "5"),
        (
            r#"customers.(starts_with(orders.code, "A"))"#,
            "[[true,false,true],[],[false]]",
        ),
        (
            r#"replace(customers.orders.code, "-", "")"#,
            r#"[["A1","B22","A333"],[],["C"]]"#,
        ),
        (
            r#"customers.(split(orders.code, "-"))"#,
            r#"[[["A","1"],["B","22"],["A","333"]],[],[["C"]]]"#,
        ),
        (r#"split("a,,c", ",")"#, r#"["a","","c"]"#),
        (r#"split("a-b", "-")[1]"#, r#""b""#),
        (
            r#"split("abc", "")"#,
            "execution error: split: the separator is empty",
        ),
        (
            r#"customers.(join(orders.code, "/"))"#,
            r#"["A-1/B-22/A-333","","C"]"#,
        ),
        (r#"slice("Lovelace", -4)"#, r#""lace""#),
        (r#"slice("héllo", 1, -1)"#, r#""\u00e9ll""#),
        (r#"slice("ab", 5)"#, r#""""#),
        (r#"matches(customers.name, "^[A-Z]")"#, "[true,false,true]"),
        (r#"extract("key=val", "=(.*)")"#, r#""val""#),
        (r#"extract(customers.name, "[0-9]")"#, "[null,null,null]"),
        (
            r#"matches("x", "(")"#,
            "annotation error: function 'matches': invalid regex: unclosed group",
        ),
        (
            r#"customers.(concat(name, ":", orders.code))"#,
            r#"[["Ada:A-1","Ada:B-22","Ada:A-333"],[],["Cy:C"]]"#,
        ),
        (
            r#"concat("a")"#,
            "annotation error: function 'concat' takes 2 to 16 arguments, got 1",
        ),
        (
            "upper(marks)",
            "annotation error: function 'upper' not supported for this type",
        ),
    ]);
}

#[test]
fn float_sums_are_exact() {
    check(&[
        ("sum([1e16, 1.0, -1e16])", "1.0"),
        ("avg([1e16, 1.0, -1e16])", "0.3333333333333333"),
        ("sum([0.1, 0.2, 0.3])", "0.6"),
        ("sum([1e16, 1.0, -1e16].(it))", "1.0"),
        ("[[1e16, 1.0, -1e16], [0.5]].(sum(it))", "[1.0,0.5]"),
    ]);
}

#[test]
fn number_functions() {
    check(&[
        ("abs(xs - 2)", "[1,1,0,1]"),
        ("floor(-2.5)", "-3.0"),
        ("ceil(-2.5)", "-2.0"),
        ("round(-2.5)", "-3.0"),
        ("round(2.675, 2)", "2.68"),
        ("round(1234, -2)", "1200"),
        ("round(floats, 1)", "[NaN,2.5,-2.5,Infinity]"),
        ("round(marks)", "[null,8,2,null]"),
    ]);
}

#[test]
fn windows_and_periods() {
    check(&[
        (
            r#"truncate(created, "15 minutes")"#,
            r#""2026-03-05T10:15:00Z""#,
        ),
        (
            r#"truncate(created, "2 weeks")"#,
            r#""2026-02-23T00:00:00Z""#,
        ),
        (r#"truncate(date(created), "3 months")"#, r#""2026-01-01""#),
        (
            r#"truncate(created, "0 hours")"#,
            "annotation error: function 'truncate': \"0 hours\" is no length of time: the \
             number must be at least 1",
        ),
        (r#"add(created, "30 minutes")"#, r#""2026-03-05T10:50:30Z""#),
        (r#"add(created, "-1 day")"#, r#""2026-03-04T10:20:30Z""#),
        (
            r#"add(created, "1 month")"#,
            "annotation error: function 'add': \"1 month\" has no fixed length: one of \
             seconds, minutes, hours, days or weeks",
        ),
        (
            r#"windows(created, "1 hour", "15 minutes")"#,
            r#"["2026-03-05T09:30:00Z","2026-03-05T09:45:00Z","2026-03-05T10:00:00Z","2026-03-05T10:15:00Z"]"#,
        ),
        (
            r#"windows(created, "5 minutes", "5 minutes")"#,
            r#"["2026-03-05T10:20:00Z"]"#,
        ),
        // Windows shorter than their step leave gaps.
        (r#"windows(created, "1 second", "1 hour")"#, "[]"),
        (
            r#"windows(date(created), "2 days", "1 day")"#,
            r#"["2026-03-04","2026-03-05"]"#,
        ),
        (
            r#"windows(date(created), "1 day", "1 hour")"#,
            "execution error: the windows of a date start on whole days",
        ),
        (
            r#"windows(created, "1 month", "1 day")"#,
            "annotation error: function 'windows': windows of months start every so many months",
        ),
        (
            r#"windows(created, "1 parsec", "1 day")"#,
            "annotation error: function 'windows': unknown unit \"1 parsec\": one of year, \
             quarter, month, week, day, hour, minute, second, alone or after a number, as \
             \"5 minutes\"",
        ),
        (
            r#"windows(created, "1 year", "1 second")"#,
            "annotation error: function 'windows': windows of months start every so many months",
        ),
        (
            r#"windows(created, "3 hours", "1 second")"#,
            "execution error: more than 10000 windows hold a time",
        ),
        (
            r#"customers.(orders.(count(windows(created, "2 months", "1 month"))))"#,
            "[[2,2,2],[],[2]]",
        ),
    ]);
}

#[test]
fn time_functions() {
    check(&[
        ("date(created)", r#""2026-03-05""#),
        (
            "[year(created), quarter(created), month(created), day(created)]",
            "[2026,1,3,5]",
        ),
        (
            "[hour(created), minute(created), second(created), weekday(created)]",
            "[10,20,30,4]",
        ),
        ("epoch(created)", "1772706030"),
        (r#"truncate(created, "week")"#, r#""2026-03-02T00:00:00Z""#),
        (r#"truncate(date(created), "year")"#, r#""2026-01-01""#),
        ("add_days(date(created), -1)", r#""2026-03-04""#),
        ("add_seconds(created, 90)", r#""2026-03-05T10:22:00Z""#),
        ("seconds_between(shipped, created)", "-172800"),
        (
            "customers.(year(orders.created))",
            "[[2026,2025,2026],[],[2024]]",
        ),
        (
            r#"truncate(created, "fortnight")"#,
            "annotation error: function 'truncate': unknown unit \"fortnight\": one of year, \
             quarter, month, week, day, hour, minute, second, alone or after a number, as \
             \"5 minutes\"",
        ),
        (
            "add_seconds(date(created), 90)",
            "annotation error: function 'add_seconds' takes no date and int",
        ),
        (
            "add_days(created, 1000000000000)",
            "execution error: the date is out of range",
        ),
    ]);
}

/// Every example a function is listed with runs, and its plan can be shown.
#[test]
fn examples_run() {
    let functions = function_catalog();
    let mut documented = 0;
    for function in functions.functions.values() {
        let Some(doc) = function.doc() else {
            continue;
        };
        documented += 1;
        let result = run(doc.example);
        assert!(!result.contains("error"), "{}: {result}", doc.example);

        let catalog = catalog();
        let types = type_catalog();
        let ast = parse(doc.example).unwrap();
        let built = Builder::new(&catalog, &functions, &types)
            .build(&ast)
            .unwrap();
        let mut formatter = TypeFormatter::new();
        format_lqp(&built.plan, built.root, &mut formatter);
        plan_graph(
            &built.plan,
            built.root,
            |node| built.source_span(node),
            &mut formatter,
        );
    }
    assert_eq!(documented, functions.functions.len());
}
