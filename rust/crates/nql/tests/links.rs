//! A link means `target[field = key]`, whatever the two types and however its
//! reader is asked; and what a lookup and a failing reader give.

mod support;

use nql::exec::format_result_json;
use nql::package::prelude::*;
use nql::package::{optional, primitive, Key};
use nql::session::{ErrorKind, Session};
use nql::types::domain::{Domain, Storage};
use nql::types::element::{FieldDef, StructType};
use support::{Log, Mode, Rows, MODES};

use Value::{Int, Null};

fn ty(name: &str) -> NqlType {
    primitive(&named(name))
}

fn named(name: &str) -> PrimitiveType {
    match name {
        "local" => {
            let domain = Domain::Timestamp {
                zoned: false,
                digits: 6,
            };
            PrimitiveType::of_package("postgres", "timestamp", domain, Storage::Instant)
        }
        "float4" => {
            let domain = Domain::Float { bits: 32 };
            PrimitiveType::of_package("postgres", "float4", domain, Storage::Float { bytes: 4 })
        }
        name => PrimitiveType::new(name),
    }
}

fn text(text: &str) -> Value {
    Value::Text(text.into())
}

fn row(values: Vec<Value>) -> Value {
    Value::Struct(values)
}

fn run(session: &Session, query: &str) -> String {
    let prepared = session
        .prepare(query)
        .unwrap_or_else(|error| panic!("{query}: {}", error.message));
    match prepared.run() {
        Ok(value) => {
            let text = format_result_json(&value, prepared.ty());
            text.lines().map(str::trim_start).collect()
        }
        Err(error) => format!("error: {}", error.message),
    }
}

/// `a` has a key `k` of type `own` per row, and `b` rows with a `k` of type
/// `to`, read by a reader of `mode`.
fn keys(own: (&str, &[Value]), to: (&str, &[Value]), mode: Mode) -> Session {
    let a = record("a_row", vec![field("k", optional(ty(own.0)))]);
    let b = record(
        "b_row",
        vec![field("id", ty("int")), field("k", optional(ty(to.0)))],
    );
    let own_rows = own.1.iter().map(|k| row(vec![k.clone()])).collect();
    let to_rows: Vec<Value> = (to.1.iter().enumerate())
        .map(|(i, k)| row(vec![Int(i as i64), k.clone()]))
        .collect();
    let mut session = Session::new();
    let a_ty = list(a.ty());
    session.bind("a", Source::value(a_ty, Value::List(own_rows)));
    let b_ty = list(b.ty());
    let reader = Rows::new("b", &b_ty, to_rows, mode, &Log::default());
    session.bind("b", Source::new(b_ty, reader));
    session
}

fn related(own: (&str, &[Value]), to: (&str, &[Value]), mode: Mode) -> (Session, bool) {
    let mut session = keys(own, to, mode);
    let related = session.relate("a", "l", "b", &[("k", "k")]).is_ok();
    (session, related)
}

#[test]
fn a_link_finds_what_the_filter_finds_whatever_the_types() {
    let decimal = |text: &str| Value::Decimal(text.parse().unwrap());
    let float = Value::Float;
    let ints = [Int(0), Int(1), Int(2), Null];
    let floats = [
        float(1.0),
        float(2.5),
        float(f64::NAN),
        float(-0.0),
        float(0.1),
        Null,
    ];
    let decimals = [decimal("1"), decimal("2.50"), decimal("0.1"), Null];
    let reals = [float(1.0), float(2.5), float(f64::from(0.1_f32)), Null];
    let dates = [Value::Date(0), Value::Date(1), Null];
    let at = |secs| Value::Timestamp(nql::types::time::Timestamp { secs, nanos: 0 });
    let times = [at(0), at(86_400), at(86_401), Null];
    let columns: [(&str, &[Value]); 8] = [
        ("int", &ints),
        ("float", &floats),
        ("decimal", &decimals),
        ("float4", &reals),
        ("date", &dates),
        ("timestamp", &times),
        ("local", &times),
        ("text", &[]),
    ];
    let mut compared = 0;
    for own in columns {
        for to in columns {
            if own.0 == "text" || to.0 == "text" {
                continue;
            }
            let time = |name| matches!(name, "date" | "timestamp" | "local");
            if time(own.0) != time(to.0) {
                continue;
            }
            for mode in MODES {
                let (session, related) = related(own, to, mode);
                // What `=` does not take is no link.
                if !related {
                    let filter = "a.(x => b[k = x.k].id)";
                    assert!(session.prepare(filter).is_err(), "{} to {}", own.0, to.0);
                    continue;
                }
                let link = run(&session, "a.(l.id)");
                let filter = run(&session, "a.(x => b[k = x.k].id)");
                assert_eq!(link, filter, "{} to {}, {mode:?}", own.0, to.0);
                compared += 1;
            }
        }
    }
    // 4 kinds of number each way, and each kind of time with itself.
    assert_eq!(compared, (4 * 4 + 3) * 3);
}

#[test]
fn keys_of_no_common_type_are_no_link() {
    let (mut session, _) = related(("int", &[]), ("int", &[]), Mode::Honest);
    let other = record("c_row", vec![field("name", ty("text"))]);
    let c_ty = list(other.ty());
    session.bind("c", Source::value(c_ty, Value::List(Vec::new())));
    let error = session.relate("a", "m", "c", &[("k", "name")]).unwrap_err();
    assert_eq!(
        error.message,
        "no common type for a.k (int?) and c.name (text)"
    );
}

#[test]
fn a_link_of_a_source_without_links_leads_on() {
    // A record as a file source has it, with no links of its own.
    let fields = vec![
        FieldDef {
            name: "id".to_string(),
            ty: ty("int"),
        },
        FieldDef {
            name: "boss".to_string(),
            ty: optional(ty("int")),
        },
    ];
    let emp = NqlType::new(Kind::Struct(StructType::new(fields)), false);
    let rows = vec![
        row(vec![Int(1), Null]),
        row(vec![Int(2), Int(1)]),
        row(vec![Int(3), Int(2)]),
    ];
    let mut session = Session::new();
    let emp_ty = list(emp);
    session.bind("emp", Source::value(emp_ty, Value::List(rows)));
    session
        .relate_one("emp", "manager", "emp", &[("boss", "id")])
        .unwrap();
    assert_eq!(run(&session, "emp.(manager.manager.id)"), "[null,null,1]");
}

#[test]
fn a_null_list_stays_null_where_the_reads_stop_early() {
    let order = record("order_row", vec![field("id", ty("int"))]);
    let customer = record("customer_row", vec![field("id", ty("int"))]);
    let mut session = Session::new();
    let c_ty = list(customer.ty());
    let rows = vec![row(vec![Int(1)])];
    session.bind("customers", Source::value(c_ty, Value::List(rows)));
    let o_ty = list(order.ty());
    let reader = Rows::new("o", &o_ty, vec![], Mode::Honest, &Log::default());
    session.bind("orders", Source::new(o_ty, reader));
    session
        .relate("customers", "orders", "orders", &[("id", "id")])
        .unwrap();
    assert_eq!(run(&session, "customers[99].orders"), "null");
}

#[test]
fn a_false_condition_outdoes_an_error_in_another() {
    let a = record("a_row", vec![field("v", ty("text"))]);
    let c = record("c_row", vec![field("id", ty("int"))]);
    let mut session = Session::new();
    let a_ty = list(a.ty());
    let rows = vec![row(vec![text("zz")]), row(vec![text("7")])];
    session.bind("a", Source::value(a_ty, Value::List(rows)));
    let c_ty = list(c.ty());
    session.bind(
        "c",
        Source::value(c_ty, Value::List(vec![row(vec![Int(1)])])),
    );
    // No element has id 7, so the failing cast never matters.
    let query = "a.(x => c[id = 7 and id = x.v::int].id)";
    assert_eq!(run(&session, query), "[[],[]]");
    // With one that does, it does.
    let query = "a.(x => c[id = 1 and id = x.v::int].id)";
    assert!(run(&session, query).starts_with("error:"));
}

struct Broken;

impl Reader for Broken {
    fn read(&self, _keys: &[Key], _request: &Request, _run: &Run) -> Result<Batches> {
        Err(PackageError::new("the disk is gone"))
    }

    fn describe(&self, _request: &Request) -> String {
        "broken".to_string()
    }
}

#[test]
fn a_reader_that_fails_is_its_packages_error() {
    let c = record("c_row", vec![field("id", ty("int"))]);
    let mut session = Session::new();
    session.bind("c", Source::new(list(c.ty()), Broken));
    for query in ["c", "c[:1]", "count(c)", "sum(c.id)"] {
        let error = session.prepare(query).unwrap().run().unwrap_err();
        assert_eq!(error.kind, ErrorKind::Package, "{query}");
        assert_eq!(error.message, "the disk is gone");
    }
}

#[test]
fn filters_and_aggregates_of_nulls_give_the_same_whoever_does_them() {
    let item = record(
        "item_row",
        vec![
            field("kind", ty("int")),
            field("n", optional(ty("int"))),
            field("x", optional(ty("float"))),
            field("b", optional(ty("bool"))),
        ],
    );
    let item_ty = list(item.ty());
    let float = Value::Float;
    let bool = Value::Bool;
    let rows = vec![
        row(vec![Int(1), Int(3), float(1.5), bool(true)]),
        row(vec![Int(1), Null, Null, Null]),
        row(vec![Int(1), Int(1), float(2.5), bool(false)]),
        row(vec![Int(2), Null, Null, Null]),
    ];
    let queries = [
        "items[n = 1 or kind = 2].kind",
        "items[not(n > 1 and x > 0.0)].kind",
        "items[n > 0 and x > 2.0].n",
        "items[n > 0 and (b or kind = 2)].kind",
        "sum(items.n)",
        "sum(items.x)",
        "min(items.n)",
        "max(items.x)",
        "avg(items.n)",
        "any(items.b)",
        "all(items.b)",
        "sum(items[kind = 2].n)",
        "sum(items[kind = 2].x)",
        "min(items[kind = 2].n)",
        "avg(items[kind = 2].n)",
        "any(items[kind = 2].b)",
        "all(items[kind = 2].b)",
        "count(items.n)",
    ];
    for query in queries {
        let mut results = Vec::new();
        for mode in MODES {
            let log = Log::default();
            let mut session = Session::new();
            let reader = Rows::new("i", &item_ty, rows.clone(), mode, &log);
            session.bind("items", Source::new(item_ty.clone(), reader));
            results.push(run(&session, query));
            // A reader that does what it is asked is asked all of it.
            if mode == Mode::Honest && query != "count(items.n)" {
                let asked = log.reads();
                let (_, _, request) = &asked[0];
                let pushed = !request.filter.is_empty() || request.aggregate.is_some();
                assert!(pushed, "{query}: {request:?}");
            }
        }
        assert_eq!(results[0], results[1], "{query}");
        assert_eq!(results[1], results[2], "{query}");
    }
}

#[test]
fn a_sort_by_one_value_is_read_in_order_and_only_what_it_uses() {
    let item = record(
        "item_row",
        vec![
            field("id", ty("int")),
            field("n", ty("int")),
            field("other", ty("int")),
        ],
    );
    let item_ty = list(item.ty());
    let rows: Vec<Value> = (0..5)
        .map(|i| row(vec![Int(i), Int((i * 3) % 5), Int(0)]))
        .collect();
    for (query, ordered, fields) in [
        ("sort(items, by: n)[:3].id", true, vec!["id"]),
        ("sort(items, by: desc(n)).id", true, vec!["id"]),
        ("sort(items, by: n * 2)[:3].id", false, vec!["id", "n"]),
    ] {
        let mut results = Vec::new();
        for mode in [Mode::Honest, Mode::Nothing] {
            let log = Log::default();
            let mut session = Session::new();
            let reader = Rows::new("i", &item_ty, rows.clone(), mode, &log);
            session.bind("items", Source::new(item_ty.clone(), reader));
            results.push(run(&session, query));
            if mode == Mode::Honest {
                let (_, _, request) = log.reads()[0].clone();
                assert_eq!(!request.order.is_empty(), ordered, "{query}");
                let read = request.fields.unwrap_or_default();
                assert_eq!(read, fields, "{query}");
            }
        }
        assert_eq!(results[0], results[1], "{query}");
    }
}
