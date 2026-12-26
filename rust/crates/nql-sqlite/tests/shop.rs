//! The documentation's data set, read through links.

use std::path::PathBuf;

use nql::package::prelude::*;
use nql::package::testing::{follow, read};
use nql::package::{Aggregation, Limit};

fn file(name: &str, sql: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("nql-{}-{name}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let connection = rusqlite::Connection::open(&path).unwrap();
    connection.execute_batch(sql).unwrap();
    path
}

fn open(path: &std::path::Path) -> Source {
    let options = Options::at(path.to_str().unwrap());
    nql_sqlite::package()
        .open(options, &Context::none())
        .unwrap()
}

fn table(database: &Source, name: &str) -> Source {
    let record = database.ty.kind.as_struct().unwrap();
    let link = record.link(name).unwrap();
    Source {
        ty: link.ty.clone(),
        reader: link.reader.clone(),
    }
}

fn links(ty: &NqlType) -> Vec<String> {
    let record = nql::types::ty::struct_element(ty);
    let links = record.links.as_ref().unwrap().all();
    links
        .iter()
        .map(|l| format!("{}: {:?}", l.name, l.on))
        .collect()
}

fn text(s: &str) -> Value {
    Value::Text(s.into())
}

fn row(values: Vec<Value>) -> Value {
    Value::Struct(values)
}

#[test]
fn shop() {
    let path = file("shop", include_str!("../../../examples/shop.sql"));
    let database = open(&path);
    let customers = table(&database, "customers");
    let orders = table(&database, "orders");
    let employees = table(&database, "employees");
    assert_eq!(links(&customers.ty), ["orders: [\"id\"]"]);
    assert_eq!(
        links(&orders.ty),
        ["customer: [\"customer_id\"]", "order_items: [\"id\"]"]
    );
    assert_eq!(
        links(&employees.ty),
        [
            "manager: [\"manager_id\"]",
            "employees_by_manager: [\"id\"]"
        ]
    );
    for name in [
        "customers",
        "products",
        "employees",
        "orders",
        "order_items",
    ] {
        read(&table(&database, name)).unwrap();
    }

    let rows = read(&customers).unwrap();
    let found = follow(&customers.ty, &rows, "orders").unwrap();
    let counts: Vec<usize> = found.iter().map(Vec::len).collect();
    assert_eq!(counts, [3, 2, 2, 1, 2, 0]);

    let staff = read(&employees).unwrap();
    let managers = follow(&employees.ty, &staff, "manager").unwrap();
    assert!(managers[0].is_empty());
    assert_eq!(managers[3].len(), 1);

    // `count(orders)` is one statement for all the customers.
    let link = nql::types::ty::struct_element(&customers.ty)
        .link("orders")
        .unwrap();
    let request = Request {
        by: link.to.clone(),
        aggregate: Some(vec![Aggregation {
            name: "n".to_string(),
            function: "count".into(),
            operand: None,
            ty: PrimitiveType::new("int"),
            empty: Value::Null,
        }]),
        ..Request::default()
    };
    assert_eq!(link.reader.accept(&request), Accept::Exactly);
    let keys: Vec<Vec<Value>> = (1..=6).map(|id| vec![Value::Int(id)]).collect();
    let counts: Vec<(usize, Value)> = link
        .reader
        .read(&keys, &request, &Run::new())
        .unwrap()
        .flat_map(|batch| batch.unwrap().into_keyed().collect::<Vec<_>>())
        .collect();
    assert_eq!(counts.len(), 5);
    assert!(counts.contains(&(0, row(vec![Value::Int(3)]))));
    assert_eq!(
        link.reader.describe(&request),
        "WITH k(ord, k0) AS (VALUES (0, ?1)) SELECT nq_key, count(*) FROM \
         (SELECT k.ord AS nq_key FROM k JOIN \"orders\" AS t ON t.\"customer_id\" = k.k0) AS q \
         GROUP BY nq_key"
    );

    // Outside a STRICT table a date may be anything, so it is not ordered
    // by; the rowid is.
    let types = ColumnTypes::of(&orders);
    let mut request = Request {
        by: link.to.clone(),
        order: vec![(types.field("placed_at"), Direction::Descending)],
        limit: Some(Limit {
            skip: 0,
            take: Some(2),
        }),
        fields: Some(vec!["id".to_string()]),
        ..Request::default()
    };
    assert_eq!(link.reader.accept(&request), Accept::No);
    request.order = vec![(types.field("id"), Direction::Descending)];
    assert_eq!(link.reader.accept(&request), Accept::Exactly);
    let newest: Vec<(usize, Value)> = link
        .reader
        .read(&keys[..2], &request, &Run::new())
        .unwrap()
        .flat_map(|batch| batch.unwrap().into_keyed().collect::<Vec<_>>())
        .collect();
    let ids = |id: i64| {
        row(vec![
            Value::Int(id),
            Value::Null,
            Value::Null,
            Value::Null,
            Value::Null,
        ])
    };
    assert_eq!(
        newest,
        [(0, ids(108)), (0, ids(103)), (1, ids(106)), (1, ids(102))]
    );
}

#[test]
fn values_of_another_kind_are_errors_in_place() {
    let path = file(
        "kinds",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, n INTEGER, r REAL, s TEXT, b BOOLEAN, \
         m NUMERIC, d DATE, x, big INTEGER);
         INSERT INTO t VALUES (1, 2, 1.5, 'é', 1, 12.10, '2024-01-01', 1, 9223372036854775807);
         INSERT INTO t VALUES (2, 'two', 'r', x'00', 7, 'm', 5, 'a', 9223372036854775807);
         INSERT INTO t VALUES (3, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL);",
    );
    let database = open(&path);
    let rows = read(&table(&database, "t")).unwrap();
    let Value::Struct(good) = &rows[0] else {
        panic!()
    };
    assert_eq!(good[5], Value::Decimal("12.1".parse().unwrap()));
    assert_eq!(good[7], Value::Int(1));
    let Value::Struct(bad) = &rows[1] else {
        panic!()
    };
    for value in &bad[1..=6] {
        assert!(matches!(value, Value::Error(_)), "{value:?}");
    }
    assert_eq!(bad[7], text("a"));

    let t = table(&database, "t");
    let types = ColumnTypes::of(&t);
    let sum = |field: &str| Request {
        aggregate: Some(vec![Aggregation {
            name: "s".to_string(),
            function: "sum".into(),
            operand: Some(types.field(field)),
            ty: PrimitiveType::new("int"),
            empty: Value::Null,
        }]),
        filter: vec![RowExpr::Call(
            "has_value".into(),
            vec![types.field(field)],
            PrimitiveType::bool(),
        )],
        ..Request::default()
    };
    // A filter on a column that may hold errors lets nothing follow it.
    assert_eq!(t.reader.accept(&sum("n")), Accept::No);
    let whole = |field: &str| {
        let mut request = sum(field);
        request.filter.clear();
        request
    };
    // Without the filter the sum is taken, and says that there was one.
    assert_eq!(t.reader.accept(&whole("n")), Accept::Exactly);
}

#[test]
fn a_sum_past_64_bits_is_an_error_value() {
    let path = file(
        "sum",
        "CREATE TABLE t (n INTEGER NOT NULL) STRICT;
         INSERT INTO t VALUES (9223372036854775807), (1), (-1);
         CREATE TABLE u (n INTEGER NOT NULL) STRICT;
         INSERT INTO u VALUES (9223372036854775807), (9223372036854775807);
         CREATE TABLE empty (n INTEGER NOT NULL) STRICT;",
    );
    let database = open(&path);
    let sum = |name: &str| {
        let t = table(&database, name);
        let request = Request {
            aggregate: Some(vec![Aggregation {
                name: "s".to_string(),
                function: "sum".into(),
                operand: Some(ColumnTypes::of(&t).field("n")),
                ty: PrimitiveType::new("int"),
                empty: Value::Null,
            }]),
            ..Request::default()
        };
        assert_eq!(t.reader.accept(&request), Accept::Exactly);
        let read = t.reader.read(&[Vec::new()], &request, &Run::new()).unwrap();
        let Value::Struct(values) = read.collect_rows().unwrap().remove(0) else {
            panic!()
        };
        values[0].clone()
    };
    assert_eq!(sum("t"), Value::Int(i64::MAX));
    assert_eq!(sum("u"), Value::Error("integer overflow".into()));
    assert_eq!(sum("empty"), Value::Int(0));
}

#[test]
fn link_names() {
    let path = file(
        "names",
        "CREATE TABLE users (id INTEGER PRIMARY KEY, messages TEXT);
         CREATE TABLE messages (id INTEGER PRIMARY KEY, sender_id INTEGER REFERENCES users,
           reply_to_id INTEGER NOT NULL REFERENCES USERS (ID), owner INTEGER REFERENCES users,
           thing TEXT, thing_id INTEGER REFERENCES users);",
    );
    let database = open(&path);
    assert_eq!(
        links(&table(&database, "users").ty),
        [
            "messages_by_sender: [\"id\"]",
            "messages_by_reply_to: [\"id\"]",
            "messages_by_owner: [\"id\"]",
            "messages_by_thing: [\"id\"]"
        ]
    );
    assert_eq!(
        links(&table(&database, "messages").ty),
        [
            "sender: [\"sender_id\"]",
            "reply_to: [\"reply_to_id\"]",
            "users: [\"owner\"]",
            "thing_link: [\"thing_id\"]"
        ]
    );
}

/// The fields of a table as a request names them.
struct ColumnTypes(Vec<FieldDef>);

impl ColumnTypes {
    fn of(source: &Source) -> ColumnTypes {
        ColumnTypes(nql::types::ty::struct_element(&source.ty).fields.clone())
    }

    fn field(&self, name: &str) -> RowExpr {
        let field = self.0.iter().find(|f| f.name == name).unwrap();
        let ty = field.ty.kind.as_primitive().unwrap().clone();
        RowExpr::Field(name.to_string(), ty)
    }
}

#[test]
fn more_keys_than_one_statement_takes() {
    let path = file(
        "keys",
        "CREATE TABLE t (id INTEGER PRIMARY KEY);
         WITH RECURSIVE n(i) AS (VALUES (1) UNION ALL SELECT i + 1 FROM n WHERE i < 70000)
         INSERT INTO t SELECT i FROM n;",
    );
    let database = open(&path);
    let t = table(&database, "t");
    let request = Request {
        by: vec!["id".to_string()],
        ..Request::default()
    };
    let keys: Vec<Vec<Value>> = (1..=70_000).rev().map(|id| vec![Value::Int(id)]).collect();
    let read = t.reader.read(&keys, &request, &Run::new()).unwrap();
    let mut found = 0;
    for batch in read {
        for (key, row_) in batch.unwrap().into_keyed() {
            assert_eq!(row_, row(keys[key].clone()));
            found += 1;
        }
    }
    assert_eq!(found, 70_000);
}

/// In WAL mode, where a reader blocks no writer, a run sees one snapshot.
#[test]
fn a_run_sees_one_snapshot() {
    let path = file(
        "wal",
        "PRAGMA journal_mode = wal; CREATE TABLE t (id INTEGER PRIMARY KEY);",
    );
    let database = open(&path);
    let t = table(&database, "t");
    let count = |run: &Run| {
        let read = t.reader.read(&[Vec::new()], &Request::default(), run);
        read.unwrap().collect_rows().unwrap().len()
    };
    let run = Run::new();
    assert_eq!(count(&run), 0);
    let writer = rusqlite::Connection::open(&path).unwrap();
    writer.execute_batch("INSERT INTO t VALUES (1)").unwrap();
    assert_eq!(count(&run), 0);
    assert_eq!(count(&Run::new()), 1);
}

#[test]
fn booleans_dates_and_datetimes() {
    let path = file(
        "times",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, b BOOLEAN, d DATE, at DATETIME);
         INSERT INTO t VALUES (1, 1, '2024-02-29', '2024-02-29 13:00:00');
         INSERT INTO t VALUES (2, 0, '2024-03-01', '2024-02-29T13:00:00.5Z');
         INSERT INTO t VALUES (3, 2, 2460000.5, 1700000000);
         INSERT INTO t VALUES (4, 'yes', 'soon', '2024-02-30 10:00:00');",
    );
    let database = open(&path);
    let rows = read(&table(&database, "t")).unwrap();
    let cell = |row: usize, column: usize| {
        let Value::Struct(values) = &rows[row] else {
            panic!("a struct")
        };
        values[column].clone()
    };
    assert_eq!(cell(0, 1), Value::Bool(true));
    assert_eq!(cell(0, 2), Value::Date(19782));
    assert!(matches!(cell(1, 3), Value::Timestamp(t) if t.nanos == 500_000_000));
    let message = |row: usize, column: usize| match cell(row, column) {
        Value::Error(message) => message.to_string(),
        other => panic!("{other:?}"),
    };
    assert_eq!(message(2, 1), "t.b: 2 is not a bool");
    assert_eq!(message(2, 2), "t.d: 2460000.5 is not a date");
    assert_eq!(message(2, 3), "t.at: 1700000000 is not a datetime");
    assert_eq!(message(3, 2), "t.d: 'soon' is not a date");
    assert!(message(3, 3).contains("'2024-02-30 10:00:00'"));
}

#[test]
fn rows_stream_from_a_thread() {
    let path = file(
        "stream",
        "CREATE TABLE t (id INTEGER PRIMARY KEY);
         WITH RECURSIVE n(i) AS (VALUES (1) UNION ALL SELECT i + 1 FROM n WHERE i < 20000)
         INSERT INTO t SELECT i FROM n;",
    );
    let database = open(&path);
    let t = table(&database, "t");
    let read = |run: &Run| {
        t.reader
            .read(&[Vec::new()], &Request::default(), run)
            .unwrap()
    };
    // Another read while one is halfway.
    let mut first = read(&Run::new());
    assert_eq!(first.next().unwrap().unwrap().len(), 4096);
    assert_eq!(read(&Run::new()).collect_rows().unwrap().len(), 20_000);
    let rest: usize = first.map(|batch| batch.unwrap().len()).sum();
    assert_eq!(rest, 20_000 - 4096);

    let mut half = read(&Run::new());
    half.next();
    drop(half);
    let run = Run::new();
    let mut cancelled = read(&run);
    cancelled.next().unwrap().unwrap();
    run.cancel();
    assert_eq!(
        cancelled.next().unwrap().unwrap_err(),
        PackageError::cancelled()
    );
    assert!(cancelled.next().is_none());

    // The file replaces its own table with a query of it.
    let mut session = nql::session::Session::new().with(nql_sqlite::package());
    let location = path.to_str().unwrap();
    session
        .open_location(None, location, Options::new())
        .unwrap();
    let options = Options::at(location)
        .with("table", "t")
        .with("mode", "replace");
    let mut writer = nql_sqlite::package().create(options).unwrap();
    // A table is read a batch at a time, not held whole.
    for query in ["t", "t.{id}"] {
        assert!(session.prepare(query).unwrap().streams(), "{query}");
    }
    let written = session.prepare("t").unwrap().write_to(writer.as_mut());
    assert_eq!(written.unwrap().rows, 20_000);
}

#[test]
fn rows_come_in_the_order_of_the_primary_key_by_code_point() {
    let path = file(
        "key_order",
        "CREATE TABLE t (word text COLLATE NOCASE PRIMARY KEY);
         INSERT INTO t VALUES ('b'), ('a'), ('B2'), ('ä'), ('Z');",
    );
    let rows = read(&table(&open(&path), "t")).unwrap();
    let wanted = ["B2", "Z", "a", "b", "ä"].map(|w| row(vec![text(w)]));
    assert_eq!(rows, wanted);
    std::fs::remove_file(&path).unwrap();
}

/// Whether anyone holds the file, asked without waiting.
fn locked(path: &std::path::Path) -> bool {
    let connection = rusqlite::Connection::open(path).unwrap();
    connection.busy_timeout(std::time::Duration::ZERO).unwrap();
    connection
        .execute_batch("BEGIN EXCLUSIVE; ROLLBACK")
        .is_err()
}

/// A read holds the file from a thread of its own, which is done with it when
/// the batches are dropped, cancelled or at their end.
#[test]
fn a_read_that_is_over_has_let_go_of_the_file() {
    let path = file(
        "release",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, k INTEGER);
         WITH RECURSIVE n(i) AS (VALUES (1) UNION ALL SELECT i + 1 FROM n WHERE i < 400000)
         INSERT INTO t SELECT i, i <= 5000 FROM n;",
    );
    let database = open(&path);
    let t = table(&database, "t");
    // Few rows of many pass: after the first batch the thread reads on for
    // long with nothing to send.
    let k = ColumnTypes::of(&t).field("k");
    let one = RowExpr::Literal(Value::Int(1), k.ty().clone());
    let few = Request {
        filter: vec![RowExpr::Call(
            "=".into(),
            vec![k, one],
            PrimitiveType::bool(),
        )],
        ..Request::default()
    };
    let (mut dropped, mut cancelled, mut ended) = (0, 0, 0);
    for request in [&few, &Request::default()] {
        for _ in 0..10 {
            let read = |run: &Run| t.reader.read(&[Vec::new()], request, run).unwrap();
            let mut half = read(&Run::new());
            half.next().unwrap().unwrap();
            drop(half);
            dropped += usize::from(locked(&path));

            let run = Run::new();
            let mut stopped = read(&run);
            stopped.next().unwrap().unwrap();
            run.cancel();
            assert!(stopped.next().unwrap().is_err());
            cancelled += usize::from(locked(&path));
        }
        let mut whole = t.reader.read(&[Vec::new()], request, &Run::new()).unwrap();
        for batch in whole.by_ref() {
            batch.unwrap();
        }
        ended += usize::from(locked(&path));
    }
    assert_eq!(
        (dropped, cancelled, ended),
        (0, 0, 0),
        "times the file was still locked, of 20, 20 and 2"
    );
}

/// Runs that share a database keep each their own snapshot.
#[test]
fn another_run_leaves_a_run_its_snapshot() {
    let path = file(
        "runs",
        "PRAGMA journal_mode = wal; CREATE TABLE t (id INTEGER PRIMARY KEY);",
    );
    let database = open(&path);
    let t = table(&database, "t");
    let count = |run: &Run| {
        let read = t.reader.read(&[Vec::new()], &Request::default(), run);
        read.unwrap().collect_rows().unwrap().len()
    };
    let writer = rusqlite::Connection::open(&path).unwrap();
    let insert = || {
        writer
            .execute_batch("INSERT INTO t DEFAULT VALUES")
            .unwrap()
    };
    let (first, second) = (Run::new(), Run::new());
    assert_eq!(count(&first), 0);
    insert();
    assert_eq!(count(&second), 1);
    insert();
    assert_eq!((count(&first), count(&second)), (0, 1));
    first.end();
    assert_eq!((count(&first), count(&second)), (2, 1));
}
