//! Queries over sessions, into Rust values.

use nql::package::prelude::*;
use nql_rust::{
    query, query_one, rows, rows_owned, session, value, Error, ErrorKind, Nql, Param, Query,
    Session, SessionExt,
};

#[derive(Nql, Debug, PartialEq)]
struct Charge {
    customer: String,
    total: u64,
}

fn numeric() -> PrimitiveType {
    PrimitiveType::of_package(
        "postgres",
        "numeric",
        Domain::Decimal {
            precision: None,
            scale: None,
        },
        Storage::Decimal { bytes: 16 },
    )
}

/// `shop`: orders whose totals are a Postgres `numeric`.
fn shop(totals: &[(&str, &str)]) -> Session {
    let ty = list(NqlType::structure(
        vec![
            field("customer", String::nql_type()),
            field("total", primitive(&numeric())),
        ],
        false,
    ));
    let rows = totals.iter().map(|(customer, total)| {
        Value::Struct(vec![
            Value::Text((*customer).into()),
            Value::Decimal(total.parse().unwrap()),
        ])
    });
    let mut nql = session();
    nql.bind("orders", Source::value(ty, Value::List(rows.collect())));
    nql
}

fn refused<T: Nql + std::fmt::Debug>(nql: &Session, text: &str) -> Error {
    nql.query::<T>(text).expect_err("refused")
}

#[test]
fn a_numeric_is_a_u64_only_when_the_query_says_so() {
    let nql = shop(&[("ann", "70"), ("bo", "5.00"), ("ann", "40")]);
    let error = refused::<Charge>(&nql, "orders.{customer, total}");
    assert_eq!(error.kind(), ErrorKind::Annotation);
    assert_eq!(
        error.to_string(),
        "field 'total': postgres.numeric does not fit u64; write total::(rust.u64)\n\n\
         1 | orders.{customer, total}\n  |                   ^^^^^"
    );
    // `{:?}`, which a `main` that returns the error prints, says the same.
    assert_eq!(format!("{error:?}"), error.to_string());

    let charges: Vec<Charge> = nql.query("orders.{customer, total::(rust.u64)}").unwrap();
    assert_eq!(charges.iter().map(|c| c.total).sum::<u64>(), 115);

    // The sum of a numeric is one, and is underlined where it is written.
    let grouped = "group(orders, by: {customer}).{customer, total: sum(value.total)}";
    let error = refused::<Charge>(&nql, grouped);
    assert!(
        error
            .to_string()
            .ends_with("  |                                                 ^^^^^^^^^^^^^^^^"),
        "{error}"
    );
    let spent: Vec<Charge> = nql
        .query("group(orders, by: {customer}).{customer, total: sum(value.total)::(rust.u64)}")
        .unwrap();
    assert_eq!(spent[0].total, 110);
}

#[test]
fn a_value_that_does_not_fit_fails_the_run() {
    let nql = shop(&[("ann", "-1")]);
    let error = refused::<Charge>(&nql, "orders.{customer, total::(rust.u64)}");
    assert_eq!(error.kind(), ErrorKind::Execution);
    // The executor's message, the row and the place.
    let report = error.to_string();
    assert!(
        report.starts_with("cannot cast -1 to rust.u64\nin row [0]\n"),
        "{report}"
    );
    assert!(report.ends_with("^^^^^^^^^^^^^^^^^"), "{report}");
}

#[test]
fn types_are_checked_before_any_row_is_read() {
    struct Unread;
    impl Reader for Unread {
        fn read(&self, _: &[Key], _: &Request, _: &Run) -> Result<Batches> {
            panic!("read");
        }
        fn describe(&self, _: &Request) -> String {
            "unread".into()
        }
    }
    let mut nql = session();
    nql.bind("totals", Source::new(list(primitive(&numeric())), Unread));
    let error = refused::<u64>(&nql, "totals");
    assert!(error
        .message()
        .starts_with("the result: postgres.numeric does not fit u64"));
    let error = nql.query_one::<i64>("totals").unwrap_err();
    assert_eq!(
        error.message(),
        "the result: list(postgres.numeric) is not i64"
    );
}

#[test]
fn a_query_is_typed_once_and_run_often() {
    let limit = Param::new(&10.0);
    let names = Param::new(&vec![String::from("ann")]);
    let mut nql = session();
    nql.bind("orders", rows_owned(vec![5.0, 20.0, 40.0]));
    nql.bind("limit", &limit);
    nql.bind("names", &names);
    let over: Query<Vec<f64>> = nql.prepare_as("orders[it > limit]").unwrap();
    assert_eq!(over.run().unwrap(), [20.0, 40.0]);
    limit.set(&30.0);
    assert_eq!(over.run().unwrap(), [40.0]);
    limit.set(&100.0);
    assert_eq!(over.run().unwrap(), Vec::<f64>::new());

    let count = Query::<i64>::new(&nql, "count(names)").unwrap();
    assert_eq!(count.run().unwrap(), 1);
    names.set(&vec![]);
    assert_eq!(count.run().unwrap(), 0);
}

#[test]
fn one_value_and_its_refusals() {
    let mut nql = session();
    nql.bind("xs", rows(&[3u64, 4]));
    nql.bind("factor", value(&10u64));
    assert_eq!(query::<u64>(&nql, "xs.(it * factor)").unwrap(), [30, 40]);
    assert_eq!(query_one::<u64>(&nql, "sum(xs)").unwrap(), 7);
    assert_eq!(query_one::<Vec<u64>>(&nql, "xs").unwrap(), [3, 4]);
    assert_eq!(query_one::<Option<u64>>(&nql, "max(xs)").unwrap(), Some(4));
    let error = query_one::<u64>(&nql, "max(xs)").unwrap_err();
    assert!(error.message().contains("may be null"), "{error}");
    let error = query::<u64>(&nql, "count(xs)").unwrap_err();
    assert_eq!(error.message(), "the result: int is not a list");
    let error = query::<u64>(&nql, "xs +").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Parse);
    assert!(error.to_string().contains("1 | xs +"), "{error}");
}

#[derive(Nql)]
struct Commit {
    sha: String,
    parent: Option<String>,
}

#[derive(Nql, Debug, PartialEq)]
struct Ancestry {
    sha: String,
    up: Vec<String>,
    up_two: Vec<String>,
}

#[test]
fn rows_link_to_themselves() {
    let commit = |sha: &str, parent: Option<&str>| Commit {
        sha: sha.into(),
        parent: parent.map(String::from),
    };
    let commits = rows(&[
        commit("a", None),
        commit("b", Some("a")),
        commit("c", Some("b")),
    ]);
    commits.relate_many("parents", &commits, &[("parent", "sha")]);
    let mut nql = session();
    nql.bind("commits", commits);
    let found: Vec<Ancestry> = nql
        // A field named `parents` would hide the link from the next one.
        .query("commits.{sha, up: parents.sha, up_two: flatten(parents.parents).sha}")
        .unwrap();
    assert_eq!(found[2].up, ["b"]);
    assert_eq!(found[2].up_two, ["a"]);
    assert_eq!(found[0].up, [""; 0]);
}

#[derive(Nql, Debug, PartialEq)]
struct Counted {
    name: String,
    n: usize,
}

#[derive(Nql)]
struct Basket {
    name: String,
    items: Vec<usize>,
    offset: isize,
}

fn baskets() -> Session {
    let basket = |name: &str, items: &[usize]| Basket {
        name: name.into(),
        items: items.to_vec(),
        offset: -1,
    };
    let mut nql = session();
    nql.bind("baskets", rows(&[basket("a", &[1, 2]), basket("b", &[])]));
    nql
}

/// The text after `write` in a refusal stands where the refused expression was.
fn written(error: &Error) -> &str {
    let message = error.message();
    let at = message
        .find("; write ")
        .unwrap_or_else(|| panic!("{message}"));
    &message[at + "; write ".len()..]
}

#[test]
fn a_count_says_exactly_what_to_write() {
    let nql = baskets();
    // (query, the refused expression in it, what to write in its place)
    for (query, refused_part, instead) in [
        (
            "baskets.{name, n: count(items)}",
            "count(items)",
            "count(items)::(rust.u64)",
        ),
        (
            "baskets.{name, n: count(items) + 1}",
            "count(items) + 1",
            "(count(items) + 1)::(rust.u64)",
        ),
        (
            "baskets.{name, n: sum(items.(1))}",
            "sum(items.(1))",
            "sum(items.(1))::(rust.u64)",
        ),
    ] {
        let error = refused::<Counted>(&nql, query);
        assert_eq!(written(&error), instead, "{error}");
        let fixed = query.replace(refused_part, instead);
        assert_eq!(nql.query::<Counted>(&fixed).unwrap().len(), 2, "{fixed}");
    }
    // The whole query is the expression.
    let error = nql.query_one::<u64>("count(baskets)").unwrap_err();
    assert_eq!(
        error.message(),
        "the result: int does not fit u64; write count(baskets)::(rust.u64)"
    );
    let fixed = written(&error);
    assert_eq!(nql.query_one::<u64>(fixed).unwrap(), 2);
    // Each element of a list is cast, not the list.
    for query in ["baskets.(count(items))", "baskets.{n: count(items)}.n"] {
        let error = nql.query::<usize>(query).unwrap_err();
        let fixed = written(&error);
        assert!(fixed.ends_with(".(it::(rust.u64))"), "{error}");
        assert_eq!(nql.query::<usize>(fixed).unwrap(), [2, 0], "{fixed}");
    }
    // And an optional one needs `!`.
    let error = nql
        .query_one::<usize>("max(baskets.(count(items)))")
        .unwrap_err();
    assert_eq!(written(&error), "max(baskets.(count(items)))!::(rust.u64)");
    assert_eq!(nql.query_one::<usize>(written(&error)).unwrap(), 2);
}

#[test]
fn usize_and_isize() {
    let nql = baskets();
    assert_eq!(
        nql.query::<usize>("flatten(baskets.items)").unwrap(),
        [1, 2]
    );
    assert_eq!(nql.query::<isize>("baskets.offset").unwrap(), [-1, -1]);
    assert_eq!(
        nql.query_one::<usize>("sum(flatten(baskets.items))")
            .unwrap(),
        3
    );
}
