# Review: changes, logs, Postgres and kept tables

Code at b9ce02c. Every finding but the ones marked *by reading* has a failing test; the tests are in the
worktree `/home/user/wt/review` and copied at the end. Paths are under `rust/crates/`. The fixes are proposals:
none was built.

**Held up:** the laws (`then`, `inverse`, `diff`, associativity) over 150,000 seeds each, with nested moves and
places that trade; key order and round trips over 150,000 cases each; the first rows and the stream under
writers; `TRUNCATE` and refilling in one transaction; keys that change and are reused in one transaction; the
fence of a kept table (`nq_positions.n`), a killed commit in Postgres, and a connection lost between two commits
(the first `apply` fails with nothing written, the next reconnects); 45 column types, all but `box[]`.

## Critical: a replica differs from its original, or cannot be read

**1. Going on from a position more than 10,000 messages ahead of the slot never reads on, and says it is caught up.**
`nql-postgres/src/log/commits.rs:75`, `:124`, `:368`. Test `resume_far_behind_the_slot`.
A read is limited to `unconfirmed + 10,000` messages, and `unconfirmed` is empty after a restart. If the process ended
after its state was written and before `stored`, and what lies between holds 10,000 messages (one large
transaction does), each read gives only transactions already taken: `position` does not move, `further` is false, and `next`
returns `caught_up: true` for ever. Fix: in `setup::old_slot`, advance the slot to the given position (whoever gives
it has stored it); and in `read`, where `more` and nothing new came, double the limit and read again.

**2. A log with a descending sort cannot be read.** `nql/src/change/decode.rs:295` (`Check::value`), reached
from `Key::from_bytes`. Tests `descending_place`, `a_descending_sort_kept` (`sort(d, by: desc(id::int))` kept with `-o x.changes`:
"expected a key, found String"). `Reader::sequence` lets a part of a tuple be descending where the tuple is not; `Check`
does not, so every place a descending `sort` makes is refused. The existing test uses `join`, not `tuple`. Fix: in
the `STRUCT | LIST` arm, look at the raw byte: `END ^ outer` ends; otherwise set `flip` from the tag as `is_key`
does, read, and put `flip` back.

**3. A follower misreads a log whose writer was killed in the middle of a line and started again.**
`nql-changes/src/write.rs:323` (`set_len`), `nql/src/package/lines.rs:191`. Tests `torn_line_then_restart`,
`torn_parts_then_restart`. The writer cuts the torn tail and writes other bytes at the same offsets, while a follower has
the torn bytes in its buffer. If it looks again before the file is longer than what it read, it stops ("the file was truncated"). If it looks
after, it joins the old half to the new half: usually a JSON error, but where the cut falls in the changed part
it is silently wrong (the original holds 1, 3000, 4000 and the follower 1, 1000, 4000). Whole lines of a value in parts are cut the same way.
Fix: never cut. End the torn tail with a new line, then write a header that goes on with the stream
(`{"nql":1,"stream":same,"type":…,"next":n}`); a reader allows an unreadable line, or parts that stop, only where such a
header follows.

**4. Starting a second writer by mistake destroys the log of the first.** `nql-changes/src/write.rs:317-323`, `:395`, `:364`.
Test `a_second_writer_only_begins`. `begin` takes the message another process is writing for a torn end and cuts it. The first
writer goes on, reports success, and the log then holds NUL bytes where the cut was (it was opened with `File::create`,
not to append) and cannot be read; opened to append, it would lack its first parts without an error. `alone()` compares
lengths before a write only, and `send` then takes whatever length it finds. Fix: hold an exclusive lock on the file
(`File::try_lock`) from `begin` to `finish`, taken before `scan`; always open to append.

**5. Reading a log with `raw: true` stops early, without an error.** `nql-changes/src/read.rs:178`, `:305`. Test
`raw_stops_early`: 66 of 200 rows. `caught_up` is "no whole line in the buffer", which is also so at the end of each 64 KB
chunk. A message that only moves positions there ends the read. By reading: `--once` over a raw log
ends early for the same reason. Fix: `raw_rows` steps its cursor until `step()` gives None, and `caught_up` is said only after a read
that found the end of the file.

## High: following ends, or a wrong row goes

**6. An update that leaves a large value unchanged ends a followed query.** `nql/src/session/commits.rs:87`: "an update without
all fields". Test `session_unchanged_large_value`: `UPDATE t SET n = 2` where another column is TOASTed (over about 2 KB) and the replica
identity is the default. The query need not use the column. The package reports `unchanged` correctly; the session refuses it. Fix: where the
id stays, give `Change::Struct` with a `Set` for each field that was sent (over a row touched before in the commit, apply it to that row). Where the
key changed too, the old row is needed: take it from the source's value, which the view holds.

**7. An error value is worded differently in the first rows and in the stream.** `nql-postgres/src/log/text.rs:39-77`, `:132`
against `decode.rs:148-173`. Test `session_no_key_error_values`: a table without a key has a row with the date `infinity`; deleting it ends
the following with "a row that is not there is removed", since the message is part of the row's id. **This is also why
`every_type_reads_as_it_reads` fails**: 1b9bee1 (packages-spike) reworded `decode.rs` ("NaN is not a numeric") and puts the table
and column before it (`nql_sql::located`), and `log/` still says "the numeric NaN". Changing only the wording fixes neither fully: a plain read
says `every.n: NaN is not a numeric`, and the first rows of a feed do not. Fix: share the messages between `decode.rs` and `text.rs`, and apply `located` in
`Followed::row` and in `Snapshot::next`. The same applies to a key column with such a value.

**8. Rows that differ share an id.** `nql/src/session/commits.rs:149` and `Names::Fields` above it. NQL's keys are equal for 1.0 and 1.00, for `{}` and `{"a": null}`,
and for 0.0 and -0.0.
Without a key, "the last of the equal rows is the one that goes": from rows 1.0 and 1.00, deleting 1.0 leaves 1.0
(`session_no_key_equal_numbers`, `session_no_key_objects`). With a `jsonb` primary key, two rows become one and a row is lost
(`session_key_jsonb`). By reading, numeric keys of over 38 digits do the same: all are one error value. Fix: name such rows by exact bytes as well, a component after the
key with the value's written form where `Key::of(decode(key))` is not `identical` to it.

**9. A SQLite file cannot be read after its writer was killed.** `nql-sqlite/src/read.rs:609`. Test
`sqlite_read_after_a_killed_writer`: "attempt to write a readonly database". The killed commit leaves a journal, which only a
connection that may write can roll back; the file stays unreadable to `nq` until something writes to it. **This is
why `a_killed_apply_leaves_positions_and_rows_agreeing` fails now and then**: it passed 3 of 3 idle and failed under load; the open is as old as the package (2d66955), so the merge
only moved the timing. Fix: open without `SQLITE_OPEN_CREATE` but to read and write, with `PRAGMA query_only = ON`, and read-only where
that is not permitted.

**10. Views that start together fail on a new database.** `nql-postgres/src/log/setup.rs:70`, `:147`. Test
`several_start_together`: 3 of 30 opens failed with "publication 'nql' already exists". Each follower looks for the publication, then makes it.
Fix: take an advisory lock around look and make.

**11. A row with a long id cannot be kept in Postgres.** `nql-postgres/src/replica.rs:73`. Test `keep_rows_with_large_ids`: "index row
size 4024 exceeds btree version 4 maximum 2704". A row of a table without a key, a `distinct` element or a group's key is
its own id, so one long text ends the view, perhaps after days. Fix: hold ids over some length as a prefix and a SHA-256, made in `nql-sql` for both databases.

**12. Lines of a file that was truncated and grew again are skipped.** `nql/src/package/lines.rs:191`, `:111`. Test
`rv_truncated_and_regrown` (`nql-json/tests/feed.rs`): of three new rows two are lost, live and going on from a position. The length is looked at only when a
read gives nothing, and `start_at` asks only for a new line before the offset; log rotation by copying and truncating does this. Fix: keep the last
64 bytes before the place read to, read them again before each chunk, and put a hash of them in the position.

## Medium

**13. A transaction can be lost when an idle position moves on.** `nql-postgres/src/log/commits.rs:159`, `:107`. `skip_idle` sets the
position to the flushed place, which may be within a record: with `synchronous_commit = off` it was at the start of a page in 1,574 of 3,000
looks. A commit record that begins before that place is taken as given. Test `a_position_within_a_commit_record` shows the loss from such a position; that `skip_idle` meets it needs 16 MB
of other tables' changes and a commit over that boundary, which I did not produce. Fix: read `pg_current_wal_insert_lsn()`, always between
records, and move to it once the flushed place has passed it and a read after that is complete.

**14. A slot of another program is dropped.** `setup.rs:222`. Test `a_slot_of_another_program`: a `slot:` that names an idle
pgoutput slot of the database (Debezium's, a stopped subscriber's) is dropped and made anew, and that program's changes are gone. Every start without a position does it. Fix: drop only
a slot nq made; otherwise refuse. Which slots are nq's could be a row in a table or a required prefix: a decision for the owner.

**15. `box[]` is read wrongly from the stream.** `nql-postgres/src/log/text.rs:140`. Test `odd_types`. Its separator is `;`, the only built-in type where it is not
`,`. Fix: `split(inner, b';')` where the item is `Type::BOX`; `pg_type.typdelim` for others.

**16. A header names types that cannot be read back.** `nql-changes/src/types.rs:28`, `encode.rs:122`. Tests `enum_names` (an enum `"my mood"` or
`"Mood-1"` makes the whole log unreadable) and `type_values` (a type as a value with a field `a b`). Fix: quote the name where it is not words and dots; write type values with
`types::write`, not `to_string`.

## Low

**17. Deep values make a log unreadable.** `deep_values`: a change 300 objects deep takes 600 levels of JSON (`{"in":{…}}`) and the parser stops at 512, though a source may be 512 deep. Fix: write `set` from some depth, or a path.
**18. `key:` given to a table already kept is ignored.** `nql-sql/src/replica.rs:369`. `a_key_given_later`: two rows of one key are kept. Fix: compare the unique index in `look`.
**19. The table `nq_positions` can be kept.** `replica.rs:340` compares the names of columns with `POSITIONS`, not the table's. `the_table_of_positions`: the first write drops the table of
positions, the next fails; with `replace: true` the positions of all tables go. Fix: refuse the name.
**20. A message lost with the machine is not noticed.** `a_message_lost_after_it_was_read`: without `sync`, a follower may have read message n before a crash loses it; the writer goes on with another
message n of the same stream, and the follower goes on after it. Fix: a new stream id at each start of a writer, saying which it continues from which n (with 3).

## The tests

`nql-changes/src/tests/review.rs` (with `mod review;` in `mod.rs`):

```rust
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use nql::change::{diff, Held, Key, Rows};
use nql::package::prelude::*;
use nql::package::testing::read;
use nql::types::order::Order;
use nql::types::value::Object;
use nql_json::raw;

use super::{directory, object};
use crate::{decode, encode, package, types};

fn prim(n: &str) -> NqlType {
    primitive(&PrimitiveType::new(n))
}
fn named(name: &str) -> nql::package::Result<NqlType> {
    Ok(prim(name))
}
fn shape(ty: NqlType) -> Shape {
    Shape {
        ty,
        key: None,
        grows: false,
    }
}
fn at(n: i64) -> Value {
    object(&[("db", Value::Int(n))])
}
fn options(path: &Path) -> Options {
    Options::at(path.to_str().unwrap())
}
fn open(path: &Path, raw: bool) -> Source {
    package()
        .open(options(path).with("raw", raw), &Context::new(&named))
        .unwrap()
}
fn ints(items: &[i64]) -> Held {
    Held::List(Rows::from_keyed(items.iter().map(|n| {
        let k = Key::of_value(&Value::Int(*n));
        (k.clone(), k, Held::Value(Value::Int(*n)))
    })))
}
fn texts(items: &[(i64, String)]) -> Held {
    Held::List(Rows::from_keyed(items.iter().map(|(n, t)| {
        let k = Key::of_value(&Value::Int(*n));
        (k.clone(), k, Held::Value(Value::Text(t.as_str().into())))
    })))
}

/// Of a `sort` with a descending key: a tuple with a descending part.
#[test]
fn descending_place() {
    let part = Key::ordered(&Value::Int(3), &Order::Value, true);
    let key = Key::tuple(&[part, Key::index(1)]);
    assert!(Key::from_bytes(key.as_bytes()).is_some(), "from_bytes");
    let mut out = String::new();
    encode::key(&mut out, &key);
    let back =
        decode::key(&raw::parse(&out, "t", 1).unwrap()).unwrap_or_else(|e| panic!("{e}: {out}"));
    assert_eq!(back.as_bytes(), key.as_bytes());
}

#[test]
fn raw_stops_early() {
    let dir = directory("rv-raw");
    let mut bad = Vec::new();
    for pad in 0..40 {
        let path = dir.join(format!("{pad}.changes"));
        let mut r = package().keep(options(&path)).unwrap();
        r.begin(&shape(list(prim("text")))).unwrap();
        let mut rows = vec![];
        let mut last = texts(&rows);
        r.reset(&last, &at(0)).unwrap();
        for n in 1..400i64 {
            if n % 2 == 0 {
                r.apply(None, &at(n)).unwrap();
            } else {
                rows.push((n, "x".repeat(900 + pad)));
                let new = texts(&rows);
                r.apply(diff(&last, &new).as_ref(), &at(n)).unwrap();
                last = new;
            }
        }
        r.finish().unwrap();
        let got = read(&open(&path, true)).unwrap().len();
        if got != rows.len() {
            bad.push((pad, got, rows.len()));
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

fn follow(source: &Source) -> Box<dyn Commits> {
    let feed = source.reader.feed().unwrap();
    let w = Wanted {
        table: feed.table.clone(),
        fields: None,
    };
    feed.log.open(&[w], None, &Run::new()).unwrap()
}

/// A follower that has read the parts of a value whose writer was killed.
#[test]
fn torn_parts_then_restart() {
    let path = directory("rv-parts").join("x.changes");
    let mut r = package().keep(options(&path)).unwrap();
    r.begin(&shape(list(prim("int")))).unwrap();
    r.reset(&ints(&[1]), &at(0)).unwrap();
    let whole = std::fs::read(&path).unwrap();
    let old: Vec<i64> = (0..2500).collect();
    r.reset(&ints(&old), &at(1)).unwrap();
    r.finish().unwrap();
    // Killed after the first part of message 1.
    let all = std::fs::read(&path).unwrap();
    let part = all[whole.len()..].iter().position(|b| *b == b'\n').unwrap() + 1;
    std::fs::write(&path, &all[..whole.len() + part]).unwrap();
    let source = open(&path, false);
    let mut f = follow(&source);
    let mut value = None;
    let mut take = |f: &mut Box<dyn Commits>| -> Result<Option<Held>> {
        for _ in 0..5 {
            for (_, c) in f.next(Duration::from_millis(5))?.changes {
                let TableChange::Change(c) = c else { panic!() };
                value = Some(match c {
                    nql::change::Change::Set(v) => v,
                    c => nql::change::apply(value.as_ref().unwrap(), &c).unwrap(),
                });
            }
        }
        Ok(value.clone())
    };
    take(&mut f).unwrap();
    // The writer starts again, with other rows by now: the first thousand are gone.
    let mut r = package().keep(options(&path)).unwrap();
    r.begin(&shape(list(prim("int")))).unwrap();
    let new: Vec<i64> = (5000..7500).collect();
    r.reset(&ints(&new), &at(2)).unwrap();
    r.finish().unwrap();
    let got = take(&mut f);
    match got {
        Err(e) => panic!("the follower fails: {e}"),
        Ok(v) => assert_eq!(v, Some(ints(&new))),
    }
}

/// One line torn, then another written over it.
#[test]
fn torn_line_then_restart() {
    let mut silent = Vec::new();
    for keep_bytes in 1..70 {
        let path = directory("rv-line").join("x.changes");
        let mut r = package().keep(options(&path)).unwrap();
        r.begin(&shape(list(prim("int")))).unwrap();
        r.reset(&ints(&[1]), &at(0)).unwrap();
        let whole = std::fs::read(&path).unwrap();
        r.apply(diff(&ints(&[1]), &ints(&[1, 1000, 2000])).as_ref(), &at(1))
            .unwrap();
        r.finish().unwrap();
        let all = std::fs::read(&path).unwrap();
        if whole.len() + keep_bytes >= all.len() {
            break;
        }
        std::fs::write(&path, &all[..whole.len() + keep_bytes]).unwrap();
        let source = open(&path, false);
        let mut f = follow(&source);
        let first = f.next(Duration::from_millis(1)).unwrap();
        let (_, TableChange::Change(nql::change::Change::Set(mut v))) = first.changes[0].clone()
        else {
            panic!()
        };
        let mut r = package().keep(options(&path)).unwrap();
        r.begin(&shape(list(prim("int")))).unwrap();
        r.apply(diff(&ints(&[1]), &ints(&[1, 3000, 4000])).as_ref(), &at(1))
            .unwrap();
        r.finish().unwrap();
        let result = f.next(Duration::from_millis(5)).map(|c| {
            for (_, c) in c.changes {
                let TableChange::Change(c) = c else { panic!() };
                v = nql::change::apply(&v, &c).unwrap();
            }
            v
        });
        match result {
            Ok(v) if v == ints(&[1, 3000, 4000]) => {}
            other => silent.push((keep_bytes, format!("{other:?}"))),
        }
    }
    assert!(silent.is_empty(), "{silent:#?}");
}

/// Another process looks at the log while this one writes a large value.
#[test]
fn a_second_writer_only_begins() {
    let path = directory("rv-two").join("x.changes");
    let mut a = package().keep(options(&path)).unwrap();
    a.begin(&shape(list(prim("int")))).unwrap();
    a.reset(&ints(&[1]), &at(0)).unwrap();
    let rows: Vec<i64> = (0..300_000).collect();
    let value = ints(&rows);
    let writer = std::thread::spawn({
        let value = value.clone();
        move || a.reset(&value, &at(1)).map(|()| a)
    });
    std::thread::sleep(Duration::from_millis(60));
    let mut b = package().keep(options(&path)).unwrap();
    let begun = b.begin(&shape(list(prim("int"))));
    let done = !writer.is_finished();
    let wrote = writer.join().unwrap().map(|_| ());
    let got = read(&open(&path, false)).map(|r| r.len());
    assert!(
        wrote.is_err() || got == Ok(rows.len()),
        "first writer: {wrote:?}, second began: {begun:?} (in the middle: {done}), the log holds {got:?} rows of {}",
        rows.len()
    );
}

#[test]
fn deep_values() {
    let nest = |leaf: i64, depth: usize| {
        (0..depth).fold(Value::Int(leaf), |v, _| {
            Value::Object(Arc::new(Object::from_pairs([("k", v)])))
        })
    };
    for depth in [100, 200, 300, 500, 511] {
        let path = directory("rv-deep").join("x.changes");
        let mut r = package().keep(options(&path)).unwrap();
        r.begin(&shape(prim("dynamic"))).unwrap();
        let (a, b) = (Held::Value(nest(1, depth)), Held::Value(nest(2, depth)));
        r.reset(&a, &at(0)).unwrap();
        r.apply(diff(&a, &b).as_ref(), &at(1)).unwrap();
        r.finish().unwrap();
        read(&open(&path, false)).unwrap_or_else(|e| panic!("depth {depth}: {}", &e.0));
    }
}

#[test]
fn type_values() {
    let ty = NqlType::structure(
        vec![
            field("a b", prim("int")),
            field("q\"", optional(list(prim("text")))),
        ],
        false,
    );
    let v = Value::Type(Arc::new(types::type_value(&ty)));
    let mut out = String::new();
    encode::dynamic(&mut out, &v);
    let back = decode::dynamic(&raw::parse(&out, "t", 1).unwrap())
        .unwrap_or_else(|e| panic!("{e}: {out}"));
    assert_eq!(back, v);
}

/// The machine stops: the last message was read by a follower and is lost.
#[test]
fn a_message_lost_after_it_was_read() {
    let path = directory("rv-lost").join("x.changes");
    let mut r = package().keep(options(&path)).unwrap();
    r.begin(&shape(list(prim("int")))).unwrap();
    r.reset(&ints(&[1]), &at(0)).unwrap();
    let before = std::fs::read(&path).unwrap();
    r.apply(diff(&ints(&[1]), &ints(&[1, 2])).as_ref(), &at(1))
        .unwrap();
    r.finish().unwrap();
    let source = open(&path, false);
    let position = follow(&source)
        .next(Duration::ZERO)
        .unwrap()
        .position
        .unwrap();
    std::fs::write(&path, &before).unwrap();
    let mut r = package().keep(options(&path)).unwrap();
    r.begin(&shape(list(prim("int")))).unwrap();
    r.apply(diff(&ints(&[1]), &ints(&[1, 3])).as_ref(), &at(2))
        .unwrap();
    r.finish().unwrap();
    let feed = source.reader.feed().unwrap();
    let w = Wanted {
        table: feed.table.clone(),
        fields: None,
    };
    let mut f = feed.log.open(&[w], Some(&position), &Run::new()).unwrap();
    let next = f.next(Duration::from_millis(1));
    assert!(
        next.is_err(),
        "goes on as if it had this message 1: {next:?}"
    );
}

/// `sort` with a descending key kept as a log.
#[test]
fn a_descending_sort_kept() {
    use nql::session::Session;
    let dir = directory("rv-sort");
    let input = dir.join("in.ndjson");
    std::fs::write(&input, "{\"id\":3}\n{\"id\":1}\n{\"id\":2}\n").unwrap();
    let mut s = Session::new().with(nql_json::package());
    s.open("d", "json", Options::at(input.to_str().unwrap()))
        .unwrap();
    for query in ["sort(d, by: desc(id::int))"] {
        let p = s.prepare(query).unwrap_or_else(|e| panic!("{}", e.message));
        let mut f = p.follow(Run::new()).unwrap();
        let path = dir.join("out.changes");
        let mut r = package().keep(options(&path)).unwrap();
        r.begin(f.shape()).unwrap();
        loop {
            let m = f.next(Duration::from_millis(50)).unwrap();
            if let Some(nql::change::Change::Set(v)) = &m.change {
                r.reset(v, &at(0)).unwrap();
                break;
            }
        }
        r.finish().unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let got = read(&open(&path, false)).unwrap_or_else(|e| panic!("{e}\n{text}"));
        assert_eq!(got.len(), 3);
    }
}

#[test]
fn enum_names() {
    let mut bad = Vec::new();
    for name in ["my mood", "Mood-1", "a\"b"] {
        let mood = PrimitiveType::of_package(
            "postgres",
            name,
            Domain::OneOf(vec!["a".into()].into()),
            Storage::Utf8,
        );
        let ty = list(primitive(&mood));
        if types::read(&types::write(&ty), &named).ok() != Some(ty) {
            bad.push(name);
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}
```

`nql-postgres/tests/streamrev.rs` (needs `NQL_TEST_POSTGRES`):

```rust
mod support;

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

#[test]
fn resume_far_behind_the_slot() {
    let Some(db) = TestDatabase::new("srv_resume", "CREATE TABLE t (id int PRIMARY KEY);") else {
        return;
    };
    let slot = format!("srv_resume_{}", std::process::id());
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
fn session_unchanged_large_value() {
    let Some(db) = TestDatabase::new("srv_toast", "CREATE TABLE t (id int PRIMARY KEY, n int, big text);
        ALTER TABLE t ALTER big SET STORAGE EXTERNAL; INSERT INTO t VALUES (1, 1, repeat('x', 5000));") else { return };
    followed_query(&db, "d.t.{id, n}", &["UPDATE t SET n = 2"]);
}

#[test]
fn session_truncate_and_fill() {
    let Some(db) = TestDatabase::new(
        "srv_trunc",
        "CREATE TABLE t (id int PRIMARY KEY, n int); INSERT INTO t VALUES (1,1),(2,2)",
    ) else {
        return;
    };
    followed_query(&db, "d.t.{id, n}", &[
        "BEGIN; INSERT INTO t VALUES (3,3); TRUNCATE t; INSERT INTO t VALUES (2,5); UPDATE t SET id = 9; COMMIT",
        "BEGIN; UPDATE t SET id = 10; INSERT INTO t VALUES (9, 1); DELETE FROM t WHERE id = 10; COMMIT",
        "TRUNCATE t",
    ]);
}

#[test]
fn session_no_key_equal_numbers() {
    let Some(db) = TestDatabase::new("srv_equal", "CREATE TABLE t (n numeric); ALTER TABLE t REPLICA IDENTITY FULL; INSERT INTO t VALUES (1.0), (1.00)") else { return };
    followed_query(&db, "d.t", &["DELETE FROM t WHERE n::text = '1.0'"]);
}

#[test]
fn session_no_key_objects() {
    let Some(db) = TestDatabase::new("srv_obj", "CREATE TABLE t (j jsonb); ALTER TABLE t REPLICA IDENTITY FULL; INSERT INTO t VALUES ('{}'), ('{\"a\":null}')") else { return };
    followed_query(&db, "d.t", &["DELETE FROM t WHERE j::text = '{}'"]);
}

#[test]
fn session_no_key_error_values() {
    let Some(db) = TestDatabase::new("srv_err", "CREATE TABLE t (d date, n int); ALTER TABLE t REPLICA IDENTITY FULL; INSERT INTO t VALUES ('infinity', 1), ('2020-01-01', 2)") else { return };
    followed_query(&db, "d.t.{n}", &["DELETE FROM t WHERE n = 1"]);
}

#[test]
fn session_key_jsonb() {
    let Some(db) = TestDatabase::new("srv_kj", "CREATE TABLE t (j jsonb PRIMARY KEY, n int)")
    else {
        return;
    };
    followed_query(
        &db,
        "d.t.{n}",
        &["INSERT INTO t VALUES ('{}', 1), ('{\"a\":null}', 2)"],
    );
}

#[test]
fn odd_types() {
    let Some(db) = TestDatabase::new(
        "srv_types",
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
    for (n, row) in [
        ("bxs", "'{(1,1),(0,0);(2.5,2),(1,1)}'"), ("bx", "'(1,1),(0,0.1)'"), ("ch", "'x'"), ("nm", "'ab c'"), ("o", "4000000000"),
        ("ttz", "'01:02:03+05'"), ("bt", "B'10101'"), ("vb", "B'1'"), ("v", "'a:1 b'"), ("q", "'a & b'"), ("iv", "'1 2'"), ("ov", "'1 2'"), ("l", "'0/16'"),
        ("rc", "'pg_class'"), ("h", "'a=>\"x\\\"y\", b=>NULL'"), ("hs", "ARRAY['a=>1, b=>\"q,r\"'::hstore]"), ("dint", "'{1,2}'"), ("ddn", "1.5"), ("ddns", "'{1.5,NULL}'"),
        ("dp", "ROW(1,'x\"y')"), ("dps", "ARRAY[ROW(1,'x,y')::dpt]"),
        ("ot", r#"ROW(ROW(1,'q"\,)(')::pt, ARRAY[ROW(2,NULL)::pt, ROW(NULL,'')::pt, ROW(NULL,NULL)::pt], '(1,1),(0,0)', '10.0.0.1', '{"a":"b\"c"}', '\x00ff')"#),
        ("ots", r#"ARRAY[ROW(ROW(1,'q"\,)(')::pt, ARRAY[ROW(2,E'a\nb')::pt], '(1,1),(0,0)', '::1/64', '["x"]', '\x5c')::outerr, NULL]"#),
        ("ivs", "'{1 day,2 mons}'"), ("ms", "'{1.5,\"$1,000.00\"}'"), ("ranges", "'{\"[1,3)\",empty}'"), ("mr", "'{[1,3),[5,9)}'"), ("ds", "'[2020-01-01,)'"),
        ("us", "'{12345678-9abc-def0-1234-56789abcdef0}'"), ("js", "ARRAY['{\"a\":[1,\"x,y\"]}'::jsonb,'null']"), ("jns", "ARRAY['{\"a\" : 1.0}'::json]"),
        ("mm", "'a b'"), ("mms", "'{\"a b\",c}'"), ("fs", "'{0.1,NaN,-Infinity}'"), ("fd", "'{0.1,1e-300,-0}'"), ("pth", "'[(0,0),(1,1)]'"),
        ("tzs", "'{\"2020-01-01 00:00:00.5+03\",\"0044-01-01 00:00:00 BC\"}'"), ("tss", "'{\"12020-01-01 00:00:00.5\"}'"), ("nms", "'{\"a b\",c}'"), ("chs", "'{a,\" \"}'"),
        ("chp", "'a'"), ("mac", "'08:00:2b:01:02:03'"), ("x", "ARRAY['<a b=\"1\"/>'::xml]"), ("n0", "12345"), ("bits", "'{101,111}'"), ("nm", "''"), ("ch", "''"), ("vb", "B''"), ("ts", ""),
    ].iter().enumerate().filter(|(_, r)| !r.1.is_empty()).map(|(i, r)| (i, r)) {
        let sql = format!("INSERT INTO t (id, {}) VALUES ({n}, {})", row.0, row.1);
        db.client().batch_execute(&sql).unwrap_or_else(|e| panic!("{sql}: {e:?}"));
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f.check()));
        
        db.client().batch_execute("TRUNCATE t").unwrap();
        let r2 = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f.check()));
        assert!(r2.is_ok(), "stuck after {sql}");
        assert!(r.is_ok(), "{sql}");
    }
}

#[test]
fn keep_rows_with_large_ids() {
    let Some(db) = TestDatabase::new("srv_large", "") else {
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
    let at = Value::Object(std::sync::Arc::new(nql::types::value::Object::default()));
    r.reset(&Held::List(Rows::from_keyed([])), &at).unwrap();
    let change = diff(&Held::List(Rows::from_keyed([])), &held);
    r.apply(change.as_ref(), &at).unwrap();
}

/// The views of one `nq run` start together.
#[test]
fn several_start_together() {
    let Some(db) = TestDatabase::new(
        "srv_race",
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
fn a_slot_of_another_program() {
    let Some(db) = TestDatabase::new("srv_slot", "CREATE TABLE t (id int PRIMARY KEY)") else {
        return;
    };
    let slot = format!("srv_theirs_{}", std::process::id());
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
        .map(|c| drop(c));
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

/// The position is within the record of a commit, as the flushed place may be.
#[test]
fn a_position_within_a_commit_record() {
    let Some(db) = TestDatabase::new("srv_mid", "CREATE TABLE t (id int PRIMARY KEY)") else {
        return;
    };
    let slot = format!("srv_mid_{}", std::process::id());
    let source = open_with(&db, &[("slot", &slot)]);
    let tables = [Followed::new(table(&source, "t"))];
    let mut f = Follower::new(&tables);
    f.check();
    let held = f.held.clone();
    db.client()
        .batch_execute("INSERT INTO t VALUES (1)")
        .unwrap();
    drop(f);
    let begin: Vec<u8> = db.client().query_one("SELECT data FROM pg_logical_slot_peek_binary_changes($1, NULL, NULL, 'proto_version', '1', 'publication_names', 'nql') WHERE get_byte(data, 0) = 66", &[&slot]).unwrap().get(0);
    let commit = u64::from_be_bytes(begin[1..9].try_into().unwrap()) + 8;
    let lsn = format!("{:X}/{:X}", commit >> 32, commit & 0xffff_ffff);
    let position = Value::Object(std::sync::Arc::new(nql::types::value::Object::from_pairs(
        [("lsn", Value::Text(lsn.into()))],
    )));
    let mut f = Follower::open(&tables, held, Some(&position)).unwrap();
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f.check()));
    drop(f);
    db.client()
        .execute("SELECT pg_drop_replication_slot($1)", &[&slot])
        .unwrap();
    assert!(r.is_ok(), "the transaction is lost");
}
```

`nql-sql/tests/streamrev.rs`:

```rust
use nql::change::{Held, Key, Rows};
use nql::package::prelude::*;
use std::sync::Arc;

#[allow(dead_code)]
#[path = "support/kept.rs"]
mod kept;
use kept::Db;

fn at(n: i64) -> Positions {
    Value::Object(Arc::new(nql::types::value::Object::from_pairs([(
        "log",
        Value::Int(n),
    )])))
}
fn shape(key: &[&str]) -> Shape {
    let fields = vec![field("id", primitive(&PrimitiveType::new("int")))];
    let _ = key;
    Shape {
        ty: list(record("r", fields).ty()),
        key: None,
        grows: false,
    }
}
fn rows(ids: &[(i64, i64)]) -> Held {
    let ty = shape(&[]).ty;
    let item = &ty.kind.as_list().unwrap().item;
    Held::List(Rows::from_keyed(ids.iter().map(|(k, v)| {
        let key = Key::of_value(&Value::Int(*k));
        (
            key.clone(),
            key,
            Held::new(Value::Struct(vec![Value::Int(*v)]), item),
        )
    })))
}

/// A writer killed in the middle of a commit leaves its journal, which a reader has to roll back.
#[test]
fn sqlite_read_after_a_killed_writer() {
    let db = Db::sqlite("rv_hot");
    let mut c = rusqlite::Connection::open(&db.location).unwrap();
    c.execute_batch("CREATE TABLE t (id INTEGER, x TEXT); WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i < 5000) INSERT INTO t SELECT i, hex(randomblob(50)) FROM n; PRAGMA cache_size = 5;").unwrap();
    let t = c.transaction().unwrap();
    t.execute("UPDATE t SET x = 'new'", []).unwrap();
    // As the files are when the process is killed now.
    let copy = Db::sqlite("rv_hot_copy");
    std::fs::copy(&db.location, &copy.location).unwrap();
    std::fs::copy(
        format!("{}-journal", db.location),
        format!("{}-journal", copy.location),
    )
    .unwrap();
    t.rollback().unwrap();
    let source = nql_sqlite::package().open(Options::at(&copy.location), &Context::none());
    let error = source.err().map(|e| e.0);
    let _ = std::fs::remove_file(format!("{}-journal", copy.location));
    assert_eq!(error, None);
}

#[test]
fn a_key_given_later() {
    for db in Db::both("rv_key") {
        let mut r = db.replica("t", &[]);
        r.begin(&shape(&[])).unwrap();
        r.reset(&rows(&[(1, 1)]), &at(0)).unwrap();
        let mut r = db.replica("t", &[("key", serde_json::json!(["id"]))]);
        let begun = r.begin(&shape(&[]));
        let twice = r.reset(&rows(&[(1, 7), (2, 7)]), &at(1));
        assert!(
            begun.is_err() || twice.is_err(),
            "two rows of one key are kept"
        );
    }
}

#[test]
fn the_table_of_positions() {
    for db in Db::both("rv_pos") {
        let mut r = db.replica("nq_positions", &[]);
        let a = r.begin(&shape(&[])).err().map(|e| e.0);
        let b = r.reset(&rows(&[(1, 1)]), &at(0)).err().map(|e| e.0);
        let c = r.reset(&rows(&[(1, 2)]), &at(1)).err().map(|e| e.0);
        assert!(a.is_some(), "{a:?} {b:?} {c:?}");
    }
}
```

Added to `nql-json/tests/feed.rs`:

```rust
/// Rotated by copying and truncating: the file is shorter for a moment, and longer again when it is
/// looked at.
#[test]
fn rv_truncated_and_regrown() {
    let path = file("rv-regrown");
    append(&path, "{\"id\":1}\n{\"id\":2}\n");
    let source = open(&path, Some("list(row)"));
    let mut commits = follow(&source, None).unwrap();
    let (_, position) = next(&mut *commits);
    std::fs::write(&path, "").unwrap();
    append(&path, "{\"id\":3}\n{\"id\":4}\n{\"id\":5}\n");
    let live = commits.next(SOON).map(|c| c.changes);
    let resumed = follow(&source, Some(&position))
        .and_then(|mut c| c.next(SOON))
        .map(|c| c.changes);
    assert!(
        live.is_err() && resumed.is_err(),
        "rows 3 and 4 are lost: {live:?}\nresumed: {resumed:?}"
    );
}
```
