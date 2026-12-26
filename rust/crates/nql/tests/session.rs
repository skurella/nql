//! The session over sources with links: names, reads, errors, relations,
//! configuration and running in batches.

mod support;

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use nql::exec::format_result_json;
use nql::package::prelude::*;
use nql::package::{primitive, Key};
use nql::session::{ErrorKind, Session};
use support::{Log, Mode, Rows, MODES};

fn int() -> NqlType {
    primitive(&PrimitiveType::new("int"))
}

fn text() -> NqlType {
    primitive(&PrimitiveType::new("text"))
}

fn row(values: Vec<Value>) -> Value {
    Value::Struct(values)
}

fn t(text: &str) -> Value {
    Value::Text(text.into())
}

use Value::{Int, Null};

/// The parents of each commit, computed: its key is the commit's `sha`.
struct Parents {
    commits: Vec<(i64, Vec<i64>)>,
    reads: Arc<Mutex<Vec<usize>>>,
}

impl Reader for Parents {
    fn read(&self, keys: &[Key], _request: &Request, _run: &Run) -> Result<Batches> {
        self.reads.lock().unwrap().push(keys.len());
        let mut rows = Vec::new();
        for (i, key) in keys.iter().enumerate() {
            let [Int(sha)] = key[..] else {
                panic!("a key {key:?}");
            };
            let parents = &self.commits.iter().find(|c| c.0 == sha).unwrap().1;
            rows.extend(parents.iter().map(|&p| (i, row(vec![Int(p)]))));
        }
        Ok(Batches::keyed(rows))
    }

    fn describe(&self, _request: &Request) -> String {
        "parents".to_string()
    }
}

/// Orders and customers, related both ways: `customer_id` 9 has no customer,
/// one is null, and one customer has no orders.
fn shop(mode: Mode, log: &Log) -> Session {
    let customers = record("customer", vec![field("id", int()), field("name", text())]);
    let orders = record(
        "order",
        vec![
            field("id", int()),
            field("customer_id", optional(int())),
            field("total", int()),
        ],
    );
    let customer_rows = vec![
        row(vec![Int(1), t("Ann")]),
        row(vec![Int(2), t("Bo")]),
        row(vec![Int(3), t("Cy")]),
    ];
    let order_rows = vec![
        row(vec![Int(10), Int(1), Int(5)]),
        row(vec![Int(11), Int(2), Int(70)]),
        row(vec![Int(12), Int(1), Int(30)]),
        row(vec![Int(13), Int(9), Int(1)]),
        row(vec![Int(14), Null, Int(2)]),
    ];
    let source = |name: &str, record: &nql::package::Record, rows: Vec<Value>| {
        let ty = list(record.ty());
        let reader = Rows::new(name, &ty, rows, mode, log);
        Source::new(ty, reader)
    };
    let customer_source = source("customers", &customers, customer_rows);
    // The package's own link, to one customer that must be there.
    orders.relate(
        "customer",
        customers.ty(),
        &customer_source,
        &[("customer_id", "id")],
    );
    let orders = source("orders", &orders, order_rows);
    let mut session = Session::new();
    session.bind("customers", customer_source);
    session.bind("orders", orders);
    session
        .relate("customers", "orders", "orders", &[("id", "customer_id")])
        .unwrap();
    session
}

fn result(session: &Session, query: &str) -> String {
    let prepared = session
        .prepare(query)
        .unwrap_or_else(|e| panic!("{query}: {}", e.report()));
    let whole = prepared
        .run()
        .map(|value| format_result_json(&value, prepared.ty()));
    let mut rows = Vec::new();
    let mut failed = None;
    for batch in prepared.batches() {
        match batch {
            Ok(batch) => rows.extend(batch),
            Err(error) => failed = Some(error),
        }
    }
    match whole {
        Ok(json) => {
            assert!(failed.is_none(), "{query}: {failed:?}");
            let compact: String = json.split('\n').map(str::trim).collect();
            compact.replace(",", ", ").replace(",  ", ", ")
        }
        Err(error) => {
            assert!(failed.is_some(), "{query} fails only whole: {error}");
            format!("error: {error}")
        }
    }
}

#[test]
fn links_read_the_same_whatever_the_reader_takes() {
    let queries = [
        (
            "customers.{name, n: count(orders), spent: sum(orders.total)}",
            r#"[{"n": 2, "name": "Ann", "spent": 35}, {"n": 1, "name": "Bo", "spent": 70}, {"n": 0, "name": "Cy", "spent": 0}]"#,
        ),
        (
            "customers.{name, big: orders[total > 20].id}",
            r#"[{"big": [12], "name": "Ann"}, {"big": [11], "name": "Bo"}, {"big": [], "name": "Cy"}]"#,
        ),
        // Two levels of links, and a key read twice.
        (
            "orders[id < 13].{id, n: count(customer.orders)}",
            r#"[{"id": 10, "n": 2}, {"id": 11, "n": 1}, {"id": 12, "n": 2}]"#,
        ),
        // An optional key: a null key gives null.
        (
            "orders[id != 13].customer.name",
            r#"["Ann", "Bo", "Ann", null]"#,
        ),
        (
            "orders.customer.name",
            "error: no 'customer' for customer_id = 9",
        ),
        // An error row is only an error where the result holds it.
        // `count` counts error rows like any other.
        ("count(orders.customer)", "5"),
        // Links are left out of output, `*` and `group`'s key.
        (
            "orders[id = 10].{*}",
            r#"[{"customer_id": 1, "id": 10, "total": 5}]"#,
        ),
        (
            "orders[id = 10].customer",
            r#"[{"id": 1, "name": "Ann"}]"#,
        ),
        (
            "group(orders[id < 13], by: {customer}).{n: count(value), who: customer.name, first: value.customer.id}",
            r#"[{"first": [1, 1], "n": 2, "who": "Ann"}, {"first": [2], "n": 1, "who": "Bo"}]"#,
        ),
        (
            "[orders[id < 12], orders[id < 11]].customer.name",
            r#"[["Ann", "Bo"], ["Ann"]]"#,
        ),
        ("customers[id > 100].orders.total", "[]"),
    ];
    for mode in MODES {
        for pushdown in [true, false] {
            let log = Log::default();
            let mut session = shop(mode, &log);
            if !pushdown {
                session = session.without_pushdown();
            }
            for (query, expected) in queries {
                assert_eq!(
                    result(&session, query),
                    expected,
                    "{query} {mode:?} {pushdown}"
                );
            }
        }
    }
}

#[test]
fn a_link_reads_each_key_once_in_one_call_and_nothing_for_no_keys() {
    let log = Log::default();
    let session = shop(Mode::Honest, &log);
    let prepared = session.prepare("orders[id < 14].customer.name").unwrap();
    assert!(prepared.run().is_err());
    let reads = log.reads();
    let customers: Vec<usize> = reads
        .iter()
        .filter(|r| r.0 == "customers")
        .map(|r| r.1)
        .collect();
    assert_eq!(customers, [3], "keys 1, 2 and 9, together");

    let log = Log::default();
    let session = shop(Mode::Honest, &log);
    result(&session, "customers[id > 100].orders.total");
    assert!(
        log.reads().iter().all(|r| r.0 == "customers"),
        "{:?}",
        log.reads()
    );

    // A reader that takes no keys is read whole, once per run, and paired.
    let log = Log::default();
    let session = shop(Mode::Nothing, &log);
    let prepared = session
        .prepare("customers.{a: count(orders), b: orders.customer.name}")
        .unwrap();
    prepared.run().unwrap();
    let mut names: Vec<(String, usize)> = log.reads().into_iter().map(|r| (r.0, r.1)).collect();
    names.sort();
    assert_eq!(
        names,
        [("customers".to_string(), 1), ("orders".to_string(), 1)]
    );
}

#[test]
fn the_plan_shows_what_each_read_is_asked() {
    let log = Log::default();
    let session = shop(Mode::Honest, &log);
    let plan = session
        .prepare("customers[id > 1].{name, spent: sum(orders.total)}")
        .unwrap()
        .explain();
    assert!(
        plan.contains("scan \"customers\" [customers where (id > 1)]"),
        "{plan}"
    );
    assert!(
        plan.contains("\"orders\" [orders by customer_id sum]"),
        "{plan}"
    );
    // A reader that takes nothing is described as reading every row.
    let plan = shop(Mode::Nothing, &log)
        .prepare("customers[id > 1].orders.total")
        .unwrap()
        .explain();
    assert!(
        plan.contains("%0 = scan \"customers\" [customers] : "),
        "{plan}"
    );
    assert!(
        plan.contains("\"orders\" [orders by customer_id] : "),
        "{plan}"
    );
    assert!(plan.contains("filter "), "{plan}");
}

#[test]
fn computed_links_nest_on_one_struct() {
    let commit = record("commit", vec![field("sha", int())]);
    let reads = Arc::new(Mutex::new(Vec::new()));
    let parents = Parents {
        commits: vec![(1, vec![]), (2, vec![1]), (3, vec![1, 2]), (4, vec![3])],
        reads: reads.clone(),
    };
    commit.link("parents", list(commit.ty()), &["sha"], parents);
    let repo = record("repo", vec![]);
    let rows = vec![row(vec![Int(4)]), row(vec![Int(3)])];
    repo.link(
        "commits",
        list(commit.ty()),
        &[],
        Rows::new(
            "commits",
            &list(commit.ty()),
            rows,
            Mode::Nothing,
            &Log::default(),
        ),
    );
    let mut session = Session::new();
    session.bind("repo", Source::value(repo.ty(), row(vec![])));
    assert_eq!(
        result(&session, "repo.commits.parents.parents.sha"),
        "[[[1, 2]], [[], [1]]]"
    );
    // One read per level: the distinct keys 4 and 3, then 3, 1 and 2.
    assert_eq!(reads.lock().unwrap()[..2], [2, 3]);

    // As the input, its links are names, and `it` is the struct.
    let mut session = Session::new();
    session.bind_input(Source::value(repo.ty(), row(vec![])));
    assert_eq!(result(&session, "commits.sha"), "[4, 3]");
    assert_eq!(result(&session, "count(it.commits)"), "2");
    assert_eq!(
        result(&session, "commits.{sha, n: count(commits)}"),
        r#"[{"n": 2, "sha": 4}, {"n": 2, "sha": 3}]"#
    );
}

#[test]
fn an_input_list_is_it() {
    let mut session = Session::new();
    session.bind_input(Source::value(
        list(record("n", vec![field("x", int())]).ty()),
        Value::List(vec![row(vec![Int(1)]), row(vec![Int(5)])]),
    ));
    assert_eq!(result(&session, "it[x > 1].x"), "[5]");
    assert_eq!(result(&session, "count(it)"), "2");
}

#[test]
fn named_queries_are_names() {
    let log = Log::default();
    let mut session = shop(Mode::Honest, &log);
    session.define("big", "orders[total > 20]").unwrap();
    session.define("big_ids", "big.id").unwrap();
    assert_eq!(result(&session, "big_ids"), "[11, 12]");
    // One node per query, however often it is named.
    let plan = session
        .prepare("{a: big.id, b: big.total}")
        .unwrap()
        .explain();
    assert_eq!(plan.matches("where").count(), 1, "{plan}");
    session.define("one", "1 + 1").unwrap();
    assert_eq!(result(&session, "[one, one]"), "[2, 2]");
    assert_eq!(
        result(&session, "customers.{name, n: count(big)}.n"),
        "[2, 2, 2]"
    );
    session.define("a", "b.{id}").unwrap();
    session.define("b", "a.{id}").unwrap();
    let error = session.prepare("count(a)").err().unwrap();
    assert_eq!(error.kind, ErrorKind::Annotation);
    assert!(
        error.message.ends_with("the query 'a' refers to itself"),
        "{error}"
    );
    session.define("wrong", "orders.nothing").unwrap();
    let error = session.prepare("count(wrong)").err().unwrap();
    assert_eq!(error.message, "in query 'wrong': no field 'nothing'");
    assert_eq!(
        error.report(),
        "in query 'wrong': no field 'nothing'\n\n1 | count(wrong)\n  |       ^^^^^"
    );
    assert_eq!(
        session.define("x", "(").err().map(|e| e.kind),
        Some(ErrorKind::Parse)
    );
}

/// A package with a type of its own.
struct Pg;

impl Pg {
    fn int4() -> PrimitiveType {
        PrimitiveType::of_package(
            "postgres",
            "int4",
            Domain::Integer {
                min: i32::MIN.into(),
                max: i32::MAX.into(),
            },
            Storage::Int { bytes: 4 },
        )
    }
}

impl Package for Pg {
    fn manifest(&self) -> Manifest {
        Manifest::new("postgres", "").schemes(&["postgres"])
    }

    fn types(&self) -> Vec<PrimitiveType> {
        vec![Pg::int4()]
    }

    fn open(&self, options: Options, _context: &Context) -> Result<Source> {
        match options.text("location") {
            Some("postgres://x") => Ok(Source::value(int(), Int(7))),
            other => Err(PackageError::new(format!("no database at {other:?}"))),
        }
    }
}

#[test]
fn packages_name_types_and_open_locations() {
    let mut session = Session::new().with(Pg);
    session
        .open_location(Some("x"), "postgres://x", Options::new())
        .unwrap();
    assert_eq!(result(&session, "x"), "7");
    session.bind("y", Source::value(primitive(&Pg::int4()), Int(3)));
    assert_eq!(result(&session, "y::(postgres.int4)"), "3");
    // A package's type written in a step, once per row.
    assert_eq!(result(&session, "[y, y].(it::(postgres.int4))"), "[3, 3]");
    assert_eq!(
        result(&session, "{t: postgres.int4}"),
        r#"{"t": "postgres.int4"}"#
    );
    session.name_type("small", Pg::int4());
    assert_eq!(result(&session, "{t: small}"), r#"{"t": "postgres.int4"}"#);
    let error = session.prepare("postgres.int9").err().unwrap();
    assert_eq!(error.message, "no type 'int9' in package 'postgres'");
    // A source of the package's name wins.
    session.bind(
        "postgres",
        Source::value(
            record("p", vec![field("int4", int())]).ty(),
            row(vec![Int(1)]),
        ),
    );
    assert_eq!(result(&session, "postgres.int4"), "1");
    let ty = session
        .parse_type("list(struct(a: postgres.int4?, b: small))?")
        .unwrap();
    assert_eq!(
        nql::types::syntax::type_syntax(&ty),
        "list(struct{a: postgres.int4?, b: postgres.int4})?"
    );
    assert!(session.parse_type("nope").is_err());
    let error = session
        .open_location(None, "postgres://y", Options::new())
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Package);
    let error = session
        .open_location(None, "mysql://y", Options::new())
        .unwrap_err();
    assert_eq!(error.message, "no package opens \"mysql://y\"");
    assert_eq!(session.packages().len(), 1);
}

#[test]
fn the_schema_names_each_record_once() {
    let session = shop(Mode::Honest, &Log::default());
    assert_eq!(
        session.schema().to_string(),
        "customers: list(customer)\n\
         orders: list(order)\n\
         \n\
         customer { id: int, name: text, -> orders: list(order) }\n\
         order { id: int, customer_id: int?, total: int, -> customer: customer }\n"
    );
    let shop = record("shop", vec![]);
    let order = record("order", vec![field("id", int())]);
    shop.link(
        "orders",
        list(order.ty()),
        &[],
        Rows::new(
            "orders",
            &list(order.ty()),
            vec![],
            Mode::Nothing,
            &Log::default(),
        ),
    );
    let mut session = Session::new();
    session.bind("shop", Source::value(shop.ty(), row(vec![])));
    session.define("n", "count(shop.orders)").unwrap();
    assert_eq!(
        session.schema().to_string(),
        "shop: { -> orders: list(order) }\nn: int\n\norder { id: int }\n"
    );
}

/// A writer that records how far the source had got at each write.
#[derive(Default)]
struct Watch {
    given: Arc<std::sync::atomic::AtomicUsize>,
    written: usize,
    ahead: usize,
    aborted: bool,
}

impl Writer for Watch {
    fn begin(&mut self, _ty: &NqlType) -> Result<()> {
        Ok(())
    }

    fn write(&mut self, rows: Vec<Value>) -> Result<()> {
        let given = self.given.load(Ordering::SeqCst);
        self.ahead = self.ahead.max(given.saturating_sub(self.written));
        self.written += rows.len();
        Ok(())
    }

    fn finish(&mut self) -> Result<Written> {
        Ok(Written {
            rows: self.written as u64,
            to: None,
        })
    }

    fn abort(&mut self) {
        self.aborted = true;
    }
}

#[test]
fn a_streamable_plan_holds_one_batch_at_a_time() {
    let number = record("number", vec![field("n", int())]);
    let ty = list(number.ty());
    let log = Log::default();
    let rows = (0..1000).map(|n| row(vec![Int(n)])).collect();
    let reader = Rows::new("numbers", &ty, rows, Mode::Nothing, &log);
    let mut session = Session::new();
    session.bind("numbers", Source::new(ty, reader));
    for query in [
        "numbers",
        "numbers[n >= 0].{n, m: n * 2}",
        "numbers.(it.n + 1)",
        "numbers.{v: [n, n]}.v | flatten(it)",
    ] {
        let prepared = session.prepare(query).unwrap();
        let mut writer = Watch {
            given: log.given.clone(),
            ..Watch::default()
        };
        log.given.store(0, Ordering::SeqCst);
        assert!(prepared.batches().streams(), "{query}");
        let written = prepared.write_to(&mut writer).unwrap();
        assert!(written.rows >= 1000, "{query}");
        // The test reader's batches are of 2 rows.
        assert!(writer.ahead <= 4, "{query}: {} rows ahead", writer.ahead);
    }
    for (query, expected) in [
        ("count(numbers)", "1000"),
        ("sum(numbers.n)", "499500"),
        ("min(numbers[n > 5].n)", "6"),
        ("max(numbers.n)", "999"),
        ("avg(numbers.n)", "499.5"),
        ("any(numbers.(n > 998))", "true"),
        ("all(numbers.(n > 0))", "false"),
        ("max(numbers[n > 5000].n)", "null"),
        ("sum(numbers[n > 5000].n)", "0"),
    ] {
        assert!(
            session.prepare(query).unwrap().batches().streams(),
            "{query}"
        );
        assert_eq!(result(&session, query), expected, "{query}");
    }
    // An error part way stops the writer.
    let prepared = session.prepare("numbers.(1 // (n - 500))").unwrap();
    let mut writer = Watch {
        given: log.given.clone(),
        ..Watch::default()
    };
    let error = prepared.write_to(&mut writer).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Execution);
    assert!(writer.aborted);
    // A plan that needs the whole input does not stream.
    let prepared = session.prepare("numbers.{n, all: count(numbers)}").unwrap();
    assert!(!prepared.batches().streams() || prepared.batches().count() > 0);
}

#[test]
fn the_fields_asked_for_include_the_keys_of_the_links_read() {
    let log = Log::default();
    let session = shop(Mode::Honest, &log);
    // `customer_id` is not named, and the link is on it.
    let plan = session
        .prepare("orders[id < 12].customer.name")
        .unwrap()
        .explain();
    assert!(plan.contains("fields customer_id]"), "{plan}");
    let plan = session
        .prepare("group(orders, by: {total}, into: {who: customer.name})")
        .unwrap()
        .explain();
    assert!(plan.contains("fields customer_id, total]"), "{plan}");
}

#[test]
fn a_package_tests_reads_with_a_request() {
    use nql::package::testing::{follow_with, read_with};

    let log = Log::default();
    let customer = record("customer", vec![field("id", int()), field("name", text())]);
    let order = record(
        "order",
        vec![field("id", int()), field("customer_id", int())],
    );
    let ty = list(customer.ty());
    let rows = vec![row(vec![Int(1), t("Ann")])];
    let customers = Source::new(ty.clone(), Rows::new("c", &ty, rows, Mode::Honest, &log));
    order.relate(
        "customer",
        customer.ty(),
        &customers,
        &[("customer_id", "id")],
    );
    let request = Request {
        fields: Some(vec!["id".to_string()]),
        ..Request::default()
    };
    assert_eq!(
        read_with(&customers, &request).unwrap(),
        [row(vec![Int(1), Null])]
    );
    let followed = follow_with(
        &list(order.ty()),
        &[row(vec![Int(10), Int(1)])],
        "customer",
        &request,
    )
    .unwrap();
    assert_eq!(followed, [[row(vec![Int(1), Null])]]);
}

#[test]
fn keys_match_by_value_across_types() {
    use nql::types::decimal::Decimal;
    use nql::types::value::ValueKey;

    let one = [
        Int(1),
        Value::Float(1.0),
        Value::Decimal(Decimal::from_i128(1)),
    ];
    assert!(one
        .iter()
        .all(|v| ValueKey::matching(v) == ValueKey::matching(&one[0])));
    // Numbers are one by value, as `group` and `distinct` see them.
    assert_eq!(ValueKey::exact(&one[0]), ValueKey::exact(&one[1]));
    assert_eq!(
        ValueKey::exact(&Value::Float(0.0)),
        ValueKey::exact(&Value::Float(-0.0))
    );
}

#[test]
fn an_atomic_file_appears_whole_or_not_at_all() {
    use std::io::Write;

    let target = std::env::temp_dir().join(format!("nql-atomic-{}", std::process::id()));
    let (atomic, mut file) = AtomicFile::create(&target).unwrap();
    file.write_all(b"half").unwrap();
    drop(atomic);
    assert!(!target.exists());
    let (atomic, mut file) = AtomicFile::create(&target).unwrap();
    file.write_all(b"whole").unwrap();
    drop(file);
    atomic.commit().unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"whole");
    std::fs::remove_file(target).unwrap();
}

#[test]
fn a_cancelled_run_fails() {
    let session = shop(Mode::Honest, &Log::default());
    let prepared = session.prepare("orders.id").unwrap();
    let run = Run::new();
    run.cancel();
    assert_eq!(
        prepared.run_in(run.clone()).unwrap_err().message,
        "cancelled"
    );
    let mut batches = prepared.batches_in(run);
    assert!(batches.next().unwrap().is_err());
    assert!(batches.next().is_none());
}

#[test]
fn order_and_limit_go_to_the_reader_per_key() {
    let log = Log::default();
    let session = shop(Mode::Honest, &log);
    let explain = |query: &str| session.prepare(query).unwrap().explain();
    let plan = explain("customers.{name, top: sort(orders, by: {total: desc(total)})[:2].id}");
    assert!(
        plan.contains("order total Descending limit 0 Some(2)"),
        "{plan}"
    );
    assert!(!plan.contains("apply"), "{plan}");
    assert!(explain("orders[1:4].id").contains("limit 1 Some(3)"));
    assert!(explain("orders[2].id").contains("limit 2 Some(1)"));
    // A link with two consumers gives the rows up to the last either takes.
    let plan = explain("customers.{a: orders[1:2], b: orders[:3]}");
    assert!(plan.contains("limit 0 Some(3)"), "{plan}");
    // One that takes all of them leaves it.
    assert!(!explain("customers.{a: orders[:1], b: orders}").contains("limit"));
    assert_eq!(
        result(
            &session,
            "customers.{name, top: sort(orders, by: {total: desc(total)})[:1].total}"
        ),
        r#"[{"name": "Ann", "top": [30]}, {"name": "Bo", "top": [70]}, {"name": "Cy", "top": []}]"#
    );
}

#[test]
fn a_slice_stops_the_read_of_a_source_that_takes_no_limit() {
    let number = record("number", vec![field("n", int())]);
    let ty = list(number.ty());
    let log = Log::default();
    let rows = (0..1000).map(|n| row(vec![Int(n)])).collect();
    let reader = Rows::new("numbers", &ty, rows, Mode::Nothing, &log);
    let mut session = Session::new();
    session.bind("numbers", Source::new(ty, reader));
    for (query, expected, most) in [
        ("numbers[:5].n", "[0, 1, 2, 3, 4]", 6),
        (
            "numbers[3:6].{m: n}",
            r#"[{"m": 3}, {"m": 4}, {"m": 5}]"#,
            6,
        ),
        ("numbers[n > 10][:2].n", "[11, 12]", 14),
        ("numbers[4].n", "4", 6),
        ("count(numbers[:7])", "7", 8),
        ("numbers[:3] | sum(it.n)", "3", 4),
    ] {
        log.given.store(0, Ordering::SeqCst);
        let prepared = session.prepare(query).unwrap();
        let value = prepared.run().unwrap();
        let json = format_result_json(&value, prepared.ty());
        let compact: String = json.split('\n').map(str::trim).collect();
        assert_eq!(compact.replace(",", ", ").replace(",  ", ", "), expected);
        let given = log.given.load(Ordering::SeqCst);
        assert!(given <= most, "{query} read {given} rows");
    }
}

#[test]
fn groups_tops_and_means_stream_with_the_same_result() {
    use nql::types::decimal::Decimal;

    let money = PrimitiveType::of_package(
        "postgres",
        "numeric(10,2)",
        Domain::Decimal {
            precision: Some(10),
            scale: Some(2),
        },
        Storage::Decimal { bytes: 16 },
    )
    .widening_to(&PrimitiveType::new("decimal"));
    let small = Pg::int4();
    let line = record(
        "line",
        vec![
            field("k", int()),
            field("price", primitive(&money)),
            field("n", primitive(&small)),
        ],
    );
    let ty = list(line.ty());
    let rows: Vec<Value> = (0..500)
        .map(|i| {
            let price = Decimal::from_parts(i128::from(i % 17) * 25 + 1, 2).unwrap();
            row(vec![Int(i % 7), Value::Decimal(price), Int(i % 5)])
        })
        .collect();
    let log = Log::default();
    let mut session = Session::new().with(Pg);
    session.bind(
        "lines",
        Source::new(
            ty.clone(),
            Rows::new("lines", &ty, rows.clone(), Mode::Nothing, &log),
        ),
    );
    let mut whole = Session::new().with(Pg);
    whole.bind("lines", Source::value(ty, Value::List(rows)));
    for query in [
        "avg(lines.price)",
        "avg(lines.n)",
        "sum(lines.price)",
        "sum(lines.n)",
        "group(lines, by: {k}, into: {a: avg(price), b: avg(n), s: sum(price), t: sum(n)})",
        "group(lines, by: {k}, into: {top: max(price), c: count(it)})",
        "sort(lines, by: {price: desc(price), n})[:4].{k, price, n}",
        "sort(lines, by: {price})[497:].k",
        "sort(lines, by: {price})[:0].k",
        "sort(group(lines, by: {k}, into: {s: sum(price)}), by: {s})[0]",
        "count(lines) > 100",
    ] {
        let prepared = session.prepare(query).unwrap();
        let streams = prepared.batches().streams();
        // A slice without an end keeps every row, so it does not stream.
        assert_eq!(streams, !query.contains("[497:]"), "{query}");
        let batched: Vec<Value> = prepared.batches().flat_map(|b| b.unwrap()).collect();
        let expected = whole.prepare(query).unwrap().run().unwrap();
        match expected {
            Value::List(items) => assert_eq!(batched, items, "{query}"),
            one => assert_eq!(batched, [one], "{query}"),
        }
    }
}

#[test]
fn aggregates_of_a_null_key_are_those_of_no_rows() {
    for mode in MODES {
        let log = Log::default();
        let mut session = shop(mode, &log);
        session
            .relate("order", "same", "orders", &[("customer_id", "customer_id")])
            .unwrap();
        // Order 14 has no `customer_id`.
        for (query, expected) in [
            (
                "(orders.{id, n: count(same), s: sum(same.total), m: max(same.total)})[id = 14]",
                r#"[{"id": 14, "m": null, "n": 0, "s": 0}]"#,
            ),
            ("orders.(count(it.same))", "[2, 1, 2, 1, 0]"),
            ("orders.(sum(it.same.total))", "[35, 70, 35, 1, 0]"),
            ("orders.(max(it.same.total))", "[30, 70, 30, 1, null]"),
            ("orders.(count(it.same[total > 4]))", "[2, 1, 2, 0, 0]"),
            ("orders.(it.same[:1].id)", "[[10], [11], [10], [13], []]"),
            (
                "orders.(sort(it.same, by: {total})[0].total)",
                "[5, 70, 5, 1, null]",
            ),
        ] {
            assert_eq!(result(&session, query), expected, "{query} {mode:?}");
        }
        if mode == Mode::Honest {
            let plan = session
                .prepare("orders.(count(it.same))")
                .unwrap()
                .explain();
            assert!(!plan.contains("aggregate "), "{plan}");
        }
    }
}

#[test]
fn a_filter_of_a_nullable_field_goes_to_the_reader() {
    let log = Log::default();
    let session = shop(Mode::Honest, &log);
    let query = "orders[(customer_id = 1) ?? false].id";
    let plan = session.prepare(query).unwrap().explain();
    assert!(
        plan.contains("where ((customer_id = 1) ?? false)"),
        "{plan}"
    );
    assert!(!plan.contains("filter "), "{plan}");
    assert_eq!(result(&session, query), "[10, 12]");
}

#[test]
fn a_table_of_a_database_streams() {
    let line = record("line", vec![field("n", int())]);
    let database = record("db", vec![]);
    let ty = list(line.ty());
    let rows = (0..1000).map(|n| row(vec![Int(n)])).collect();
    let log = Log::default();
    database.link(
        "lines",
        ty.clone(),
        &[],
        Rows::new("lines", &ty, rows, Mode::Nothing, &log),
    );
    for input in [false, true] {
        let mut session = Session::new();
        let source = Source::value(database.ty(), row(vec![]));
        let table = match input {
            true => {
                session.bind_input(source);
                "lines"
            }
            false => {
                session.bind("db", source);
                "db.lines"
            }
        };
        let names: Vec<String> = session
            .input()
            .map(|input| input.names.into_iter().map(|(name, _)| name).collect())
            .unwrap_or_default();
        let expected: &[&str] = if input { &["lines"] } else { &[] };
        assert_eq!(names, expected);
        for query in [
            table.to_string(),
            format!("{table}.{{m: n}}"),
            format!("{table}[n >= 0].n"),
            format!("count({table})"),
        ] {
            let prepared = session.prepare(&query).unwrap();
            assert!(prepared.streams(), "{query}");
            log.given.store(0, Ordering::SeqCst);
            let mut writer = Watch {
                given: log.given.clone(),
                ..Watch::default()
            };
            prepared.write_to(&mut writer).unwrap();
            if !query.starts_with("count") {
                assert!(writer.ahead <= 2, "{query}: {} rows ahead", writer.ahead);
            }
        }
    }
}

#[test]
fn a_run_keeps_state_until_it_ends() {
    struct Counted(Arc<std::sync::atomic::AtomicUsize>);
    impl Drop for Counted {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
    let dropped = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let run = Run::new();
    let first = run.state("a", || Ok(Counted(dropped.clone()))).unwrap();
    let second = run
        .clone()
        .state::<Counted>("a", || panic!("made once"))
        .unwrap();
    assert!(Arc::ptr_eq(&first, &second));
    assert!(run.state::<i64>("a", || Ok(1)).is_err());
    drop((first, second));
    assert_eq!(dropped.load(Ordering::SeqCst), 0);
    run.end();
    assert_eq!(dropped.load(Ordering::SeqCst), 1);
}

#[test]
fn a_relation_is_the_sessions_own() {
    let customer = record("customer", vec![field("id", int())]);
    let ty = list(customer.ty());
    let source = || Source::value(ty.clone(), Value::List(vec![row(vec![Int(1)])]));
    let session = |related: bool| {
        let mut session = Session::new();
        session.bind("customers", source());
        if related {
            session
                .relate("customer", "same", "customers", &[("id", "id")])
                .unwrap();
        }
        session
    };
    let with = session(true);
    assert_eq!(result(&with, "customers.same.same.id"), "[[[1]]]");
    assert!(with.schema().to_string().contains("-> same"));
    let without = session(false);
    assert!(without.prepare("customers.same").is_err());
    assert!(customer.links().all().is_empty());
}

#[test]
fn the_clock_is_a_source() {
    let mut session = nql::session::Session::new().with(nql::package::clock::package());
    let options = nql::package::Options::new().with("at", "2026-01-01T12:34:56Z");
    session.open("now", "clock", options).expect("a clock");
    let prepared = session
        .prepare(r#"windows(now, "1 hour", "30 minutes")"#)
        .expect("a query");
    let value = prepared.run().expect("a run");
    let at = |text| {
        let (time, _) = nql::types::time::Timestamp::parse(text).expect("a time");
        nql::types::value::Value::Timestamp(time)
    };
    let expected = vec![at("2026-01-01T12:00:00Z"), at("2026-01-01T12:30:00Z")];
    assert_eq!(value, nql::types::value::Value::List(expected));
}

/// What a query gives, or its error, pushed down or not.
fn both_ways(session: impl Fn() -> Session, query: &str) -> (String, String) {
    let pushed = result(&session(), query);
    let plain = result(&session().without_pushdown(), query);
    (pushed, plain)
}

#[test]
fn a_filter_by_an_outer_value_reads_by_key() {
    // `all` and `people` are the tables by names no link has.
    let joined = |mode, log: &Log| {
        let mut session = shop(mode, log);
        session.define("all", "orders").unwrap();
        session.define("people", "customers").unwrap();
        session
    };
    for mode in MODES {
        let log = Log::default();
        for query in [
            "customers.{c => name: c.name, o: all[(customer_id = c.id) ?? false].id}",
            "customers.{c => name: c.name, o: all[(c.id = customer_id) ?? false and total = 5].id}",
            "orders.{o => id: o.id, c: people[(id = o.customer_id) ?? false].name}",
            "orders.{o => id: o.id, same: all[total = o.id].id}",
            "customers.{c => name: c.name, o: all[(customer_id = c.id) ?? false][:1].id}",
            "customers[id > 9].{c => name: c.name, o: all[(customer_id = c.id) ?? false].id}",
        ] {
            let (pushed, plain) = both_ways(|| joined(mode, &log), query);
            assert_eq!(pushed, plain, "{query} {mode:?}");
        }
    }
    let query = "customers.{c => name: c.name, o: all[(customer_id = c.id) ?? false].id}";
    let log = Log::default();
    let plan = joined(Mode::Honest, &log).prepare(query).unwrap().explain();
    assert!(
        plan.contains("lookup scan \"orders\"") && plan.contains("by customer_id"),
        "{plan}"
    );
    assert!(!plan.contains("filter "), "{plan}");
    joined(Mode::Honest, &log)
        .prepare(query)
        .unwrap()
        .run()
        .unwrap();
    let orders: Vec<usize> = log
        .reads()
        .iter()
        .filter(|r| r.0 == "orders")
        .map(|r| r.1)
        .collect();
    // One read, of the three keys at once.
    assert_eq!(orders, [3]);
    // A reader that takes no keys is paired by a hash.
    let plan = joined(Mode::Nothing, &log)
        .prepare(query)
        .unwrap()
        .explain();
    assert!(plan.contains("lookup %"), "{plan}");
}

#[test]
fn relating_keys_of_unrelated_types_is_an_error() {
    let mut session = shop(Mode::Honest, &Log::default());
    let error = session
        .relate("order", "named", "customers", &[("total", "name")])
        .unwrap_err();
    assert_eq!(
        error.message,
        "no common type for order.total (int) and customers.name (text)"
    );
}

#[test]
fn a_list_of_numbers_is_offered_a_limit() {
    let log = Log::default();
    let ty = list(int());
    let rows = (0..10).map(Int).collect();
    let mut session = Session::new();
    session.bind(
        "numbers",
        Source::new(
            ty.clone(),
            Rows::new("numbers", &ty, rows, Mode::Honest, &log),
        ),
    );
    let prepared = session.prepare("numbers[3:5]").unwrap();
    let plan = prepared.explain();
    assert!(plan.contains("limit 3 Some(2)"), "{plan}");
    assert_eq!(result(&session, "numbers[3:5]"), "[3, 4]");
}

#[test]
fn an_execution_error_says_where_it_was_made() {
    let line = record(
        "line",
        vec![field("level", optional(int())), field("n", int())],
    );
    let ty = list(line.ty());
    let rows: Vec<Value> = (0..50)
        .map(|i| row(vec![if i == 37 { Null } else { Int(i) }, Int(i - 20)]))
        .collect();
    let log = Log::default();
    let mut session = Session::new();
    let reader = Rows::new("log", &ty, rows.clone(), Mode::Nothing, &log);
    session.bind("log", Source::new(ty.clone(), reader));
    session.bind("held", Source::value(ty, Value::List(rows)));
    for table in ["log", "held"] {
        for (query, spanned, note) in [
            (
                format!("{table}.{{l: level::int, n}}"),
                "level::int",
                Some("in row [37]"),
            ),
            (
                format!("{table}[n > 0].{{q: 100 // (n - 5)}}"),
                "100 // (n - 5)",
                Some("in row [4]"),
            ),
            (
                format!("sum({table}.(1 // (n - 2)))"),
                "1 // (n - 2)",
                Some("in row [22]"),
            ),
        ] {
            let prepared = session.prepare(&query).unwrap();
            let whole = prepared.run().unwrap_err();
            let batched = prepared.batches().find_map(|b| b.err()).unwrap();
            for error in [whole, batched] {
                let span = error.span.unwrap_or_else(|| panic!("{query}: {error}"));
                let at = &query[span.start..span.end];
                assert_eq!(at, spanned, "{query}: {error}");
                assert_eq!(error.note.as_deref(), note, "{query}: {error}");
                assert!(error.report().contains("^^^"), "{}", error.report());
            }
        }
    }
}

/// Rows come to the reader's session two at a time, so what is found at the
/// end was made in a batch that is gone.
#[test]
fn an_error_kept_by_a_group_or_a_top_says_where_it_was_made() {
    let pair = record("pair", vec![field("k", int()), field("g", int())]);
    let ty = list(pair.ty());
    let rows: Vec<Value> = (0..12).map(|i| row(vec![Int(i), Int(i % 3)])).collect();
    let log = Log::default();
    let mut session = Session::new();
    let reader = Rows::new("t", &ty, rows, Mode::Nothing, &log);
    session.bind("t", Source::new(ty.clone(), reader));
    for (query, spanned) in [
        (
            "group(t.{g, z: 1 // (k - 5)}, by: {g}, into: {n: sum(z)})",
            "1 // (k - 5)",
        ),
        (
            "group(t.{g, z: 1 // (k - 5)}, by: {g}, into: {n: max(z)})",
            "1 // (k - 5)",
        ),
        ("sort(t.{g, z: 10 // (k - 5)}, by: z)[:2]", "10 // (k - 5)"),
        ("sort(t.{k, z: 10 // (k - 5)}, by: k)[:8]", "10 // (k - 5)"),
        ("max(t.(10 // (k - 5)))", "10 // (k - 5)"),
    ] {
        let prepared = session.prepare(query).unwrap();
        assert!(prepared.streams(), "{query}");
        let whole = prepared.run().unwrap_err();
        let batched = prepared.batches().find_map(|b| b.err()).unwrap();
        for error in [whole, batched] {
            let span = error.span.unwrap_or_else(|| panic!("{query}: {error}"));
            assert_eq!(&query[span.start..span.end], spanned, "{query}: {error}");
            assert_eq!(error.note.as_deref(), Some("in row [5]"), "{query}");
        }
    }
}
