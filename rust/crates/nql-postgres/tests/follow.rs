//! Following tables: the first rows and the changes after them.

mod support;

use std::sync::Arc;
use std::time::Duration;

use nql::package::prelude::*;
use support::follow::{held, now, wanted, Followed, Follower};
use support::writers::Writers;
use support::{open_with, table, TestDatabase};

const SHOP: &str = "
CREATE TABLE users (id int PRIMARY KEY, name text, note text);
CREATE TABLE orders (id int PRIMARY KEY, user_id int, total numeric(10,2), note text);
CREATE TABLE tags (word text, n int);
ALTER TABLE tags REPLICA IDENTITY FULL;
ALTER TABLE users ALTER note SET STORAGE EXTERNAL;
ALTER TABLE orders ALTER note SET STORAGE EXTERNAL;
INSERT INTO users SELECT i, 'u' || i, CASE WHEN i % 3 = 0 THEN repeat('x', 5000) END
  FROM generate_series(1, 30) i;
INSERT INTO orders SELECT i, i % 30 + 1, i * 1.5, NULL FROM generate_series(1, 30) i;
INSERT INTO tags VALUES ('a', 1), ('a', 1), ('b', 2), (NULL, NULL);
";

fn followed(source: &Source, names: &[&str]) -> Vec<Followed> {
    names
        .iter()
        .map(|name| Followed::new(table(source, name)))
        .collect()
}

#[test]
fn the_first_rows_and_then_every_change_under_writers() {
    let Some(db) = TestDatabase::new("follow_writers", SHOP) else {
        return;
    };
    let tables = followed(&db.open(), &["users", "orders", "tags"]);
    let mut done = 0;
    for round in 0..4 {
        let writers = Writers::start(&db, round);
        std::thread::sleep(Duration::from_millis(200));
        let mut follower = Follower::new(&tables);
        // A change that does not fit what is held panics on the way.
        for _ in 0..200 {
            follower.next(Duration::from_millis(5));
        }
        done += writers.stop();
        follower.check();
    }
    assert!(done > 100, "{done} transactions");
}

#[test]
fn a_named_slot_goes_on_from_any_position() {
    let Some(db) = TestDatabase::new("follow_resume", SHOP) else {
        return;
    };
    let slot = format!("nql_resume_{}", std::process::id());
    let source = open_with(&db, &[("slot", &slot)]);
    let tables = followed(&source, &["users", "orders", "tags"]);

    // Writers during the first rows, so that some transactions are both in
    // them and in the slot; then stopped and started while following.
    let writers = Writers::start(&db, 7);
    std::thread::sleep(Duration::from_millis(200));
    let mut follower = Follower::new(&tables);
    let mut first = true;
    let mut states = Vec::new();
    while states.len() < 40 {
        let commit = follower.next(Duration::from_millis(100));
        let whole = commit.position.is_some();
        assert!(first || whole, "a position is missing after the first rows");
        if whole {
            first = false;
            states.push((follower.position.clone().unwrap(), follower.held.clone()));
        }
    }
    writers.stop();
    follower.check();
    drop(follower);

    // Every position still goes on, the first ones first.
    for (position, held) in &states {
        let mut resumed = Follower::open(&tables, held.clone(), Some(position)).unwrap();
        resumed.check();
    }

    // What is stored may be forgotten.
    let (early, late) = (states[1].clone(), states[states.len() - 1].clone());
    let mut resumed = Follower::open(&tables, late.1.clone(), Some(&late.0)).unwrap();
    resumed.commits.stored(&late.0).unwrap();
    let busy = Follower::open(&tables, late.1.clone(), Some(&late.0));
    assert!(busy.err().unwrap().0.contains("another process"));
    drop(resumed);
    let past = Follower::open(&tables, early.1.clone(), Some(&early.0));
    assert!(past.err().unwrap().0.contains("already past"));

    db.client()
        .execute("SELECT pg_drop_replication_slot($1)", &[&slot])
        .unwrap();
    let gone = Follower::open(&tables, late.1, Some(&late.0));
    assert!(gone.err().unwrap().0.contains("is gone"));
}

#[test]
fn one_transaction_is_one_commit() {
    let Some(db) = TestDatabase::new("follow_one", SHOP) else {
        return;
    };
    let tables = followed(&db.open(), &["users", "orders"]);
    let mut follower = Follower::new(&tables);
    follower.check();
    let mut client = db.client();
    client
        .batch_execute(
            "BEGIN; UPDATE users SET name = 'x' WHERE id = 3; \
             INSERT INTO orders VALUES (99, 3, 1, NULL); \
             DELETE FROM users WHERE id = 4; COMMIT",
        )
        .unwrap();
    let commit = follower.next(Duration::from_secs(5));
    let places: Vec<usize> = commit.changes.iter().map(|c| c.0).collect();
    assert_eq!(places, [0, 1, 0]);
    let time = commit.time.expect("a commit time");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    assert!((now.as_secs() as i64 - time.secs).abs() < 60);
    // The large note of user 3 was not sent again.
    let TableChange::Rows(rows) = &commit.changes[0].1 else {
        panic!("rows");
    };
    let RowChange::Update {
        before,
        after,
        unchanged,
    } = &rows[0]
    else {
        panic!("an update");
    };
    assert_eq!((before, unchanged.as_slice()), (&None, &[2][..]));
    assert!(matches!(after, Value::Struct(values) if values[2] == Value::Null));

    // A change of the key of a row with a value that is not sent again.
    client
        .batch_execute("UPDATE users SET id = 100 WHERE id = 6; TRUNCATE orders")
        .unwrap();
    follower.check();
    assert_eq!(follower.held[1].len(), 0);

    // Idle: the position stays.
    let position = follower.position.clone();
    let commit = follower.next(Duration::from_millis(20));
    assert!(commit.changes.is_empty() && commit.caught_up && !commit.ended);
    assert_eq!(commit.position, position);
}

#[test]
fn whole_old_rows_fill_what_was_not_sent() {
    let Some(db) = TestDatabase::new("follow_full", SHOP) else {
        return;
    };
    db.client()
        .batch_execute("ALTER TABLE users REPLICA IDENTITY FULL")
        .unwrap();
    let tables = followed(&db.open(), &["users"]);
    let mut follower = Follower::new(&tables);
    follower.check();
    db.client()
        .batch_execute("UPDATE users SET name = 'x' WHERE id = 3")
        .unwrap();
    let commit = follower.next(Duration::from_secs(5));
    let TableChange::Rows(rows) = &commit.changes[0].1 else {
        panic!("rows");
    };
    let RowChange::Update {
        before: Some(Value::Struct(before)),
        after: Value::Struct(after),
        unchanged,
    } = &rows[0]
    else {
        panic!("{rows:?}");
    };
    assert!(unchanged.is_empty());
    assert_eq!(before[2], after[2]);
    assert!(matches!(&after[2], Value::Text(t) if t.len() == 5000));
    db.client()
        .batch_execute("UPDATE users SET id = 200 WHERE id = 3; UPDATE users SET name = 'y'")
        .unwrap();
    follower.check();
}

#[test]
fn every_type_reads_as_it_reads() {
    let types = "
    CREATE TYPE mood AS ENUM ('happy', 'sad', 'Ærlig');
    CREATE TYPE point3 AS (x int4, y numeric(6,2), label text, at timestamptz, m mood, tags text[]);
    CREATE TYPE span AS (during interval, n int4);
    CREATE DOMAIN positive AS int4 NOT NULL CHECK (VALUE > 0);
    CREATE TABLE every (
      id int2 PRIMARY KEY, i4 int4, i8 int8, n numeric, n2 numeric(10,2), f4 float4, f8 float8,
      t text, v varchar(5), c char(4), b bool, by bytea, d date, ts timestamp, tz timestamptz,
      tm time, iv interval, u uuid, ip inet, net cidr, ips inet[], j json, jb jsonb, m mood,
      arr int4[], arrt time[], texts text[], ds date[], bys bytea[], bs bool[], cs char(3)[],
      p point3, ps point3[], s span, pos positive, money money, r tstzrange, x xml
    );
    ";
    let rows = r#"
    INSERT INTO every VALUES (
      1, -2147483648, 9223372036854775807, 12345678901234567890.123456789, 12.50, 0.1, 'NaN',
      E'héllo😀\t"q" \\ {,}', 'abc', 'ab', true, '\x00ff', '2024-02-29', '1969-12-31 23:59:59.999999',
      '2024-01-01 12:00:00+02', '13:14:15.5', '1 day 2 hours', '12345678-9abc-def0-1234-56789abcdef0',
      '10.0.0.1', '10.0.0.0/8', '{::1,10.0.0.2/24}', '{"b": 1, "a": [null, 1.5, "x", 18446744073709551615]}',
      'null', 'Ærlig', '{1,NULL,3}', '{"01:02:03"}', ARRAY['a b', 'c,d', 'e"f', 'g\h', '', NULL, 'NULL', '{}'],
      '{2000-01-01,infinity,"0044-03-15 BC"}', '{"\\x0102",NULL}', '{t,f}', '{a,"b "}',
      ROW(1, 2.5, 'x,y "z" \ (p)', '2000-01-01Z', 'sad', ARRAY['a', NULL, 'b,c', '']),
      ARRAY[ROW(2, NULL, '', NULL, NULL, NULL)::point3, NULL, ROW(3, 1, E'a\nb', NULL, NULL, '{}')::point3],
      ROW('1 month', 3), 5, 1.25, '[2000-01-01Z,2001-01-01Z)', '<a>1</a>');
    INSERT INTO every (id, n, n2, f4, f8, d, ts, tz, arr, pos) VALUES (
      2, 'NaN', 'NaN', '-Infinity', 1e300, 'infinity', '-infinity', 'infinity', '{{1,2},{3,4}}', 1);
    INSERT INTO every (id, n, arr, pos, d, ts, f4) VALUES (3, 1e39, '{}', 1, '0500-05-05 BC',
      '12000-01-01 00:00:01', 'Infinity');
    INSERT INTO every (id, arr, pos, texts, jb) VALUES (4, '[0:1]={1,2}', 1, '{}', '"s"');
    "#;
    let Some(db) = TestDatabase::new("follow_types", types) else {
        return;
    };
    let tables = followed(&db.open(), &["every"]);
    let mut follower = Follower::new(&tables);
    follower.check();
    db.client().batch_execute(rows).unwrap();
    // The stream's texts give what a read gives.
    follower.check();
    assert_eq!(follower.held[0].len(), 4);
    // And the first rows of a new run.
    let mut again = Follower::new(&tables);
    again.check();
    assert_eq!(format!("{:?}", again.held), format!("{:?}", follower.held));
}

#[test]
fn only_the_wanted_fields_and_partitioned_tables() {
    let Some(db) = TestDatabase::new(
        "follow_part",
        "CREATE TABLE p (id int PRIMARY KEY, name text, double int GENERATED ALWAYS AS (id * 2) STORED) \
         PARTITION BY RANGE (id);
         CREATE TABLE p1 PARTITION OF p FOR VALUES FROM (0) TO (10);
         CREATE TABLE p2 PARTITION OF p FOR VALUES FROM (10) TO (20);
         INSERT INTO p VALUES (1, 'a'), (11, 'b');",
    ) else {
        return;
    };
    let source = db.open();
    let tables = followed(&source, &["p"]);
    let all = tables[0].feed.log.open(&wanted(&tables), None, &Run::new());
    assert!(all.err().unwrap().0.contains("generated column 'double'"));
    let some = [Wanted {
        table: "p".to_string(),
        fields: Some(vec!["name".to_string()]),
    }];
    let mut commits = tables[0].feed.log.open(&some, None, &Run::new()).unwrap();
    while commits.next(Duration::ZERO).unwrap().position.is_none() {}
    db.client()
        .batch_execute("INSERT INTO p VALUES (2, 'c'); UPDATE p SET id = 12 WHERE id = 1")
        .unwrap();
    let mut rows = Vec::new();
    while rows.len() < 3 {
        let commit = commits.next(Duration::from_secs(5)).unwrap();
        assert!(!commit.changes.is_empty(), "{rows:?}");
        for (_, change) in commit.changes {
            let TableChange::Rows(changes) = change else {
                panic!("rows");
            };
            rows.extend(changes);
        }
    }
    let row = |id: i64, name: &str| {
        Value::Struct(vec![Value::Int(id), Value::Text(name.into()), Value::Null])
    };
    assert_eq!(rows[0], RowChange::Insert(row(2, "c")));
    // A row that moves to another partition is deleted and inserted.
    let key = Value::Struct(vec![Value::Int(1), Value::Null, Value::Null]);
    assert!(matches!(&rows[1], RowChange::Delete(found) if *found == key || *found == row(1, "a")));
    assert_eq!(rows[2], RowChange::Insert(row(12, "a")));
}

#[test]
fn what_cannot_be_followed_says_so() {
    let Some(db) = TestDatabase::new(
        "follow_refused",
        "CREATE TABLE nokey (n int);
         CREATE TABLE plain (id int PRIMARY KEY, n int);
         CREATE TABLE other (id int PRIMARY KEY);
         CREATE VIEW seen AS SELECT n FROM plain;",
    ) else {
        return;
    };
    let source = db.open();
    let refused = |source: &Source, name: &str, from: Option<&Value>| {
        let tables = followed(source, &[name]);
        let found = tables[0].feed.log.open(&wanted(&tables), from, &Run::new());
        found.err().expect("refused").0
    };
    let message = refused(&source, "nokey", None);
    assert!(
        message.contains("ALTER TABLE \"public\".\"nokey\" REPLICA IDENTITY FULL"),
        "{message}"
    );
    assert!(refused(&source, "seen", None).contains("is a view"));
    let lsn = [("lsn", Value::Text("0/1".into()))];
    let position = Value::Object(Arc::new(nql::types::value::Object::from_pairs(lsn)));
    assert!(refused(&source, "plain", Some(&position)).contains("option `slot`"));

    // A publication of the user's is not altered.
    db.client()
        .batch_execute("CREATE PUBLICATION mine FOR TABLE other")
        .unwrap();
    let named = open_with(&db, &[("publication", "mine")]);
    let message = refused(&named, "plain", None);
    assert!(
        message.contains("ALTER PUBLICATION \"mine\" ADD TABLE \"public\".\"plain\""),
        "{message}"
    );
    // The default one is, and nothing was made for what was refused.
    let count = |sql: &str| -> i64 { db.client().query_one(sql, &[]).unwrap().get(0) };
    assert_eq!(count("SELECT count(*) FROM pg_publication"), 1);
    let tables = followed(&source, &["other"]);
    drop(Follower::new(&tables));
    let tables = followed(&source, &["plain"]);
    let mut follower = Follower::new(&tables);
    follower.check();
    assert_eq!(
        count("SELECT count(*) FROM pg_publication_tables WHERE pubname = 'nql'"),
        2
    );
    assert!(now(&tables[0]) == held(&tables[0], Vec::new()));

    // A role without the right to replicate.
    let role = format!("nql_reader_{}", std::process::id());
    db.client()
        .batch_execute(&format!(
            "DROP ROLE IF EXISTS {role}; CREATE ROLE {role} LOGIN; \
             GRANT SELECT ON ALL TABLES IN SCHEMA public TO {role}"
        ))
        .unwrap();
    let url = db.url.replace("nql@", &format!("{role}@"));
    let reader = nql_postgres::package()
        .open(Options::at(&url), &Context::none())
        .unwrap();
    let message = refused(&reader, "plain", None);
    assert!(message.contains("creating slot"), "{message}");
    db.client()
        .batch_execute(&format!("DROP OWNED BY {role}; DROP ROLE {role}"))
        .unwrap();

    // The schema changes under a follower.
    db.client()
        .batch_execute("ALTER TABLE plain ADD COLUMN m int; INSERT INTO plain VALUES (1, 2, 3)")
        .unwrap();
    let error = loop {
        match follower.commits.next(Duration::from_secs(5)) {
            Err(error) => break error.0.to_string(),
            Ok(commit) => assert!(commit.changes.is_empty(), "{commit:?}"),
        }
    };
    assert_eq!(
        error,
        "the schema of table \"public\".\"plain\" changed: column 'm' was added"
    );
}

/// `cargo test --release -p nql-postgres --test follow measure -- --ignored --nocapture`
#[test]
#[ignore = "a measurement"]
fn measure_changes() {
    let Some(db) = TestDatabase::new("follow_measure", SHOP) else {
        return;
    };
    let slot = format!("nql_measure_{}", std::process::id());
    let sources = [db.open(), open_with(&db, &[("slot", &slot)])];
    for (source, which) in sources.iter().zip(["temporary", "named"]) {
        for (each, transactions) in [(1, 10_000), (100, 1_000), (100_000, 1)] {
            let tables = followed(source, &["orders"]);
            let mut commits = tables[0]
                .feed
                .log
                .open(&wanted(&tables), None, &Run::new())
                .unwrap();
            while commits.next(Duration::ZERO).unwrap().position.is_none() {}
            let mut client = db.client();
            client.batch_execute("DELETE FROM orders").unwrap();
            for n in 0..transactions {
                let insert = format!(
                    "INSERT INTO orders SELECT i, 1, 2.50, 'a note' \
                     FROM generate_series({}, {}) i",
                    n * each,
                    n * each + each - 1
                );
                client.batch_execute(&insert).unwrap();
            }
            let wanted_rows = each * transactions;
            let (mut inserted, mut stored) = (0, 0);
            let start = std::time::Instant::now();
            while inserted < wanted_rows {
                let commit = commits.next(Duration::from_secs(1)).unwrap();
                for (_, change) in &commit.changes {
                    if let TableChange::Rows(rows) = change {
                        let new = rows.iter().filter(|r| matches!(r, RowChange::Insert(_)));
                        inserted += new.count();
                    }
                }
                stored += 1;
                if stored % 1000 == 0 {
                    commits.stored(&commit.position.unwrap()).unwrap();
                }
            }
            let taken = start.elapsed();
            println!(
                "{which} slot, {transactions} transactions of {each}: {:.0} changes/s ({taken:?})",
                wanted_rows as f64 / taken.as_secs_f64()
            );
            drop(commits);
        }
    }
    db.client()
        .execute("SELECT pg_drop_replication_slot($1)", &[&slot])
        .unwrap();
}
