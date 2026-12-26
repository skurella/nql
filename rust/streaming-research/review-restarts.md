# Review: state, places and restarts

Of `streaming-spike` at 3d918d2. What is under Critical, High and Medium failed in a test or a script here, unless it says that it was read from
the code; the tests and scripts are at the end. A patch for 1, 3 and 4 is there too: with it their tests pass, `tests/restarting.rs` passes, and 910 random runs
(`anything`) find nothing.

**Held up:** kills at any point of a commit, in recovery too; `every:` with commits pending; an error in the result while saving;
`--once`; the tables of the rules, the bulk path and errors that come and go (13 queries, rows that change and rows that only come); another
working directory and `--config`; a second process; places that were removed, cut short or emptied (refused with a clear message);
a changed `on:` of a link, a changed named query; a slot over a restart of the server. The final rows were run by hand only.

## Critical

**1. Rows are lost for good when a run ends while commits are being gathered: Ctrl-C, a source that fails, a step that fails.**
`nql/src/session/follow.rs:572`, `:589`, `:644`; `kept.rs:509` (`commit`); `nq/src/keep.rs:325-331`.
`hear` moves `log.position` on as each commit is taken, while the changes wait in a local list. `next` then returns early (`commit?`,
or `is_cancelled` at the top of the loop) and drops them. `nq` calls `finish`, which saves `following.positions()`: positions past rows
the view never got. `stored` is called with them too, so a slot may forget the rows. Only where something is held back by
`every:`; otherwise `finish` has nothing to write. The next start says "up to date".
- `interrupt.sh`: some 30 Ctrl-Cs while rows come, `every: 500ms`. Four of nine runs (two of them of a group into SQLite) lost 135 to 345 rows; with the patch, none of six.
- `a_source_that_fails_loses_what_the_other_gave`, `a_log_that_fails_loses_what_it_gave_before`: every time.
- `a_step_that_fails_is_not_saved`: where `View::step` fails, the half-made step is saved with the positions after it. The
  next start passes over the change that failed, in silence, and over all else in that step.

*Fix (patch):* a position moves on only when `view.step` has returned `Ok`. A commit that is an error, or a cancelled run, ends the
gathering: what came before is a step, and the error is given at the next call. After a failed step nothing is saved.
`tests/restart*.rs` only use SIGKILL: add SIGINT, and a source that fails.

## High

**2. A state goes on under another plan: a link that leads to another table.** `nql/src/plan/format.rs:310` (`target "person"` says the
link's name only), `nq/src/state.rs:193` (`source_facts` takes the names in the query, not the `to:` of the links it uses).
`link.sh`: `to: shop.people` becomes `to: shop.archived`, of the same type. The run goes on, and the table holds `(1, ann)` from
the old one and `(2, OLD2)` from the new one. With files it is refused only because the bytes before the position differ. So
too, by the code, a changed option (`unique`, `lateness`) of a source that only a link leads to is not noticed.
*Fix:* add to the facts, for each link used, its `to`, `on` and `one`, and the options of the source it leads to.

**3. After a restart, a view into a file written whole dies when an error comes soon after a good change.** `kept.rs:521-586`. Test
`a_whole_file_after_a_restart_with_an_error`: "a change before the value". The place has not been given the whole value yet, `failing`
prevents that, and the buffered change is applied to nothing. The same path serves JSON, CSV and Parquet files and tables with nested columns.
*Fix (patch):* while such a place has no value, give nothing.

**4. A first run, or `--rebuild`, over a place that holds something cannot go on if it is killed between the state and the place.**
`kept.rs:407`, `:549`. Tests `a_rebuild_that_is_killed_goes_on`, `a_first_state_over_an_old_place_that_is_killed_goes_on`: "the place is not where
the state left it: it was changed or replaced", which is untrue. Nothing is lost, but the view stays down until `--rebuild`.
*Fix (patch):* `before` of the first change is what `begin` found.

**5. A place or a source that fails once ends its view, and little says so.** `kept.rs:500` (`broken`), `nq/src/views.rs:252-275`.
- `postgres.sh`: the server restarts. `from: reading the changes: connection closed`, `into: … terminating connection due to administrator
  command`; `nq run` goes on for the other views and never tries these again.
- `locked.sh`: another program holds the SQLite file for more than 10 s: "database is locked", and the view is over.
- `large.sh`: nq does it to itself. The first 5,000,000 rows of one view lock the file for longer than the 10 s that the other view
  of the same file waits (`nql-sqlite/src/replica.rs:289`). A state in one database (`state: state.db`) shares a file in the same way.

The message is that of the failure alone, not that the view has stopped. `nq status` shows only a growing "behind", and the exit code comes when all the others end.
*Fix:* start such a view again from its state, after 1 s, 2 s, up to a minute, saying so; the protocol already
makes that safe. Refusals (another query, a place elsewhere) stay final. Until then: "stopped", and `nq run` ends with an
error so that a supervisor sees it.

**6. An error that can never go leaves the view running and writing nothing, while its state grows.** `Following::errors_stay` is not used
anywhere; `STREAMING_ENGINE.md` section 8 says such an error ends the view, naming the row. `stays.sh`: `orders.{id, x: 100 / total}` over a file with one
`total` of 0. "division by zero" is said once, without the row. No later row reaches the place, after a restart either. `result.pending`
is one entry, written whole at each commit: about 4 MB after 300,000 small rows. `nq status` does not mention the error.
*Fix:* end the view where `errors_stay()`, with the row's source and position; say the error in `nq status`; store `pending` by entry.

**7. Two views into one file, or a view into its own source, are not noticed, and rows are destroyed.** `nq/src/views.rs:170` (`kept_at` compares
the text), `config.rs` (`resolve`). `same_place.sh`:
- `to: out.ndjson`, `to: /abs/out.ndjson` and `to: sub/../out.ndjson` are all kept in one file; all three say "up to date" and the file has one's rows.
- `?table=t` and `?table=T` of one SQLite file are one table; whichever view starts last drops the other's.
- `to: orders.ndjson`, where `orders` reads that file: the source is replaced by the result.

*Fix:* claim the canonical path (of the parent, where the file is not there yet) and a lower-case table in SQLite; refuse a place that is the
file of a source the view reads.

## Medium

**8. Passwords are shown and stored.** `nq/src/views.rs:184`, `:219`, `status.rs:23`, `nql/src/package/options.rs:151`.
- `passwords.sh`: "views 'a' and 'b' both take the table t of postgres://me:hunter2@localhost:1/db". `report` prints without the `redact` that `main` uses.
- `no_password_in_a_fact`: `redact` does not know `"sasl.password":"…"`, the Kafka package's own way to give one. Written in
  `nq.yaml` without `${…}`, it goes into the state's file in plain text, and a changed one is refused with the message "was `…` and is `…`". Read from the code: no broker was used.

*Fix:* `redact` in `report` and in `status`; in `source_facts`, leave out the values of `config` whose names hold `password`, `secret` or `key`, or hash them.

**9. The same query is refused over its spelling.** `session/identity.rs:21`, `nq/src/state.rs:217`. A second space, a new line at the end or a pair of
parentheses (`a_space_is_no_other_query`); options in another order, a space in a `type:` (`spelling.sh`); with `--follow --state`, the
same file named from another directory. `--rebuild` then reads everything again, which a topic or a slot may no longer have.
*Fix:* the plan already says what the query is, so compare the query's syntax tree or drop the fact and keep the text for the message; sort the options; types by
`type_syntax`; absolute paths.

**10. Nothing in the state says which version of the rules wrote it.** `kept.rs:126` (`Meta::write`). A rule that keeps something else under the same
table name and plan text loads an old state as its own. Read from the code, not tested. *Fix:* a number in the meta entry, raised with any change of what a rule keeps.

## Low

**11.** A stop while a file is written leaves `.v.json.PID-1.tmp` beside it, as large as the file; nothing removes it, and each kill adds one (`temporary.sh`). Fix: under the lock, `begin` removes those of its own target.
**12.** Ctrl-C does not end a view whose source is a named pipe without a writer (`nql/src/package/lines.rs:66` opens it on the view's thread), nor one whose place waits for a lock (Postgres, `LOCK TABLE`; no
message after 11 s either). A second Ctrl-C does. Fix: open on the log's thread; `lock_timeout`; say that a place is slow.
**13.** Rows deleted from a kept table by hand: "a change of a row that is not there", at each start, without the hint at `--rebuild` that other refusals have (`nq/src/keep.rs:316`).
**14.** A line added by hand to an appended file is cut off at the next start without a word (`nql-json/src/keep.rs:137`). What a stop left behind is a prefix of the kept change; anything else could be refused.
**15.** A CSV source without a `type:` is refused once later rows change the inferred type, so a restart needs `--rebuild` where a file merely grew. The message is clear; `nq run` could ask for a `type:` where there is a state.

## The patch for 1, 3 and 4

```diff
diff --git a/rust/crates/nql/src/session/follow.rs b/rust/crates/nql/src/session/follow.rs
index 6ab7d4d..7aab7c2 100644
--- a/rust/crates/nql/src/session/follow.rs
+++ b/rust/crates/nql/src/session/follow.rs
@@ -68,6 +68,8 @@ struct Heard {
     /// The sources of its tables, in the order it was opened for them.
     tables: Vec<usize>,
     position: Option<Value>,
+    /// Where its thread was heard to be: `position` once a step took it.
+    heard: Option<Value>,
     watermark: Option<Timestamp>,
     caught_up: bool,
     ended: bool,
@@ -178,6 +180,8 @@ pub struct Following {
     time: Option<Timestamp>,
     /// What the logs gave to be kept, by their names, not yet taken.
     remembered: Vec<(String, Value, Option<Value>)>,
+    failed: Option<Error>,
+    pub(super) step_failed: bool,
     /// Whether what the logs give to be kept is kept.
     keeps: bool,
 }
@@ -464,6 +468,7 @@ impl Prepared {
             heard.push(Heard {
                 name,
                 tables,
+                heard: position.clone(),
                 position,
                 watermark: None,
                 caught_up: false,
@@ -498,6 +503,8 @@ impl Prepared {
             resumed: resume.is_some(),
             time: None,
             remembered: Vec::new(),
+            failed: None,
+            step_failed: false,
             keeps: reader_keeps,
         })
     }
@@ -568,8 +575,14 @@ impl Following {
         let until = Instant::now() + wait;
         let mut changes = Vec::new();
         let (mut taken, mut rows) = (0, 0);
+        if let Some(error) = self.failed.take() {
+            return Err(error);
+        }
         while taken < STEP && rows < ROWS {
             if self.run.is_cancelled() {
+                if taken > 0 {
+                    break;
+                }
                 return Err(Error::from(PackageError::cancelled()));
             }
             // Waits only while there is nothing to make a step of.
@@ -585,8 +598,15 @@ impl Following {
             };
             match next {
                 Ok((log, commit)) => {
+                    let (commit, watermark, remembered) = match commit {
+                        Ok(commit) => commit,
+                        Err(error) if taken == 0 => return Err(error.into()),
+                        Err(error) => {
+                            self.failed = Some(error.into());
+                            break;
+                        }
+                    };
                     taken += 1;
-                    let (commit, watermark, remembered) = commit?;
                     let name = &self.logs[log].name;
                     let remembered = remembered.into_iter().filter(|_| self.keeps);
                     self.remembered
@@ -641,11 +661,17 @@ impl Following {
         log.ended = commit.ended;
         log.started |= commit.ended || (commit.caught_up && commit.position.is_some());
         if commit.position.is_some() {
-            log.position = commit.position;
+            log.heard = commit.position;
         }
         Ok(())
     }
 
+    fn took(&mut self) {
+        for log in &mut self.logs {
+            log.position = log.heard.clone();
+        }
+    }
+
     /// How far the watermarks of the logs have come together.
     fn passed(&self) -> Passed {
         let mut open = self.logs.iter().filter(|log| !log.ended).peekable();
@@ -709,6 +735,7 @@ impl Following {
                 });
             }
             self.started = true;
+            self.took();
             let change = Some(Change::Set(self.view.value()));
             return Ok(self.moved(change, ended, caught_up, watermark, None));
         }
@@ -741,7 +768,10 @@ impl Following {
                 ..Moved::default()
             });
         }
+        self.step_failed = true;
         let stepped = self.view.step(changes, self.passed())?;
+        self.step_failed = false;
+        self.took();
         let error = stepped.error.map(Error::from);
         let mut moved = self.moved(stepped.change, ended, caught_up, watermark, error);
         moved.rows = stepped.rows;
diff --git a/rust/crates/nql/src/session/kept.rs b/rust/crates/nql/src/session/kept.rs
index bf68d4c..51889de 100644
--- a/rust/crates/nql/src/session/kept.rs
+++ b/rust/crates/nql/src/session/kept.rs
@@ -258,6 +258,8 @@ pub struct Kept {
     time: Option<Timestamp>,
     /// A commit failed part of the way: nothing more is written.
     broken: bool,
+    /// What the place was at, until it is given something.
+    found: Option<Positions>,
 }
 
 impl Prepared {
@@ -312,6 +314,7 @@ impl Prepared {
                 positioned,
                 ready: false,
                 broken: false,
+                found: None,
                 time: None,
             });
         };
@@ -434,6 +437,7 @@ impl Prepared {
             positioned,
             ready,
             broken: false,
+            found: at,
             time: None,
         })
     }
@@ -448,7 +452,10 @@ impl Kept {
 
     /// Takes a step, and writes what is due.
     pub fn next(&mut self, wait: Duration) -> Result<Moved, Error> {
-        let moved = self.following.next(wait)?;
+        let moved = self.following.next(wait);
+        // A step that failed is half made.
+        self.broken |= moved.is_err() && self.following.step_failed;
+        let moved = moved?;
         self.time = self.time.max(moved.time);
         if let Some(change) = &moved.change {
             self.rows = count(self.rows, change);
@@ -521,6 +528,8 @@ impl Kept {
         let anew = !self.positioned && !self.ready && !failing;
         if anew {
             change = Some(Change::Set(view.value()));
+        } else if !self.positioned && !self.ready {
+            change = None;
         }
 
         let meta = &mut saved.meta;
@@ -546,7 +555,7 @@ impl Kept {
             // A place without positions is never given a change again.
             let kept = change.clone().filter(|_| self.positioned);
             meta.given = Given {
-                before: meta.given.now.take(),
+                before: meta.given.now.take().or(self.found.take()),
                 now: Some(now.clone()),
                 change: kept,
             };
```

## The scripts

`NQ` is the built `nq`. `lib.sh` is read by all but the first:

```sh
mk() { cd $(mktemp -d); }
S='struct(id: int, total: int)'
base() { cat > nq.yaml <<Y
sources:
  orders: {package: json, location: orders.ndjson, type: "$S"}
state: state
views:
  v: {query: "$1", to: "$2"$3}
Y
}
# U: the url of a Postgres server with wal_level=logical; restart_server restarts it.
sql() { psql -qAt "$U" -c "$1"; }
```

`interrupt.sh` (1):

```sh
# Ctrl-C while rows come, then a run to the end.
NQ=${NQ:-/home/user/wt/review3/rust/target/debug/nq}
d=$(mktemp -d); cd $d
cat > nq.yaml <<'Y'
sources:
  orders: {package: json, location: orders.ndjson, type: "struct(id: int, total: int)"}
state: state
views:
  by: {query: "orders", to: out.ndjson, every: 500ms}
Y
python3 -c "
import time
f=open('orders.ndjson','a',buffering=1)
i=0
t=time.time()
while time.time()-t<${SECS:-20}:
    for _ in range(5):
        i+=1; f.write('{\"id\":%d,\"total\":%d}\n'%(i,i%700))
    time.sleep(0.0005)
" & w=$!
sleep 0.3
n=0
while kill -0 $w 2>/dev/null; do
  $NQ run >/dev/null 2>>err & p=$!
  sleep 0.$((RANDOM%5+4)); kill -INT $p; wait $p; n=$((n+1))
done
$NQ run --once 2>/dev/null; $NQ run --once 2>/dev/null
echo "$n interrupts: source $(wc -l < orders.ndjson), place $(wc -l < out.ndjson), missing ids: $(diff <(jq .id orders.ndjson) <(jq .id out.ndjson) | grep "^<" | head -c 200 | tr "\n" " ")"
grep -v "up to date\|wrote" err | sort | uniq -c
rm -rf $d
```

`link.sh` (2):

```sh
. ./lib.sh
sql "drop table if exists orders, archived, people, kept; create table orders(id int primary key, who int not null); create table people(id int primary key, name text not null); create table archived(id int primary key, name text not null); insert into people values (1,'ann'); insert into archived values (1,'OLD'); insert into orders values (1,1); drop publication if exists nql; create publication nql for all tables"
sql "select pg_drop_replication_slot(slot_name) from pg_replication_slots" >/dev/null
mk; cat > nq.yaml <<Y
sources:
  shop: {package: postgres, location: "$U", slot: rv}
links:
  shop.orders.person: {to: shop.people, on: {who: id}, one: true}
state: state
views:
  v: {query: "shop.orders.{id, name: person.name}", to: "sqlite:out.db?table=v"}
Y
$NQ run --once; sed -i 's/shop.people/shop.archived/' nq.yaml; $NQ run --once;  sql "insert into archived values (2,'OLD2')"; sql "insert into orders values (2,2)"; $NQ run --once; echo "kept:"; sqlite3 out.db 'select * from v'; echo "query now:"; $NQ 'shop.orders.{id, name: person.name}' -t ndjson
```

`postgres.sh`, `locked.sh`, `large.sh` (5):

```sh
. ./lib.sh
# postgres.sh
sql "create table orders(id int primary key, who int not null)"; mk; cat > nq.yaml <<Y
sources:
  shop: {package: postgres, location: "$U", slot: rv2}
  lines: {package: json, location: lines.ndjson, type: "$S"}
state: state
views:
  from: {query: "shop.orders.id", to: from.changes}
  into: {query: "lines", to: "$U?table=kept"}
  other: {query: "lines", to: other.ndjson}
Y
echo '{"id":1,"total":1}' > lines.ndjson; $NQ run & p=$!; sleep 2; restart_server
sql "insert into orders values (3,1)"
for i in 2 3; do echo "{\"id\":$i,\"total\":1}" >> lines.ndjson; sleep 2; done
kill -0 $p && echo "still running"; wc -l other.ndjson; sql "select count(*) from kept"   # 3 and 1

# locked.sh
mk; base "orders" "sqlite:out.db?table=v"; echo '{"id":1,"total":1}' > orders.ndjson; $NQ run & p=$!; sleep 1
(echo "BEGIN IMMEDIATE;"; sleep 12; echo "COMMIT;") | sqlite3 out.db &
sleep .3; echo '{"id":2,"total":1}' >> orders.ndjson; wait $p; echo "exit $?"

# large.sh
mk; cat > nq.yaml <<Y
sources:
  o: {package: json, location: o.ndjson, type: "$S"}
  small: {package: json, location: small.ndjson, type: "$S"}
state: state
views:
  big: {query: "o", to: "sqlite:out.db?table=big"}
  small: {query: "small", to: "sqlite:out.db?table=small"}
Y
seq 1 5000000 | sed 's/.*/{"id":&,"total":1}/' > o.ndjson; echo '{"id":1,"total":1}' > small.ndjson
(for i in $(seq 2 60); do sleep 1; echo "{\"id\":$i,\"total\":1}" >> small.ndjson; done) &
timeout -s INT 60 $NQ run
```

`stays.sh` (6):

```sh
. ./lib.sh
mk; base "orders.{id, x: 100 / total}" out.ndjson; echo '{"id":1,"total":0}' > orders.ndjson; $NQ run & p=$!
for i in 1 2 3 4 5 6; do
  seq 1 50000 | sed 's/.*/{"id":&,"total":1}/' >> orders.ndjson; sleep 2
  sqlite3 state/v.db "select length(value) from state where node = 'result.pending'"
done
kill -INT $p; wait $p; $NQ status
```

`same_place.sh` (7), `passwords.sh` (8), `spelling.sh` (9):

```sh
. ./lib.sh
sources() { cat <<Y
sources:
  orders: {package: json, location: orders.ndjson, type: "$S"}
state: state
views:
Y
}
mk; mkdir sub; for i in 1 2 3; do echo '{"id":1,"total":7}'; done > orders.ndjson
{ sources; cat <<Y
  a: {query: "orders.id", to: out.ndjson}
  b: {query: "orders.total", to: $PWD/out.ndjson}
  c: {query: "orders.id", to: sub/../out.ndjson}
  t1: {query: "orders.{id}", to: "sqlite:out.db?table=t"}
  t2: {query: "orders.{total}", to: "sqlite:out.db?table=T"}
Y
} > nq.yaml; $NQ run --once; cat out.ndjson; sqlite3 out.db .dump
{ sources; echo '  own: {query: "orders.{id: id + 1, total}", to: orders.ndjson}'; } > nq.yaml; $NQ run --once; cat orders.ndjson

{ sources; cat <<Y
  a: {query: "orders.id", to: {package: postgres, url: "postgres://me:hunter2@localhost:1/db", table: t}}
  b: {query: "orders.id", to: {package: postgres, url: "postgres://me:hunter2@localhost:1/db", table: t}}
Y
} > nq.yaml; $NQ run --once

mk; echo '{"id":1,"total":7}' > orders.ndjson; base "orders.id" out.ndjson; $NQ run --once
sed -i 's/{package: json, location: orders.ndjson, /{location: orders.ndjson, package: json, /' nq.yaml; $NQ run --once
```

`temporary.sh` (11):

```sh
. ./lib.sh
mk; cat > nq.yaml <<Y
sources:
  orders: {package: json, location: orders.ndjson, type: "$S"}
state: state
views:
  v: {query: "sort(orders, by: desc(id))", to: v.json, every: 100ms}
Y
seq 1 300000 | sed 's/.*/{"id":&,"total":1}/' > orders.ndjson
for i in 1 2 3; do $NQ run 2>/dev/null & p=$!; while ! ls .v.json.$p-*.tmp >/dev/null 2>&1; do :; done; kill -9 $p; wait $p 2>/dev/null; done; $NQ run --once; ls -la | grep tmp
```

## The tests

`crates/nql/tests/review_restarts.rs`, beside `restarting.rs` and with its `restarting/faults.rs`. `SEEDS` and `FROM` choose the runs of `anything`.
`plans_that_differ_have_texts_that_differ` passes today.

```rust
//! Scratch: suspicions about restarts.

#[allow(dead_code)]
#[path = "restarting/faults.rs"]
mod faults;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use nql::change::{Held, Key as Id};
use nql::package::{
    field, list, primitive, Batches, Commit, Commits, Feed, Log, Names, PackageError, Reader,
    Replicated, Request, Result, Rewritten, RowChange, Run, Source, StateStore, TableChange, Wanted,
};
use nql::session::{Keeping, Kept, Prepared, Session};
use nql::types::element::PrimitiveType;
use nql::types::ty::NqlType;
use nql::types::value::Value;

use faults::{Faults, Memory};

const SHORT: Duration = Duration::from_millis(5);
const LONG: Duration = Duration::from_secs(3600);

#[derive(Clone, Debug)]
enum Event {
    Rows(Vec<RowChange>),
    Fail(&'static str),
}

/// A log of one keyed table, `id: int, total: int`, that says what it is told.
#[derive(Clone, Default)]
struct Script(Arc<Mutex<Told>>, bool);

#[derive(Default)]
struct Told {
    events: Vec<Event>,
    stored: Option<Value>,
}

impl Script {
    fn say(&self, event: Event) {
        self.0.lock().unwrap().events.push(event);
    }
    fn insert(&self, id: i64, total: i64) {
        self.say(Event::Rows(vec![RowChange::Insert(row(id, total))]));
    }
    fn repair(&self) {
        self.0.lock().unwrap().events.retain(|e| !matches!(e, Event::Fail(_)));
    }
    fn rows(&self) -> Vec<Value> {
        let mut rows: Vec<Value> = Vec::new();
        let id = |row: &Value| match row {
            Value::Struct(v) => v[0].clone(),
            _ => panic!(),
        };
        for event in &self.0.lock().unwrap().events {
            let Event::Rows(changes) = event else { continue };
            for change in changes {
                match change {
                    RowChange::Insert(row) => rows.push(row.clone()),
                    RowChange::Update { after, .. } => {
                        let at = rows.iter().position(|r| id(r) == id(after)).unwrap();
                        rows[at] = after.clone();
                    }
                    RowChange::Delete(row) => rows.retain(|r| id(r) != id(row)),
                    _ => panic!(),
                }
            }
        }
        rows
    }
}

fn row(id: i64, total: i64) -> Value {
    Value::Struct(vec![Value::Int(id), Value::Int(total)])
}

struct ScriptReader(String, Arc<Script>);

impl Reader for ScriptReader {
    fn read(&self, _: &[nql::package::Key], _: &Request, _: &Run) -> Result<Batches> {
        Ok(Batches::of_rows(self.1.rows()))
    }
    fn feed(&self) -> Option<Feed> {
        Some(Feed {
            log: self.1.clone(),
            table: self.0.clone(),
            names: match self.1 .1 {
                true => Names::Given,
                false => Names::Fields(vec!["id".to_string()]),
            },
            grows: self.1 .1,
            appends: false,
        })
    }
    fn describe(&self, _: &Request) -> String {
        self.0.clone()
    }
}

impl Log for Script {
    fn open(&self, _: &[Wanted], from: Option<&Value>, run: &Run) -> Result<Box<dyn Commits>> {
        let at = match from {
            Some(Value::Int(at)) => *at as usize,
            _ => 0,
        };
        Ok(Box::new(Reading { log: self.clone(), at, run: run.clone() }))
    }
    fn describe(&self) -> String {
        "a script".to_string()
    }
}

struct Reading {
    log: Script,
    at: usize,
    run: Run,
}

impl Commits for Reading {
    fn next(&mut self, _: Duration) -> Result<Commit> {
        if self.run.is_cancelled() {
            return Err(PackageError::cancelled());
        }
        let told = self.log.0.lock().unwrap();
        let event = told.events.get(self.at).cloned();
        let len = told.events.len();
        drop(told);
        let changes = match event {
            None => {
                std::thread::sleep(Duration::from_millis(1));
                Vec::new()
            }
            Some(Event::Fail(message)) => return Err(PackageError::new(message)),
            Some(Event::Rows(rows)) => {
                self.at += 1;
                match self.log.1 {
                    false => vec![(0, TableChange::Rows(rows))],
                    true => {
                        let rows = rows.into_iter().enumerate().map(|(i, row)| match row {
                            RowChange::Insert(row) => {
                                (Id::of_value(&Value::Int((self.at * 100 + i) as i64)), row)
                            }
                            _ => panic!(),
                        });
                        vec![(0, TableChange::Append { part: 0, rows: rows.collect() })]
                    }
                }
            }
        };
        Ok(Commit {
            changes,
            position: Some(Value::Int(self.at as i64)),
            time: None,
            caught_up: self.at == len,
            ended: false,
        })
    }
    fn stored(&mut self, position: &Value) -> Result<()> {
        self.log.0.lock().unwrap().stored = Some(position.clone());
        Ok(())
    }
}

struct Shop {
    a: Script,
    b: Script,
    session: Session,
}

fn shop() -> Shop {
    let (a, b) = (Script::default(), Script::default());
    let session = session_of(&a, &b);
    Shop { a, b, session }
}

fn session_of(a: &Script, b: &Script) -> Session {
    let mut session = Session::new();
    let int = |name: &str| field(name, primitive(&PrimitiveType::new("int")));
    let ty = list(NqlType::structure(vec![int("id"), int("total")], false));
    for (name, script) in [("a", a), ("b", b)] {
        let reader = ScriptReader(name.to_string(), Arc::new(script.clone()));
        session.bind(name, Source::new(ty.clone(), reader));
    }
    session
}

#[derive(Default)]
struct World {
    place: Memory,
    state: Memory,
    faults: Faults,
}

fn state(memory: &Memory, faults: &Faults) -> Box<dyn StateStore> {
    let read = memory.clone();
    Box::new(Replicated::new(memory.replica(faults), move || Ok(read.rows())))
}

impl World {
    fn keeping(&self, every: Duration) -> Keeping {
        let mut keeping = Keeping::new(self.place.replica(&self.faults));
        keeping.state = Some(state(&self.state, &self.faults));
        keeping.every = every;
        keeping
    }
    fn keep(&self, prepared: &Prepared, every: Duration) -> Kept {
        prepared.keep(Run::new(), self.keeping(every)).map_err(|e| e.message).unwrap()
    }
    fn place(&self) -> Value {
        let mut rows = self.place.rows();
        rows.sort_by_key(|r| format!("{r:?}"));
        Value::List(rows)
    }
}

fn sorted(value: Value) -> Value {
    match value {
        Value::List(mut rows) => {
            rows.sort_by_key(|row| format!("{row:?}"));
            Value::List(rows)
        }
        other => other,
    }
}

fn steps(kept: &mut Kept, n: usize) -> std::result::Result<(), String> {
    for _ in 0..n {
        kept.next(SHORT).map_err(|e| e.message)?;
    }
    Ok(())
}

/// As `nq` does: steps until an error, then `finish`.
fn until_error(mut kept: Kept) -> String {
    for _ in 0..2000 {
        if let Err(error) = kept.next(SHORT) {
            let finished = kept.finish().map(|_| ()).map_err(|e| e.message);
            return format!("{} / finish: {finished:?}", error.message);
        }
    }
    panic!("no error");
}

/// 1. One log fails while another's commits wait to be a step.
#[test]
fn a_source_that_fails_loses_what_the_other_gave() {
    let shop = shop();
    shop.a.insert(1, 10);
    shop.b.insert(1, 10);
    let query = "a.(x => x.{id, total, n: count(b[id = x.id])})";
    let prepared = shop.session.prepare(query).unwrap();
    let world = World::default();
    let mut kept = world.keep(&prepared, LONG);
    steps(&mut kept, 50).unwrap();
    // While the view is busy: a commit of `a`, then `b` fails.
    shop.a.insert(2, 20);
    std::thread::sleep(Duration::from_millis(50));
    shop.b.say(Event::Fail("the connection was lost"));
    std::thread::sleep(Duration::from_millis(50));
    println!("{}", until_error(kept));

    shop.b.repair();
    let mut kept = world.keep(&prepared, Duration::ZERO);
    steps(&mut kept, 50).unwrap();
    shop.a.insert(3, 30);
    steps(&mut kept, 50).unwrap();
    assert_eq!(world.place(), sorted(prepared.run().unwrap()));
}

/// 1b. The same within one log: good commits, then a bad one.
#[test]
fn a_log_that_fails_loses_what_it_gave_before() {
    let shop = shop();
    shop.a.insert(1, 10);
    let prepared = shop.session.prepare("a[total > 5]").unwrap();
    let world = World::default();
    let mut kept = world.keep(&prepared, LONG);
    steps(&mut kept, 50).unwrap();
    shop.a.0.lock().unwrap().events.extend([
        Event::Rows(vec![RowChange::Insert(row(2, 20))]),
        Event::Fail("line 3: not JSON"),
    ]);
    std::thread::sleep(Duration::from_millis(50));
    println!("{}", until_error(kept));
    println!("stored: {:?}", shop.a.0.lock().unwrap().stored);
    shop.a.repair();
    let mut kept = world.keep(&prepared, Duration::ZERO);
    steps(&mut kept, 50).unwrap();
    shop.a.insert(3, 30);
    steps(&mut kept, 50).unwrap();
    assert_eq!(world.place(), sorted(prepared.run().unwrap()));
}

/// 2. A step the view refuses is saved half made, with the positions after it.
#[test]
fn a_step_that_fails_is_not_saved() {
    let shop = shop();
    shop.a.insert(1, 10);
    shop.b.insert(1, 10);
    let query = "a.(x => x.{id, total, n: count(b[id = x.id])})";
    let prepared = shop.session.prepare(query).unwrap();
    let world = World::default();
    let mut kept = world.keep(&prepared, LONG);
    steps(&mut kept, 50).unwrap();
    // A delete of a row that is not there, once.
    shop.a.insert(2, 20);
    shop.b.say(Event::Rows(vec![RowChange::Delete(row(9, 0))]));
    std::thread::sleep(Duration::from_millis(50));
    println!("{}", until_error(kept));

    match prepared.keep(Run::new(), world.keeping(Duration::ZERO)) {
        Err(error) => println!("refused: {}", error.message),
        Ok(mut kept) => {
            // Either it fails at the same change again, or the place is right.
            let result = steps(&mut kept, 50);
            println!("second start: {result:?}");
            if result.is_ok() {
                shop.a.insert(3, 30);
                steps(&mut kept, 50).unwrap();
                assert_eq!(world.place(), sorted(prepared.run().unwrap()));
            }
        }
    }
}

struct Nowhere(Arc<Mutex<Vec<Value>>>, Vec<Value>);

impl nql::package::Writer for Nowhere {
    fn begin(&mut self, _: &NqlType) -> Result<()> {
        Ok(())
    }
    fn write(&mut self, rows: Vec<Value>) -> Result<()> {
        self.1.extend(rows);
        Ok(())
    }
    fn finish(&mut self) -> Result<nql::package::Written> {
        *self.0.lock().unwrap() = std::mem::take(&mut self.1);
        Ok(nql::package::Written { rows: 0, to: None })
    }
    fn abort(&mut self) {}
}

/// 3. After a restart, a file written whole: a good change, then an error in
/// the result before the next commit of the state.
#[test]
fn a_whole_file_after_a_restart_with_an_error() {
    let shop = shop();
    shop.a.insert(1, 10);
    let prepared = shop.session.prepare("a.{id, x: 100 / total}").unwrap();
    let world = World::default();
    let file = Arc::new(Mutex::new(Vec::new()));
    let keep = |every| {
        let file = file.clone();
        let create = move || Ok(Box::new(Nowhere(file.clone(), Vec::new())) as Box<dyn nql::package::Writer>);
        let mut keeping = Keeping::new(Box::new(Rewritten::new(create, Duration::ZERO)));
        keeping.state = Some(state(&world.state, &world.faults));
        keeping.every = every;
        prepared.keep(Run::new(), keeping).map_err(|e| e.message).unwrap()
    };
    let mut kept = keep(Duration::ZERO);
    steps(&mut kept, 50).unwrap();
    kept.finish().unwrap();

    let mut kept = keep(Duration::from_millis(300));
    shop.a.insert(2, 20);
    steps(&mut kept, 10).unwrap();
    shop.a.insert(3, 0);
    let mut result = steps(&mut kept, 200);
    if result.is_ok() {
        shop.a.say(Event::Rows(vec![RowChange::Delete(row(3, 0))]));
        result = steps(&mut kept, 200);
    }
    assert_eq!(result, Ok(()));
    assert_eq!(sorted(Value::List(file.lock().unwrap().clone())), sorted(prepared.run().unwrap()));
}

/// 4. `--rebuild` over a place that is there, killed between the state and
/// the place.
#[test]
fn a_rebuild_that_is_killed_goes_on() {
    let shop = shop();
    shop.a.insert(1, 10);
    let prepared = shop.session.prepare("a.total").unwrap();
    let mut refused = Vec::new();
    for point in 0..12 {
        let world = World::default();
        let mut kept = world.keep(&prepared, Duration::ZERO);
        steps(&mut kept, 50).unwrap();
        kept.finish().unwrap();
        world.faults.after(point);
        let mut keeping = world.keeping(Duration::ZERO);
        keeping.rebuild = true;
        let killed = match prepared.keep(Run::new(), keeping) {
            Ok(mut kept) => steps(&mut kept, 50).err(),
            Err(error) => Some(error.message),
        };
        world.faults.none();
        if let Err(error) = prepared.keep(Run::new(), world.keeping(Duration::ZERO)) {
            refused.push((point, killed, error.message));
        }
    }
    assert!(refused.is_empty(), "{refused:#?}");
}

/// 5. A place that a run without a state, or another state, wrote; the first
/// start with a state is killed between the state and the place.
#[test]
fn a_first_state_over_an_old_place_that_is_killed_goes_on() {
    let shop = shop();
    shop.a.insert(1, 10);
    let prepared = shop.session.prepare("a.total").unwrap();
    let mut refused = Vec::new();
    for point in 0..12 {
        let world = World::default();
        let old = Keeping::new(world.place.replica(&world.faults));
        let mut kept = prepared.keep(Run::new(), old).map_err(|e| e.message).unwrap();
        steps(&mut kept, 50).unwrap();
        kept.finish().unwrap();
        world.faults.after(point);
        let killed = match prepared.keep(Run::new(), world.keeping(Duration::ZERO)) {
            Ok(mut kept) => steps(&mut kept, 50).err(),
            Err(error) => Some(error.message),
        };
        world.faults.none();
        if let Err(error) = prepared.keep(Run::new(), world.keeping(Duration::ZERO)) {
            refused.push((point, killed, error.message));
        }
    }
    assert!(refused.is_empty(), "{refused:#?}");
}

/// 6. What the text of the plan does not say: two plans of one text.
#[test]
fn plans_that_differ_have_texts_that_differ() {
    let shop = shop();
    let mut same = Vec::new();
    let text = |query: &str| {
        let mut session = session_of(&shop.a, &shop.b);
        session.define("q", query).unwrap();
        let prepared = session.prepare("q").map_err(|e| e.message);
        let world = World::default();
        let mut kept = world.keep(&prepared.unwrap(), Duration::ZERO);
        steps(&mut kept, 20).unwrap();
        world
    };
    for (one, other) in [
        ("sort(a, by: total)", "sort(a, by: desc(total))"),
        ("sort(a, by: {total, id})", "sort(a, by: {total: desc(total), id})"),
        ("sort(a, by: {total, id})", "sort(a, by: {id, total})"),
        ("sort(a.total)", "sort(desc(a.total))"),
        ("a[:2]", "a[1:]"),
        ("a[0]", "a[-1]"),
        ("a[:2].total", "a[:3].total"),
        ("max(a.total)", "min(a.total)"),
        ("a[total > 1]", "a[total >= 1]"),
        ("group(a, by: {total})", "group(a, by: {t: total})"),
        ("union(a, b)", "union_all(a, b)"),
        ("a.{x: total::text}", "a.{x: id::text}"),
    ] {
        let world = text(one);
        let mut session = session_of(&shop.a, &shop.b);
        session.define("q", other).unwrap();
        let Ok(prepared) = session.prepare("q") else { println!("no: {other}"); continue };
        if prepared.keep(Run::new(), world.keeping(Duration::ZERO)).is_ok() {
            same.push((one, other));
        }
    }
    assert!(same.is_empty(), "taken for the same: {same:#?}");
}

/// 7. The same query with a space more.
#[test]
fn a_space_is_no_other_query() {
    let shop = shop();
    shop.a.insert(1, 10);
    let world = World::default();
    let prepared = shop.session.prepare("a[total > 5].id").unwrap();
    let mut kept = world.keep(&prepared, Duration::ZERO);
    steps(&mut kept, 20).unwrap();
    drop(kept);
    let mut refused = Vec::new();
    for other in ["a[total  > 5].id", "a[total > 5].id\n", "(a[total > 5]).id"] {
        let prepared = shop.session.prepare(other).map_err(|e| e.message).unwrap();
        if let Err(error) = prepared.keep(Run::new(), world.keeping(Duration::ZERO)) {
            refused.push(error.message);
        }
    }
    assert!(refused.is_empty(), "{refused:#?}");
}


struct Rng(u64);
impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

const QUERIES: &[&str] = &[
    "a.(x => x.{id, total, n: count(b[total = x.total])})",
    "group(a, by: {k: total % 5}).{k, n: count(value), s: sum(value.total), m: max(value.id)}",
    "a[total > 20].{id, total}",
    "a.{id, x: 100 / (total % 9)}",
    "{n: count(a), m: count(b), x: 100 / (count(a) % 4)}",
    "sort(a, by: {total: desc(total), id})[:5]",
    "distinct(a.total)",
    "union_all(a.total, b.total)",
    "flatten(group(a, by: {k: total % 5}).(sort(value, by: id)[:2]))",
    "group(a, by: {k: total % 5}).{k, x: 100 / (count(value) % 3), ids: value.id}",
    "max(a.total) ?? 0",
    "a[id = 3][0].total ?? -1",
    "group(a[total > 3], by: {total}).{total, avg: avg(value.id)}",
];

/// Everything at once: kills, stops, sources that fail, errors in the result.
#[test]
fn anything() {
    let seeds: u64 = std::env::var("SEEDS").map_or(10, |s| s.parse().unwrap());
    let from: u64 = std::env::var("FROM").map_or(1, |s| s.parse().unwrap());
    let mut bad = Vec::new();
    for query in QUERIES {
        for grows in [false, true] {
            for seed in from..from + seeds {
                if let Err(error) = one(query, grows, seed) {
                    bad.push((query, grows, seed, error));
                }
            }
        }
    }
    for one in &bad {
        println!("{one:?}");
    }
    assert!(bad.is_empty(), "{} bad", bad.len());
}

fn one(query: &str, grows: bool, seed: u64) -> std::result::Result<(), String> {
    let (a, b) = (Script(Arc::default(), grows), Script(Arc::default(), grows));
    let session = session_of(&a, &b);
    let prepared = session.prepare(query).map_err(|e| format!("{query}: {}", e.message))?;
    let mut rng = Rng(seed * 7919 + grows as u64);
    let world = World::default();
    let whole = rng.below(3) == 0;
    let mut next = 0;
    let change = |rng: &mut Rng, next: &mut i64| {
        for script in [&a, &b] {
            for _ in 0..rng.below(3) {
                let there = script.rows();
                let mut rows = Vec::new();
                let mut touched = Vec::new();
                for _ in 0..1 + rng.below(3) {
                    let old = (!there.is_empty() && !grows)
                        .then(|| there[rng.below(there.len() as u64) as usize].clone())
                        .filter(|r| !touched.contains(r));
                    let total = rng.below(40) as i64;
                    match (rng.below(4), old) {
                        (0, Some(old)) => {
                            touched.push(old.clone());
                            rows.push(RowChange::Delete(old));
                        }
                        (1, Some(old)) => {
                            touched.push(old.clone());
                            let Value::Struct(v) = &old else { panic!() };
                            let after = Value::Struct(vec![v[0].clone(), Value::Int(total)]);
                            rows.push(RowChange::Update { before: None, after, unchanged: vec![] });
                        }
                        _ => {
                            *next += 1;
                            rows.push(RowChange::Insert(row(*next, total)));
                        }
                    }
                }
                script.say(Event::Rows(rows));
            }
        }
    };
    let keep = |every, run: Run| {
        let mut place = world.place.replica(&world.faults);
        place.whole = whole;
        let mut keeping = Keeping::new(place);
        keeping.state = Some(state(&world.state, &world.faults));
        keeping.every = every;
        prepared.keep(run, keeping).map_err(|e| e.message)
    };
    let expected = |e: &str| ["killed", "lost", "cancelled"].iter().any(|w| e.contains(w));
    for _ in 0..15 {
        let every = [Duration::ZERO, Duration::from_millis(4), LONG][rng.below(3) as usize];
        if rng.below(2) == 0 {
            world.faults.after(rng.below(20) as u32);
        }
        let run = Run::new();
        let result = (|| {
            let mut kept = keep(every, run.clone())?;
            let mut failed = None;
            for _ in 0..rng.below(6) {
                change(&mut rng, &mut next);
                if rng.below(2) == 0 {
                    std::thread::sleep(Duration::from_millis(3));
                }
                if rng.below(12) == 0 {
                    [&a, &b][rng.below(2) as usize].say(Event::Fail("lost"));
                }
                if rng.below(12) == 0 {
                    run.cancel();
                }
                for _ in 0..rng.below(4) {
                    if let Err(e) = kept.next(Duration::from_millis(2)) {
                        failed = Some(e.message);
                        break;
                    }
                }
                if failed.is_some() {
                    break;
                }
            }
            if rng.below(3) > 0 {
                kept.finish().map_err(|e| e.message)?;
            }
            failed.map_or(Ok(()), Err)
        })();
        world.faults.none();
        a.repair();
        b.repair();
        if let Err(e) = result {
            if !expected(&e) {
                return Err(e);
            }
        }
    }
    // Until the result is no error.
    let mut kept = keep(Duration::ZERO, Run::new())?;
    let run = |p: &Prepared| p.run().ok();
    for _ in 0..100 {
        if run(&prepared).is_some() {
            break;
        }
        if grows && query.contains("100 / (total") {
            return Ok(());
        }
        change(&mut rng, &mut next);
    }
    let Some(right) = run(&prepared) else { return Ok(()) };
    steps(&mut kept, 40)?;
    kept.finish().map_err(|e| e.message)?;
    let place = world.place.0.lock().unwrap().value.as_ref().map(Held::to_value);
    let sort = |v: Value| match query.starts_with("sort") { true => v, false => sorted(v) };
    if place.clone().map(sort) != Some(sort(right.clone())) {
        return Err(format!("whole {whole}: place {place:?}, right {right:?}"));
    }
    Ok(())
}

/// 9. What a source's options are is kept in the state and shown when they differ.
#[test]
fn no_password_in_a_fact() {
    let fact = r#"{"package":"kafka","config":{"sasl.username":"me","sasl.password":"hunter2"}}"#;
    let shown = nql::package::redact(fact);
    assert!(!shown.contains("hunter2"), "{shown}");
}
```
