//! What a review found in following tables and keeping them.

mod support;

use std::sync::Arc;
use std::time::Duration;

use nql::change::{apply, diff, Change, Held, Key, Rows};
use nql::package::prelude::*;
use nql::session::Session;
use support::follow::{Followed, Follower};
use support::{open_with, table, TestDatabase};

/// Follows `query` over the database `d`, doing each step, and compares with a fresh run after each.
fn followed_query(db: &TestDatabase, query: &str, steps: &[&str]) {
    let session = || {
        let mut s = Session::new();
        s.bind("d", db.open());
        s
    };
    let s = session();
    let prepared = s.prepare(query).unwrap();
    let mut following = prepared.follow(Run::new()).unwrap();
    let mut value: Option<Held> = None;
    let mut catch = |step: &str| {
        let mut quiet = 0;
        while quiet < 3 {
            let m = following
                .next(Duration::from_millis(100))
                .unwrap_or_else(|e| panic!("following failed after {step}: {}", e.message));
            quiet = if m.change.is_none() && value.is_some() {
                quiet + 1
            } else {
                0
            };
            if let Some(c) = m.change {
                value = Some(match c {
                    Change::Set(v) => v,
                    c => apply(value.as_ref().unwrap(), &c).unwrap(),
                });
            }
        }
        value.clone().unwrap().to_value()
    };
    catch("the start");
    for step in steps {
        db.client().batch_execute(step).unwrap();
        let got = catch(step);
        let want = session().prepare(query).unwrap().run().unwrap();
        assert_eq!(sorted(got), sorted(want), "after {step}");
    }
}

fn sorted(v: Value) -> Vec<String> {
    let Value::List(items) = v else {
        return vec![format!("{v:?}")];
    };
    let mut all: Vec<String> = items.iter().map(|i| format!("{i:?}")).collect();
    all.sort();
    all
}

/// More lies between the slot and the position than one read of it takes.
#[test]
fn going_on_from_far_behind_the_slot_reads_on() {
    let Some(db) = TestDatabase::new("fr_resume", "CREATE TABLE t (id int PRIMARY KEY);") else {
        return;
    };
    let slot = format!("fr_resume_{}", std::process::id());
    let source = open_with(&db, &[("slot", &slot)]);
    let tables = [Followed::new(table(&source, "t"))];
    let mut f = Follower::new(&tables);
    f.check();
    db.client()
        .batch_execute("INSERT INTO t SELECT generate_series(1, 20000)")
        .unwrap();
    f.check();
    // What was taken is kept, but the process ends before it says so.
    let (position, held) = (f.position.clone().unwrap(), f.held.clone());
    drop(f);
    db.client()
        .batch_execute("INSERT INTO t VALUES (-1)")
        .unwrap();
    let mut f = Follower::open(&tables, held, Some(&position)).unwrap();
    let seen = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f.check()));
    drop(f);
    db.client()
        .execute("SELECT pg_drop_replication_slot($1)", &[&slot])
        .unwrap();
    assert!(seen.is_ok(), "caught up, it says, without the row -1");
}

#[test]
fn a_followed_query_keeps_a_large_value_an_update_left() {
    let Some(db) = TestDatabase::new("fr_toast", "CREATE TABLE t (id int PRIMARY KEY, n int, big text);
        ALTER TABLE t ALTER big SET STORAGE EXTERNAL; INSERT INTO t VALUES (1, 1, repeat('x', 5000));") else { return };
    followed_query(
        &db,
        "d.t.{id, n}",
        &[
            "UPDATE t SET n = 2",
            "UPDATE t SET id = 7",
            "BEGIN; UPDATE t SET n = 3; UPDATE t SET id = 8; UPDATE t SET n = 4; COMMIT",
        ],
    );
}

#[test]
fn rows_without_a_key_that_differ_as_written_are_two_rows() {
    let Some(db) = TestDatabase::new("fr_equal", "CREATE TABLE t (n numeric); ALTER TABLE t REPLICA IDENTITY FULL; INSERT INTO t VALUES (1.0), (1.00)") else { return };
    followed_query(&db, "d.t", &["DELETE FROM t WHERE n::text = '1.0'"]);
}

#[test]
fn objects_without_a_key_that_differ_as_written_are_two_rows() {
    let Some(db) = TestDatabase::new("fr_obj", "CREATE TABLE t (j jsonb); ALTER TABLE t REPLICA IDENTITY FULL; INSERT INTO t VALUES ('{}'), ('{\"a\":null}')") else { return };
    followed_query(&db, "d.t", &["DELETE FROM t WHERE j::text = '{}'"]);
}

#[test]
fn keys_that_nql_has_equal_are_two_rows() {
    let Some(db) = TestDatabase::new("fr_kj", "CREATE TABLE t (j jsonb PRIMARY KEY, n int)") else {
        return;
    };
    followed_query(
        &db,
        "d.t.{n}",
        &["INSERT INTO t VALUES ('{}', 1), ('{\"a\":null}', 2)"],
    );
}

#[test]
fn an_error_value_is_worded_alike_in_first_rows_and_changes() {
    let Some(db) = TestDatabase::new("fr_err", "CREATE TABLE t (d date, n int); ALTER TABLE t REPLICA IDENTITY FULL; INSERT INTO t VALUES ('infinity', 1), ('2020-01-01', 2)") else { return };
    followed_query(&db, "d.t.{n}", &["DELETE FROM t WHERE n = 1"]);
}

/// Types of their own text forms: an array of `box` is separated by `;`.
#[test]
fn every_array_is_read_from_changes_as_a_read_reads_it() {
    let Some(db) = TestDatabase::new(
        "fr_types",
        r#"
      CREATE EXTENSION IF NOT EXISTS hstore;
      CREATE DOMAIN ints AS int[]; CREATE DOMAIN dn AS numeric(5,2);
      CREATE TYPE pt AS (a int, b text); CREATE DOMAIN dpt AS pt;
      CREATE TYPE outerr AS (p pt, ps pt[], bx box, i inet, j jsonb, by bytea);
      CREATE TYPE "My Mood" AS ENUM ('a b','c');
      CREATE TABLE t (id int PRIMARY KEY, bxs box[], bx box, ch "char", nm name, o oid, ttz timetz, bt bit(5),
        vb varbit, v tsvector, q tsquery, iv int2vector, ov oidvector, l pg_lsn, rc regclass, h hstore, hs hstore[],
        dint ints, ddn dn, ddns dn[], dp dpt, dps dpt[], ot outerr, ots outerr[], ivs interval[], ms money[],
        ranges int4range[], mr int4multirange, ds daterange, us uuid[], js jsonb[], jns json[], mm "My Mood", mms "My Mood"[],
        fs float4[], fd float8[], pth path, tzs timestamptz[], tss timestamp[], nms name[], chs "char"[], chp char(3), mac macaddr, x xml[], n0 numeric(3,-2), bits bit(3)[]);
    "#,
    ) else {
        return;
    };
    let tables = [Followed::new(table(&db.open(), "t"))];
    let mut f = Follower::new(&tables);
    f.check();
    let values = [
        ("bxs", "'{(1,1),(0,0);(2.5,2),(1,1)}'"),
        ("bx", "'(1,1),(0,0.1)'"),
        ("ch", "'x'"),
        ("nm", "'ab c'"),
        ("o", "4000000000"),
        ("ttz", "'01:02:03+05'"),
        ("bt", "B'10101'"),
        ("vb", "B'1'"),
        ("v", "'a:1 b'"),
        ("q", "'a & b'"),
        ("iv", "'1 2'"),
        ("ov", "'1 2'"),
        ("l", "'0/16'"),
        ("rc", "'pg_class'"),
        ("h", "'a=>\"x\\\"y\", b=>NULL'"),
        ("hs", "ARRAY['a=>1, b=>\"q,r\"'::hstore]"),
        ("dint", "'{1,2}'"),
        ("ddn", "1.5"),
        ("ddns", "'{1.5,NULL}'"),
        ("dp", "ROW(1,'x\"y')"),
        ("dps", "ARRAY[ROW(1,'x,y')::dpt]"),
        (
            "ot",
            r#"ROW(ROW(1,'q"\,)(')::pt, ARRAY[ROW(2,NULL)::pt, ROW(NULL,'')::pt, ROW(NULL,NULL)::pt], '(1,1),(0,0)', '10.0.0.1', '{"a":"b\"c"}', '\x00ff')"#,
        ),
        (
            "ots",
            r#"ARRAY[ROW(ROW(1,'q"\,)(')::pt, ARRAY[ROW(2,E'a\nb')::pt], '(1,1),(0,0)', '::1/64', '["x"]', '\x5c')::outerr, NULL]"#,
        ),
        ("ivs", "'{1 day,2 mons}'"),
        ("ms", "'{1.5,\"$1,000.00\"}'"),
        ("ranges", "'{\"[1,3)\",empty}'"),
        ("mr", "'{[1,3),[5,9)}'"),
        ("ds", "'[2020-01-01,)'"),
        ("us", "'{12345678-9abc-def0-1234-56789abcdef0}'"),
        ("js", "ARRAY['{\"a\":[1,\"x,y\"]}'::jsonb,'null']"),
        ("jns", "ARRAY['{\"a\" : 1.0}'::json]"),
        ("mm", "'a b'"),
        ("mms", "'{\"a b\",c}'"),
        ("fs", "'{0.1,NaN,-Infinity}'"),
        ("fd", "'{0.1,1e-300,-0}'"),
        ("pth", "'[(0,0),(1,1)]'"),
        (
            "tzs",
            "'{\"2020-01-01 00:00:00.5+03\",\"0044-01-01 00:00:00 BC\"}'",
        ),
        ("tss", "'{\"12020-01-01 00:00:00.5\"}'"),
        ("nms", "'{\"a b\",c}'"),
        ("chs", "'{a,\" \"}'"),
        ("chp", "'a'"),
        ("mac", "'08:00:2b:01:02:03'"),
        ("x", "ARRAY['<a b=\"1\"/>'::xml]"),
        ("n0", "12345"),
        ("bits", "'{101,111}'"),
        ("nm", "''"),
        ("ch", "''"),
        ("vb", "B''"),
    ];
    for (n, (column, value)) in values.iter().enumerate() {
        let sql = format!("INSERT INTO t (id, {column}) VALUES ({n}, {value})");
        db.client()
            .batch_execute(&sql)
            .unwrap_or_else(|e| panic!("{sql}: {e:?}"));
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f.check()));

        db.client().batch_execute("TRUNCATE t").unwrap();
        let r2 = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f.check()));
        assert!(r2.is_ok(), "stuck after {sql}");
        assert!(r.is_ok(), "{sql}");
    }
}

#[test]
fn a_row_with_a_long_id_is_kept() {
    let Some(db) = TestDatabase::new("fr_large", "") else {
        return;
    };
    let ty = list(NqlType::structure(
        vec![field("w", primitive(&PrimitiveType::new("text")))],
        false,
    ));
    let mut r = nql_postgres::package()
        .keep(Options::at(&db.url).with("table", "t"))
        .unwrap();
    r.begin(&Shape {
        ty: ty.clone(),
        key: None,
        grows: false,
    })
    .unwrap();
    let mut seed = 1u64;
    let long: String = (0..4000)
        .map(|_| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            char::from(b'a' + (seed >> 40) as u8 % 26)
        })
        .collect();
    let row = Value::Struct(vec![Value::Text(long.as_str().into())]);
    // As the session names rows of a table without a key, or a group its key.
    let id = Key::of_value(&row);
    let item = &ty.kind.as_list().unwrap().item;
    let held = Held::List(Rows::from_keyed([(id.clone(), id, Held::new(row, item))]));
    let at = Value::Object(Arc::new(nql::types::value::Object::default()));
    r.reset(&Held::List(Rows::from_keyed([])), &at).unwrap();
    let change = diff(&Held::List(Rows::from_keyed([])), &held);
    r.apply(change.as_ref(), &at).unwrap();
}

/// The views of one `nq run` start together.
#[test]
fn followers_that_start_together_all_start() {
    let Some(db) = TestDatabase::new(
        "fr_race",
        "CREATE TABLE a (id int PRIMARY KEY); CREATE TABLE b (id int PRIMARY KEY);",
    ) else {
        return;
    };
    let mut errors = Vec::new();
    for _ in 0..5 {
        db.client()
            .batch_execute("DROP PUBLICATION IF EXISTS nql")
            .unwrap();
        let sources: Vec<Source> = (0..6).map(|_| db.open()).collect();
        std::thread::scope(|s| {
            let all: Vec<_> = sources
                .iter()
                .enumerate()
                .map(|(i, source)| {
                    s.spawn(move || {
                        let t = table(source, ["a", "b"][i % 2]);
                        let feed = t.reader.feed().unwrap();
                        let w = Wanted {
                            table: feed.table.clone(),
                            fields: None,
                        };
                        feed.log.open(&[w], None, &Run::new()).err().map(|e| e.0)
                    })
                })
                .collect();
            errors.extend(all.into_iter().filter_map(|t| t.join().unwrap()));
        });
    }
    assert!(errors.is_empty(), "{errors:#?}");
}

/// A slot of the name is there and is another program's.
#[test]
fn a_slot_of_another_program_is_not_dropped() {
    let Some(db) = TestDatabase::new("fr_slot", "CREATE TABLE t (id int PRIMARY KEY)") else {
        return;
    };
    let slot = format!("fr_theirs_{}", std::process::id());
    let at: String = db
        .client()
        .query_one(
            "SELECT lsn::text FROM pg_create_logical_replication_slot($1, 'pgoutput')",
            &[&slot],
        )
        .unwrap()
        .get(0);
    db.client()
        .batch_execute("INSERT INTO t VALUES (1)")
        .unwrap();
    let source = open_with(&db, &[("slot", &slot)]);
    let tables = [Followed::new(table(&source, "t"))];
    let opened = tables[0]
        .feed
        .log
        .open(&support::follow::wanted(&tables), None, &Run::new())
        .map(drop);
    std::thread::sleep(Duration::from_millis(200));
    let now: String = db
        .client()
        .query_one(
            "SELECT confirmed_flush_lsn::text FROM pg_replication_slots WHERE slot_name = $1",
            &[&slot],
        )
        .unwrap()
        .get(0);
    db.client()
        .execute("SELECT pg_drop_replication_slot($1)", &[&slot])
        .unwrap();
    assert_eq!(
        at, now,
        "what the other had to read is gone; opened: {opened:?}"
    );
}

#[test]
fn an_idle_position_moves_past_the_changes_of_other_tables() {
    let Some(db) = TestDatabase::new(
        "idle",
        "CREATE TABLE t (id int PRIMARY KEY); CREATE TABLE other (b text);",
    ) else {
        return;
    };
    let slot = format!("nq_idle_{}", std::process::id());
    let source = open_with(&db, &[("slot", &slot)]);
    let tables = [Followed::new(table(&source, "t"))];
    let mut follower = Follower::new(&tables);
    follower.check();
    let before = follower.position.clone();
    db.client()
        .batch_execute("INSERT INTO other SELECT repeat('x', 1000) FROM generate_series(1, 20000)")
        .unwrap();
    follower.catch_up();
    assert_ne!(follower.position, before, "the position stayed");
    db.client()
        .batch_execute("INSERT INTO t VALUES (1)")
        .unwrap();
    follower.check();
    let (position, held) = (follower.position.clone().unwrap(), follower.held.clone());
    follower.commits.stored(&position).unwrap();
    drop(follower);
    db.client()
        .batch_execute("INSERT INTO t VALUES (2)")
        .unwrap();
    Follower::open(&tables, held, Some(&position))
        .unwrap()
        .check();
    db.client()
        .execute("SELECT pg_drop_replication_slot($1)", &[&slot])
        .unwrap();
}

#[test]
fn a_key_written_anew_is_followed() {
    let Some(db) = TestDatabase::new(
        "fr_anew",
        "CREATE TABLE t (id numeric PRIMARY KEY, n int); INSERT INTO t VALUES (1.0, 1), (2, 2)",
    ) else {
        return;
    };
    followed_query(
        &db,
        "d.t.{id, n}",
        &[
            "UPDATE t SET id = 1.00 WHERE n = 1",
            "UPDATE t SET n = 3 WHERE n = 1",
            "DELETE FROM t WHERE n = 3",
        ],
    );
}

#[test]
fn a_key_that_is_an_error_value_is_followed() {
    let Some(db) = TestDatabase::new(
        "fr_errkey",
        "CREATE TABLE t (d date PRIMARY KEY, n int); INSERT INTO t VALUES ('infinity', 1)",
    ) else {
        return;
    };
    followed_query(
        &db,
        "d.t.{n}",
        &[
            "INSERT INTO t VALUES ('-infinity', 2)",
            "UPDATE t SET n = 3 WHERE n = 1",
            "DELETE FROM t WHERE n = 3",
        ],
    );
}
