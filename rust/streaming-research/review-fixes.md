# Review: the fixes of the last two reviews

Of `streaming-spike` at 9e0469c: `session/`, `maintain/` without final rows, `package/facts.rs`, and `nq` as it is met by hand. Everything
below was seen to happen, by the script or the test named, unless it says "read". Paths are under `rust/crates/`. "Release" and "debug" say the build
where it matters. The scripts and tests are at the end.

Most of the fixes hold (see "What held up"). What is left is around them: what starting a view again does to a place, what identifies a state,
and two panics of the engine. **1 to 3 stop a view, or destroy what it kept, on ordinary configurations, and should be fixed before anyone relies on `nq run`.**

| # | Severity | Finding | Seen by |
| --- | --- | --- | --- |
| 1 | high | A table of a database read for each row of anything (`lines.{o: id, n: count(db.o[k = o])}`) panics the view at the first row | `inner.sh` |
| 2 | high | A view that failed for a moment is refused for good, "the source 'people' is gone": its state's facts depend on which *other* views were prepared | `links2.sh`, `links.sh` |
| 3 | high | A view of standard input whose place fails once is started again: its table is emptied and filled with the rows after the failure only | `stdin.sh` |
| 4 | high | `unique` with `lateness`: an id sent again with a later time is a copy in one run and a row when followed | `uniq.sh`, `an_id_sent_again_with_a_later_time` |
| 5 | medium | An error in a filter inside a group, over an aggregate of each element: panic, after each restart too | `an_error_in_a_group_…`, `inserted.sh` |
| 6 | medium | `--rebuild` over a file of lines, killed while the file is written: refused, "it was changed or replaced" | `rk2.sh` |
| 7 | medium | `nq run --rebuild`: each start after a failure throws the state away again | `rebuild.sh` |
| 8 | medium | `nq.yaml` edited while a view waits: a panic, or two views in one file and one's rows gone | `edit.sh` |
| 9 | medium | A named pipe loses its first byte, so no view of one works; Ctrl-C then does not end `nq run` | `fifo3.sh` |
| 10 | low | A view whose result is an error is never "back": `nq status` goes on saying "failing" | `errres.sh` |
| 11 | low | Messages that are untrue or do not say what to do | `down.sh`, `fixrow.sh` |
| 12 | low | Harmless changes that are still refused | `ident.sh`, `links.sh` |

## 1. A table of a database, read for each row

**Where:** `nql/src/maintain/rules/source.rs:18` (`Source::new`, and `depth` is always 0), `nql/src/optimize/lifting.rs:96` ("Reads are not moved").

A table of a database is a `Link` of the database's struct. Inside a projection that struct is lifted to the rows, so the link is one per row, and the rule of a
source is only made for one at no row. It is not of the fixes; it is what a stream beside a database's table is written as, and no test of it was found.

    sources: l: lines, struct(id: int, k: int);  d: sqlite:s.db, with a table o(id, k)
    l.{o: id, n: count(d.o[k = o])}      l.{id, n: count(d.o)}      group(l, by: {k}).{k, n: count(d.o)}
    shop.p.{o: id, n: count(shop.o[k = o])}     both tables of one Postgres database, by hand
    given        release: panics, "rows of Struct([…])" or "the ids of Struct([…])", at the first row
                 debug:   an assertion while the view is prepared, which ends `nq run` with all its views
    right        the counts, as a single run gives

Followed links (`shop.o.{id, name: p.name}`) and tables beside one another (`{n: count(d.o), m: count(l)}`) work.

**Fix:** a table of a database at no row is lifted out like a field access where its struct is a lift of one that is always there (a scan): it is read once either way.
Add a database of two tables to the sources of `tests/mixing`.

## 2. What a state belongs to depends on the other views

**Where:** `nq/src/state.rs:261` (`source_facts` reads `workspace.targets`, which holds what *any* view opened).

A link counts as followed where its name is read anywhere in the query, a field of that name included. Its target is then among the facts if it was opened, and it was only
if another view reads it. `nq run` prepares all views in one workspace; a start after a failure (`live.rs:124`) and `nq run VIEW` prepare one alone.

    links:  orders.person: {to: people, on: {who: id}, one: true}
    views:  named:  orders.{id, name: person.name}
            visits: visits.{at, person}              `person` is an int of `visits`
    nq run; a bad line in visits.ndjson, put right within a second
    given   visits: trying again, after 1 s and then less often
            visits: the state belongs to another view: the source 'people' is gone
            --rebuild starts it over                 and the view has stopped
    right   it goes on

The fix for a moment's failure thus ends the view, and its hint has everything read again. `links.sh` shows it without a failure: `nq run`, then `nq run v`, and the other way round.

**Fix:** take the facts from what `nq.yaml` says of a source and not from what is open (`workspace.place` of `config.sources[name]`), and count a link only where the source
it starts from is read too. A test: the facts of a view prepared alone and after all others are the same.

## 3. Standard input cannot be started again

**Where:** `nq/src/live.rs:31` (`passes`).

A view without a state starts over from its sources. What was read of standard input or a pipe is gone, so what is made is the result of the rest, and the place is set to that.

    p: {package: json, location: "-"}      v: {query: p, to: "postgres://…?table=t"}      16 rows, two a second
    the server ends the connection after the ninth
    given   v: trying again, after 1 s and then less often
            v: back
            the table holds the rows 12 to 16
    right   the view stops; the table keeps the rows 1 to 9

Before the fix the view stopped and lost nothing that was written. With a state it is refused ("standard input: cannot be read again from a position"), which is right.

**Fix:** a view is started again only where each of its logs can be read again: a question to `Log` (`false` for a stream and a named pipe). Otherwise the failure is final, and says so.

## 4. An id sent again with a later time

**Where:** `nql/src/package/facts.rs:495` (`advance`) and `:467` (`admit`).

When followed, an id is forgotten once a copy *of the same time* would be late. A copy with a later time is not late. One run never forgets, so there it is a copy. How the rows are cut
into commits decides which it is when followed, so that a restart or `--rebuild` changes the result.

    event_time: ts, lateness: 5s, unique: id
    (1, 00:00)  (2, 01:00)  | (1, 01:01)          | is where one commit ends
    given   3 rows; made anew with --rebuild, 2
    right   2, as `nq orders` gives; guide/docs/event-time.md: "both give the same result"

A producer that stamps each attempt does this. The test of facts holds a model that is right, but its copies are always "the same row".

**Fix:** decide it row by row, from the partition alone, in both: an id is a copy only while its first row's time is not before its partition's watermark as it was before the row. `advance`
may then forget it at any time after. The model and the guide change with it. (To keep ids for ever is the other way, and gives up what `lateness` is for.)

## 5. An error over an aggregate of each element

**Where:** `nql/src/maintain/walk.rs:101` (`remove`), which `reset` calls. A sibling of finding 13 of review-engine.md.

`reset` no longer builds what was there, but `remove` still goes through the ids that were there, to drop what is kept for each. Those come from a filter by `count(xs)`, an aggregate per row that is idle and
has dropped its state.

    group(a, by: {v}).{v, n: any(value[count(xs) = 1 and (10 // id) > 3].(count(xs) > 1))}      kept in a file written whole
    a + (id 1, v 2)
    a + (id 0, v 2)      panics: "a row that was inserted"; a single run is an error
    started again        panics again, at the same row

With one more `group` around it, it panics in a view that is asked for no whole value too. One of some 49,000 generated queries did it.

**Fix (tried):** return from `remove` at once where the rule keeps nothing (`self.rule.kept().entries == 0`): the test then passes, and so do 2,500 generated queries with the seed that found it. `kept` counts every entry, so ask the tables
whether they are empty instead.

## 6. A file of lines killed while it is set anew

**Where:** `nql-json/src/keep.rs:180` (`reset` takes the mark away first), `nql/src/session/kept.rs:572` (`before` is what `begin` found). A sibling of finding 4 of review-restarts.md.

The state says "before: X, now: Y". `reset` removes the mark, writes the file and writes the mark Y. Killed in between, the place is at no position, which is neither.

    nq run --once; nq run --once --rebuild, killed once out.ndjson.nq is gone (300,000 rows)
    given   v: the place is not where the state left it: it was changed or replaced
            --rebuild starts it over                       at each start
    right   the kept change, which is the whole value, is given again

The same where a state is new over an old file, and (read, not run) where the disk is full while the file is written: that refusal is final under `nq run`. A first run into no file is right, `before` being nothing too.

**Fix:** where the kept change sets the whole value, a place at no position is given it. Nothing is lost by that: the change replaces what is there.

## 7. `--rebuild` again and again

**Where:** `nq/src/live.rs:106`: `rebuild = args.rebuild && !been_up`.

`been_up` is set once the view is up to date with a result that is no error. Until then each new start after a failure forgets the state and reads everything again. So the rebuild of a long topic starts at zero
with every hiccup of the place, though its commits were saved; and a view whose result has been an error since the start is rebuilt after weeks, from sources that may no longer have the rows.
`rebuild.sh` shows the state's name, which is made with it, change at each of three failures.

**Fix:** `rebuild` only until `keep` has returned (`life.started`): the old state is gone by then.

## 8. `nq.yaml` edited while a view waits

**Where:** `nq/src/live.rs:124` (a new `Workspace` reads the file again), `nq/src/views.rs:97` (`&config.views[name]`).

- The view was renamed or removed: "panicked at crates/nq/src/views.rs:97: no entry found for key".
- Its `to:` is now another view's: the checks for two views in one place and for loops ran at the start only. View `a` starts into `b.ndjson`, takes it over, and `b`, still running, has lost its rows and says nothing.

The running views keep to the old file, so a view changes to the new one only if it happens to fail.

**Fix:** start again with the configuration `nq run` read.

## 9. Named pipes

**Where:** `nql-json/src/read.rs:103` (`input.peek()` opens any path and reads a byte of it).

Opening the source takes the first byte and closes the pipe. The log then reads `"id":1,…`: "p.ndjson:1:5: expected the end, found ':'". One run (`nq p p=p.ndjson`) does the same. The view is then started again (3),
and opens the pipe on its own thread, where Ctrl-C is not looked at: `nq run` was still there two minutes after it. A second Ctrl-C ends it.

`ctrl_c_ends_a_view_of_a_named_pipe_that_nothing_writes` passes because the signal comes while the source is being opened, before `nq` handles Ctrl-C itself.

**Fix:** no `peek` where the path is no file, as `is_gzip` has it. The test should write a row, wait for it in the place, and then interrupt.

## 10. An error in the result, and "back"

**Where:** `nq/src/keep.rs:382`: `up` is called only where `said` holds no error.

A view over Postgres with `100 / total` where a total is 0; its connection fails once. It is started again and follows, but as its result is still an error:

- `nq status` says "failing, and trying again: reading the changes: connection closed" beside "error: division by zero";
- "back" is not said, a second failure is not said either (seen in `rebuild.sh`), and the pause goes on doubling (read).

After Ctrl-C or a kill the same line stays in `nq status`, with nobody trying.

**Fix:** call `up` where the view has caught up, whatever the result holds.

## 11. Messages

- **"trying again" where that cannot help.** A file that was truncated, replaced or rotated fails the same way each time, and `--rebuild` is not named, not by `nq run --once` either. These are `StartOver` (`nql/src/package/lines.rs`).
- **A place that is down at the start ends its view** and nothing but `nq status` says "stopped": `a: connecting to Postgres … Connection refused`, while `nq run` goes on with the others. A second later the same failure would be tried again.
- **"stopped at row 19: rows only come, so this error stays"**: 19 is the byte its line starts at, where every other message says `orders.ndjson:2`; and there is no word of what to do (put the row right, or leave it out in the query, then `--rebuild`).
- `nq status`: "at 38, the file is shorter than what was read behind".
- `nq status` takes `a-b` and `a_b` for one view: `live.rs:39` writes both as `.nq/failed/a_b`. A view that never failed is shown as failing.
- A view that panics is not in `nq status` at all.

## 12. Still refused

- A directory that is moved, or mounted elsewhere: the facts hold whole paths. The position checks the file's last bytes already.
- `late:` naming another file, and `lateness: 1h` written `"60 minutes"`.
- A link added to `nq.yaml` whose name is a field the query reads, though it starts from a source the query does not read (see 2).

## What held up

- **Runs that are killed, interrupted and failing at random**, by `storm.py`: `nq run` with seven views (rows, a group, a sort cut to 7, a link, an error that comes and goes, sessions, `distinct`), each into a file of
  lines, a JSON file, a change log, SQLite or Postgres, `every:` of 50 ms to 1 s or `commit`, states in a directory or in one database; bad lines put right later, lines written in halves, connections ended by the server. Then a run to the end, compared with single
  runs. 56 seeds of 30 to 35 s, some 6,000 rows and 20 stops each. One differed, by finding 4. The last 24 compare every value; the first 32 compared the rows of tables by their number, and ids where there are any, and change logs not at all.
- **The same over a Postgres source**, with updates, deletes, keys that change and transactions rolled back: 17 seeds, none differs.
- `stopping.rs` with 60 seeds (1,080 runs), and the pieces of `result.pending` written as one from 128 bytes on and not 64 KB: none.
- **`maintain_mixed.rs`, widened:** saved at some steps and loaded at some of those, not at each; logs in place of tables and tables in place of logs; tables that are emptied, and keys that change; matches by decimals, floats and nulls; steps of 12 to 16. With what is there already, some 49,000
  generated queries of 11 seeds, each over 6 runs, and the 150 listed ones with 60 seeds: one failure, finding 5. Sessions, ties among decimals, several partitions in a step and errors that move are all in it.
- Read and found right: a position moves only with its step; `pending` when a change cancels out or an error goes and comes back between two saves; the give-up-columns flag; a rebuilt state over an old place, but for finding 6.
- What identifies a state: another type under a name of `types:`, a foreign key moved to another column and a place of another kind are refused. `every:`, and a place renamed after one commit, go on.
- Rows set aside: `nq status` counts them right over a failure, a kill and a restart, and `late:` holds each once.

## What was not covered

- Kafka, as a source or a place: no run here used it. What findings 3, 7 and 8 say of topics is by reading.
- `final`, `finality.rs` and `closing.rs`, as asked.
- A Postgres server that restarts (its connections were ended instead), a full disk (finding 6 says it by reading), Windows, a state in Postgres.
- Databases with tables inside generated queries: finding 1 stops every such query.
- The random runs were cut short once by a restart of the machine; the seeds counted are those that ended.

## The tests

In `nql/tests/maintain_mixed.rs` (5), and in `nql/tests/facts.rs` (4). Both fail today.

```rust
/// A row that makes a group's list an error, over a value computed of each of
/// its elements.
#[test]
fn an_error_in_a_group_over_an_aggregate_of_each_element() {
    let steps: &[Rows_] = &[&[(0, 1, 0, 2, ONE)], &[(0, 0, 0, 2, ONE)]];
    let mut wrong = Vec::new();
    for query in [
        "group(a, by: {v}).{v, n: any(value[count(xs) = 1 and (10 // id) > 3].(count(xs) > 1))}",
        "group(a, by: {v}).{v, n: sum(value[count(xs) = 1 and (10 // id) > 3].(count(xs)))}",
        "group(group(a, by: {v}).{v, n: any(value[count(xs) = 1 and (10 // id) > 3].(count(xs) > 1))}, by: {}).{m: value.v}",
    ] {
        for how in [(false, false), (true, false), (false, true), (true, true)] {
            if let Err(e) = stepped(query, 1, how, steps) {
                wrong.push(format!("{query} (load, whole) {how:?}: {e}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// An id sent again with a later time, once its first row would be late: how
/// the rows are cut into commits decides whether it is a copy.
#[test]
fn an_id_sent_again_with_a_later_time() {
    let now = Arc::new(Mutex::new(NOW));
    let given = Given {
        lateness: Some(5),
        max_ahead: None,
        unique: true,
        idle: None,
    };
    let of = |id, at| Sent { part: 0, id, at, v: 0 };
    let log = Scripted {
        rows: Arc::new(Mutex::new(vec![of(1, 0), of(2, 60), of(1, 61)])),
        partitions: 1,
        // One row, one commit.
        chunk: 1,
    };
    let one = source(&log, given, &now);
    let ran = session(one.clone()).prepare("count(events)").unwrap().run();
    let follow = followed(&session(one), "count(events)");
    assert_eq!(follow, ran.unwrap());
}
```

The widening of `nql/tests/mixing` (`NQL_TABLES=1`, `NQL_STEPS`):

```diff
diff --git a/rust/crates/nql/tests/mixing/generate.rs b/rust/crates/nql/tests/mixing/generate.rs
index 94cb0ef..15ff3b9 100644
--- a/rust/crates/nql/tests/mixing/generate.rs
+++ b/rust/crates/nql/tests/mixing/generate.rs
@@ -268,7 +268,8 @@ impl Gen {
             }
             // Rows of another list that go with each row.
             4 | 5 => {
-                let own = self.field(&of, |t| matches!(t, T::Int));
+                let own = self.field(&of, |t| matches!(t, T::Int | T::Dec | T::Flt));
+                let own_ty = own.as_ref().map(|o| of.iter().find(|(n, _)| n == o).unwrap().1.clone());
                 let time = self.field(&of, |t| matches!(t, T::Time));
                 let (Some(own), Some(time)) = (own, time) else {
                     return (list, of);
@@ -277,8 +278,9 @@ impl Gen {
                 let other = self.source();
                 let mut tests = Vec::new();
                 if !self.rng.one_in(6) {
-                    let key = *self.rng.pick(&["id", "v"]);
-                    tests.push(format!("{key} = {o}"));
+                    let key = *self.rng.pick(&["id", "v", "d", "f", "(k ?? 1)", "(d + 0.50)"]);
+                    let eq = match self.rng.below(4) { 0 => format!("(k = {o}) ?? false"), _ => format!("{key} = {o}") };
+                    tests.push(eq);
                 }
                 if self.rng.one_in(4) {
                     let by = self.rng.below(4) as i64 * 10;
@@ -308,7 +310,7 @@ impl Gen {
                     }
                 }
                 let keep = keep.iter().map(|k| format!(", {k}")).collect::<String>();
-                fields.push((o.clone(), T::Int));
+                fields.push((o.clone(), own_ty.unwrap()));
                 fields.push((t.clone(), T::Time));
                 let (found, ty) = match tail {
                     "" if self.rng.one_in(2) => self.folded(&found, &stored_fields()),
diff --git a/rust/crates/nql/tests/mixing/list.rs b/rust/crates/nql/tests/mixing/list.rs
index ac1c178..846c685 100644
--- a/rust/crates/nql/tests/mixing/list.rs
+++ b/rust/crates/nql/tests/mixing/list.rs
@@ -157,6 +157,16 @@ pub const MIXED: &[&str] = &[
 
 pub fn mixed_kinds(seed: u64) -> Vec<(&'static str, SourceKind)> {
     let one = 1 + ((seed / 2) % 2) as i64;
+    if setting("NQL_TABLES", 0) == 1 {
+        return vec![
+            ("a", SourceKind::Table),
+            ("b", if seed % 2 == 0 { SourceKind::Table } else { SourceKind::Log { parts: 2, late: 100 } }),
+            ("u", SourceKind::Table),
+            ("lim", SourceKind::Value),
+            ("now", SourceKind::Value),
+            ("s", SourceKind::Still),
+        ];
+    }
     vec![
         (
             "a",
@@ -192,7 +202,7 @@ pub fn check_current(queries: &[String], seeds: u64) {
         let mut columns = false;
         let from = setting("NQL_FROM", 0);
         for seed in from..from + setting("NQL_SEEDS", seeds) {
-            match current(&mixed_kinds(seed), query, seed, 8, seed % 3 == 0) {
+            match current(&mixed_kinds(seed), query, seed, setting("NQL_STEPS", 8) as usize, seed % 3 != 1) {
                 Ok(took) => columns |= took,
                 Err(e) => {
                     failed = Some(e);
diff --git a/rust/crates/nql/tests/mixing/mod.rs b/rust/crates/nql/tests/mixing/mod.rs
index 5d956bc..fe296c8 100644
--- a/rust/crates/nql/tests/mixing/mod.rs
+++ b/rust/crates/nql/tests/mixing/mod.rs
@@ -324,7 +324,8 @@ impl Holding {
                 for _ in 0..1 + rng.below(3) {
                     let id = rng.below(5) as i64;
                     let key = Id::of_value(&Value::Int(id));
-                    let new = row(rng, id, clock);
+                    let back = (rng.below(5) * rng.below(4)) as i64 * 5;
+                    let new = row(rng, id, clock - back);
                     match (self.rows.get(&key).cloned(), rng.below(3)) {
                         (None, _) => {
                             self.rows.insert(key, new.clone());
@@ -334,6 +335,17 @@ impl Holding {
                             self.rows.remove(&key);
                             changes.push(RowChange::Delete(old));
                         }
+                        (Some(old), 1) if rng.one_in(3) => {
+                            // The key itself changes.
+                            let to = rng.below(5) as i64;
+                            let other = Id::of_value(&Value::Int(to));
+                            if to != id && !self.rows.contains_key(&other) {
+                                let moved = row(rng, to, clock);
+                                self.rows.remove(&key);
+                                self.rows.insert(other, moved.clone());
+                                changes.push(RowChange::Update { before: Some(old), after: moved, unchanged: Vec::new() });
+                            }
+                        }
                         (Some(old), _) => {
                             self.rows.insert(key, new.clone());
                             changes.push(RowChange::Update {
@@ -344,7 +356,19 @@ impl Holding {
                         }
                     }
                 }
-                table(vec![TableChange::Rows(changes)])
+                let mut all = vec![TableChange::Rows(changes)];
+                if rng.one_in(12) {
+                    // All go, and some come back in the same step.
+                    self.rows.clear();
+                    all.push(TableChange::Clear);
+                    if rng.one_in(2) {
+                        let id = rng.below(5) as i64;
+                        let new = row(rng, id, clock);
+                        self.rows.insert(Id::of_value(&Value::Int(id)), new.clone());
+                        all.push(TableChange::Rows(vec![RowChange::Insert(new)]));
+                    }
+                }
+                table(all)
             }
         }
     }
@@ -701,11 +725,13 @@ pub fn current(
                     ))
                 }
             }
-            if load {
+            if load && (setting("NQL_EACH", 0) == 1 || rng.one_in(2)) {
                 save(&mut saved, view.changes());
-                view = View::new(&built.plan, built.root, &catalog, options).map_err(|e| e.0)?;
-                view.load(stored(&saved)).map_err(|e| e.0)?;
-                view.note_changes();
+                if rng.one_in(2) {
+                    view = View::new(&built.plan, built.root, &catalog, options).map_err(|e| e.0)?;
+                    view.load(stored(&saved)).map_err(|e| e.0)?;
+                    view.note_changes();
+                }
             }
         }
         Ok(())
```

The trial for 5:

```diff
diff --git a/rust/crates/nql/src/maintain/walk.rs b/rust/crates/nql/src/maintain/walk.rs
index a523460..7238cda 100644
--- a/rust/crates/nql/src/maintain/walk.rs
+++ b/rust/crates/nql/src/maintain/walk.rs
@@ -99,7 +99,8 @@ impl Walk<'_, '_> {
 
     /// Drops what is kept for the rows there were under `path`.
     fn remove(&self, path: &mut Vec<Key>) {
-        if !self.rule.keeps() {
+        // Nothing kept is nothing to drop, and what was there may be gone.
+        if !self.rule.keeps() || self.rule.kept().entries == 0 {
             return;
         }
         let ids = way(path);
```

## The scripts

`NQ` is the built `nq`; `lib.sh` is read by all. The databases `rv5_a` and `rv5_b` are to be there.

`lib.sh`:

```sh
NQ=nq
S='struct(id: int, total: int)'
mk() { cd $(mktemp -d rv5-$1.XXXX); }
base() { cat > nq.yaml <<Y
sources:
  orders: {package: json, location: orders.ndjson, type: "$S"}
state: state
views:
  v: {query: "$1", to: "$2"$3}
Y
}
sql() { psql -qAt "postgres://nql@localhost:54329/$1" -c "$2"; }
```

`inner.sh` (1):

```sh
. ./lib.sh
mk inner; echo '{"id":1,"k":1}' > l.ndjson
sqlite3 s.db "create table o(id int not null, k int not null); insert into o values (1,1),(2,1)"
cat > nq.yaml <<Y
sources:
  d: "sqlite:s.db"
  l: {package: json, location: l.ndjson, type: "struct(id: int, k: int)"}
Y
for q in 'l.{o: id, n: count(d.o[k = o])}' 'l.{id, n: count(d.o)}' 'group(l, by: {k}).{k, n: count(d.o)}' '{n: count(d.o), m: count(l)}'; do
  echo "== $q"; $NQ "$q" -t ndjson; timeout -s INT 2 $NQ --follow "$q" -t changes
done
```

`links2.sh` (2):

```sh
. ./lib.sh
mk lk; echo '{"id":1,"name":"ann"}' > people.ndjson; echo '{"id":1,"who":1}' > orders.ndjson; echo '{"at":1,"person":1}' > visits.ndjson
cat > nq.yaml <<Y
sources:
  people: {package: json, location: people.ndjson, type: "struct(id: int, name: text)"}
  orders: {package: json, location: orders.ndjson, type: "struct(id: int, who: int)"}
  visits: {package: json, location: visits.ndjson, type: "struct(at: int, person: int)"}
links:
  orders.person: {to: people, on: {who: id}, one: true}
state: state
views:
  named: {query: "orders.{id, name: person.name}", to: named.changes}
  visits: {query: "visits.{at, person}", to: visits-out.ndjson}
Y
timeout -s INT 6 $NQ run & sleep 1.5; echo X >> visits.ndjson; sleep .5; truncate -s -2 visits.ndjson; echo '{"at":2,"person":1}' >> visits.ndjson; wait; $NQ status | tail -8; cat visits-out.ndjson
```

`links.sh` (2):

```sh
. ./lib.sh
mk lk; for f in orders other arch; do echo '{"id":1,"total":1}' > $f.ndjson; done
cat > nq.yaml <<Y
sources:
  orders: {package: json, location: orders.ndjson, type: "$S"}
  other: {package: json, location: other.ndjson, type: "struct(id: int)"}
  arch: {package: json, location: arch.ndjson, type: "$S"}
links:
  other.total: {to: arch, on: {id: id}}
state: state
views:
  a: {query: "arch.id", to: a.ndjson}
  v: {query: "orders.{id, total}", to: v.ndjson}
Y
echo "-- all views"; $NQ run --once; echo "-- v alone"; $NQ run --once v; echo "exit $?"; echo "-- all"; $NQ run --once; echo "exit $?"
echo "-- alone, made alone"; rm -r state v.nd*; $NQ run --once v;  echo "-- all"; $NQ run --once
```

`stdin.sh` (3):

```sh
. ./lib.sh
mk stdin
sql rv5_a "drop table if exists t" 2>/dev/null
cat > nq.yaml <<Y
sources:
  p: {package: json, location: "-", type: "$S"}
views:
  v: {query: "p", to: "postgres://nql@localhost:54329/rv5_a?table=t"}
Y
(for i in $(seq 1 16); do echo "{\"id\":$i,\"total\":1}"; sleep 0.5; done) | timeout -s INT 14 $NQ run & 
sleep 4
sql postgres "select pg_terminate_backend(pid) from pg_stat_activity where datname='rv5_a'" | wc -l
wait
echo "table:"; sql rv5_a "select string_agg(id::text, ',' order by id) from t"
```

`uniq.sh` (4):

```sh
. ./lib.sh
mk uniq; cat > nq.yaml <<Y
sources:
  orders: {package: json, location: orders.ndjson, type: "struct(id: int, ts: timestamp)", event_time: ts, lateness: 5s, unique: id}
state: state
views:
  v: {query: "orders", to: "out.ndjson"}
Y
echo '{"id":1,"ts":"2024-01-01T00:00:00Z"}
{"id":2,"ts":"2024-01-01T00:01:00Z"}' > orders.ndjson; $NQ run --once; echo '{"id":1,"ts":"2024-01-01T00:01:01Z"}' >> orders.ndjson; $NQ run --once; cat out.ndjson; echo "-- a run, and the view made anew:"; $NQ orders -t ndjson; $NQ run --once --rebuild; cat out.ndjson
```

`inserted.sh` (5), with the query of the test and out.json:

```sh
. ./lib.sh
mk ins; cat > nq.yaml <<Y
sources:
  a: {package: json, location: a.ndjson, type: "struct(id: int, v: int, xs: list(int))"}
state: state
views:
  v: {query: "$1", to: "$2"}
Y
echo '{"id":1,"v":1,"xs":[1]}' > a.ndjson; $NQ run --once
echo '{"id":0,"v":1,"xs":[1]}' >> a.ndjson; $NQ run --once; echo "exit $?";  $NQ run --once; echo "exit $?"
$NQ status | head -3; sleep 0
```

`rk2.sh` (6):

```sh
. ./lib.sh
mk rk; base "orders" "out.ndjson"; seq 1 300000 | sed 's/.*/{"id":&,"total":1}/' > orders.ndjson
$NQ run --once
NQ=$NQ python3 - <<'P'
import os,subprocess
p=subprocess.Popen([os.environ['NQ'],'run','--once','--rebuild'])
while os.path.exists('out.ndjson.nq') and p.poll() is None: pass
p.kill(); p.wait()
P
$NQ run --once; echo "exit $?"
```

`rebuild.sh` (7):

```sh
. ./lib.sh
name() { sqlite3 state/v.db "select cast(value as text) from state where node='view'" | tr -c '[:print:]' '\n' | grep -E '^[0-9a-f]{12,}\.[0-9a-f]+' | head -1; }
mk rb; base "orders.{id, x: 100 / total}" out.ndjson; sed -i 's/orders.{id, x: 100 \/ total}/group(orders, by: {total}).{total, x: 100 \/ (count(value) - 1)}/; s/out.ndjson/out.changes/' nq.yaml
printf '{"id":1,"total":1}\n' > orders.ndjson
$NQ run --rebuild 2>&1 & sleep 2; P=$(pgrep -n -f 'debug/nq run --rebuild'); sqlite3 state/v.db "select sum(length(value)), hex(substr(value,-60)) from state where node='view'"
for k in 1 2 3; do echo "X" >> orders.ndjson; sleep 1; printf '{"id":1,"total":1}\n' > ok; truncate -s -2 orders.ndjson; sleep 5;  sqlite3 state/v.db "select hex(substr(value,-40)) from state where node='view'"; done
kill -INT $P; wait
```

`edit.sh` (8):

```sh
. ./lib.sh
# the view is removed (renamed) from nq.yaml while it waits to start again
mk edit; base "orders" "out.ndjson"; echo '{"id":1,"total":1}' > orders.ndjson
timeout -s INT 8 $NQ run & sleep 1.5; echo 'bad' >> orders.ndjson; sleep 0.7
sed -i 's/^  v:/  w:/' nq.yaml; wait; echo "exit $?"
echo "--- two views, one renamed place under a run"
mk edit2; cat > nq.yaml <<Y
sources:
  orders: {package: json, location: orders.ndjson, type: "$S"}
  others: {package: json, location: others.ndjson, type: "$S"}
state: state
views:
  a: {query: "orders", to: a.ndjson}
  b: {query: "others", to: b.ndjson}
Y
echo '{"id":1,"total":1}' > orders.ndjson; echo '{"id":100,"total":1}' > others.ndjson
timeout -s INT 9 $NQ run & sleep 1.5; echo 'bad' >> orders.ndjson; sleep 0.5; sed -i 's/to: a.ndjson/to: b.ndjson/' nq.yaml; echo '{"id":1,"total":1}' > orders.ndjson; rm -r state/a.db*
sleep 4; echo '{"id":101,"total":1}' >> others.ndjson; echo '{"id":2,"total":1}' >> orders.ndjson; wait; cat b.ndjson; $NQ run --once
echo "--- yaml broken for a moment"
mk edit3; base "orders" "out.ndjson"; echo '{"id":1,"total":1}' > orders.ndjson
timeout -s INT 8 $NQ run & sleep 1.5; echo 'bad' >> orders.ndjson; sleep 0.7
cp nq.yaml k; echo 'x: [' >> nq.yaml; sleep 2; cp k nq.yaml;  echo '{"id":1,"total":1}' > orders.ndjson; wait; $NQ status
```

`fifo3.sh` (9):

```sh
. ./lib.sh
mk ff; mkfifo p.ndjson; (printf '{"id":1,"total":1}\n{"id":2,"total":1}\n' > p.ndjson) & 
timeout 5 $NQ 'p' p=p.ndjson -t ndjson; echo "one run: exit $?"
cat > nq.yaml <<Y
sources:
  p: {package: json, location: p.ndjson, type: "$S"}
views:
  v: {query: "p", to: out.ndjson}
Y
(exec 3>p.ndjson; for i in 1 2 3; do echo "{\"id\":$i,\"total\":1}" >&3; sleep 0.3; done) &
$NQ run & P=$!; sleep 5; kill -INT $P; sleep 4; kill -0 $P && echo "still there 4 s after Ctrl-C"; kill -INT $P; sleep 1; kill -0 $P 2>/dev/null && { echo "and after a second"; kill -9 $P; }; wait
```

`errres.sh` (10):

```sh
. ./lib.sh
# a result that is an error now (a table that changes), and its source fails and comes back
mk errres
sql rv5_a "drop table if exists o; create table o(id int primary key, total int not null); insert into o values (1,0)" 2>/dev/null
cat > nq.yaml <<Y
sources:
  shop: {package: postgres, location: "postgres://nql@localhost:54329/rv5_a", slot: rv5_s}
state: state
views:
  v: {query: "shop.o.{id, x: 100 / total}", to: out.changes}
Y
timeout -s INT 14 $NQ run & sleep 3; $NQ status | head -4
sql postgres "select pg_terminate_backend(pid) from pg_stat_activity where datname='rv5_a' and pid<>pg_backend_pid()" >/dev/null
sleep 6; echo "-- status after it came back, still an error"; $NQ status | head -5
sql rv5_a "update o set total=5"; sleep 2; $NQ status | head -5; wait; ls -a .nq 2>/dev/null
sql rv5_a "select slot_name, active from pg_replication_slots"
```

`down.sh,` fixrow.sh (11):

```sh
. ./lib.sh
mk down; echo "=== server down at the start"
cat > nq.yaml <<Y
sources:
  orders: {package: json, location: orders.ndjson, type: "$S"}
state: state
views:
  a: {query: "orders", to: "postgres://nql@localhost:54999/x?table=t"}
  b: {query: "orders", to: b.ndjson}
Y
echo '{"id":1,"total":1}' > orders.ndjson; timeout -s INT 4 $NQ run; echo "exit $?"; $NQ status
echo "=== source truncated while it runs, then at the start"
mk trunc; base orders out.ndjson; printf '{"id":1,"total":1}\n{"id":2,"total":1}\n' > orders.ndjson;  timeout -s INT 5 $NQ run & sleep 1.5; echo '{"id":9,"total":1}' > orders.ndjson; wait; $NQ status | head -4; $NQ run --once; echo "exit $?"
echo "=== source file gone while it runs; then at start"
mk gone; base orders out.ndjson; printf '{"id":1,"total":1}\n{"id":2,"total":1}\n' > orders.ndjson;  timeout -s INT 5 $NQ run & sleep 1.5; rm orders.ndjson; wait; $NQ status | head -4; $NQ run --once; echo "exit $?"
echo "=== rotated: other file, longer"
mk rot; base orders out.ndjson; printf '{"id":1,"total":1}\n{"id":2,"total":1}\n' > orders.ndjson;  timeout -s INT 5 $NQ run & sleep 1.5; mv orders.ndjson o.1; for i in 11 12 13 14; do echo "{\"id\":$i,\"total\":1}" >>orders.ndjson; done; wait; $NQ status | head -4; $NQ run --once; echo "exit $?"; cat out.ndjson

mk fr; base "orders.{id, x: 100 / total}" out.ndjson; printf '{"id":1,"total":5}\n{"id":2,"total":0}\n' > orders.ndjson; $NQ run --once; echo "exit $?"
echo "-- the row is put right"; printf '{"id":1,"total":5}\n{"id":2,"total":4}\n' > orders.ndjson;  $NQ run --once; echo "exit $?"; $NQ status | head -4
echo "-- names of one marker"
mk nm; cat > nq.yaml <<Y
sources:
  o: {package: json, location: o.ndjson, type: "$S"}
  p: {package: json, location: p.ndjson, type: "$S"}
state: state
views:
  a-b: {query: "o", to: "x.ndjson"}
  a_b: {query: "p", to: "y.ndjson"}
Y
echo '{"id":1,"total":1}' | tee p.ndjson > o.ndjson; $NQ run & P=$!; sleep 1.5; echo X >> o.ndjson; sleep 2; $NQ status; kill -INT $P; wait
```

`ident.sh` (12):

```sh
. ./lib.sh
t() { echo "=== $1"; }
t "named type changed"
mk id1; cat > nq.yaml <<Y
types:
  Order: "struct(id: int, total: int)"
sources:
  orders: {package: json, location: orders.ndjson, type: "Order"}
state: state
views:
  v: {query: "orders.{id, total}", to: "out.ndjson"}
Y
echo '{"id":1,"total":1,"net":7}' > orders.ndjson; $NQ run --once; sed -i 's/total: int)"$/total: int, net: int)"/' nq.yaml;  $NQ run --once
t "harmless: late path, idle"
mk id2; cat > nq.yaml <<Y
sources:
  orders: {package: json, location: orders.ndjson, type: "struct(id: int, ts: timestamp)", event_time: ts, lateness: 1h, late: late.ndjson}
state: state
views:
  v: {query: "orders.id", to: "out.ndjson"}
Y
echo '{"id":1,"ts":"2024-01-01T00:00:00Z"}' > orders.ndjson; $NQ run --once; sed -i 's/late.ndjson/aside.ndjson/' nq.yaml;  $NQ run --once
sed -i 's/aside.ndjson/late.ndjson/; s/lateness: 1h/lateness: "60 minutes"/' nq.yaml;  $NQ run --once
t "an unrelated link whose name is a field"
mk id3; cat > nq.yaml <<Y
sources:
  orders: {package: json, location: orders.ndjson, type: "struct(id: int, total: int)"}
  other: {package: json, location: orders.ndjson, type: "struct(id: int, total: int)"}
state: state
views:
  v: {query: "orders.{id, n: total}", to: "out.ndjson"}
Y
echo '{"id":1,"total":1}' > orders.ndjson; $NQ run --once; cat >> nq.yaml <<Y
links:
  other.n: {to: orders, on: {id: id}}
Y
$NQ run --once
t "final changed / every changed / place kind"
mk id4; base "orders" "out.ndjson"; echo '{"id":1,"total":1}' > orders.ndjson; $NQ run --once; sed -i 's/out.ndjson"/out.ndjson", every: 5s/' nq.yaml; $NQ run --once
sed -i 's/out.ndjson"/out.json"/' nq.yaml; $NQ run --once;
t "place renamed"
mk id5; base "orders" "out.ndjson"; echo '{"id":1,"total":1}' > orders.ndjson; $NQ run --once; sed -i 's/out.ndjson/out2.ndjson/' nq.yaml; $NQ run --once; ls
t "source file moved with its bytes"
mk id6; base "orders" "out.ndjson"; echo '{"id":1,"total":1}' > orders.ndjson; $NQ run --once;  mv orders.ndjson o.ndjson; sed -i 's/orders.ndjson/o.ndjson/' nq.yaml; $NQ run --once
t "whole directory moved"
mk id7; base "orders" "out.ndjson"; echo '{"id":1,"total":1}' > orders.ndjson; $NQ run --once; D=$PWD; cd ..; mv $D $D.moved; cd $D.moved;  $NQ run --once
```

`storm.py SEED SECONDS`:

```python
import os,sys,random,subprocess,time,json,signal,sqlite3,tempfile,shutil
NQ='nq'
seed=int(sys.argv[1]); secs=float(sys.argv[2]); R=random.Random(seed)
d=tempfile.mkdtemp(prefix=f'storm{seed}.',dir='/tmp'); os.chdir(d)
PG='postgres://nql@localhost:54329/rv5_a'
def sql(q): return subprocess.run(['psql','-qAt',PG,'-c',q],capture_output=True,text=True).stdout
Q={ 'rows':"orders", 'grp':"group(orders, by: {k}).{k, n: count(value), s: sum(value.total), m: max(value.d)}",
 'srt':"sort(orders, by: {t: desc(total)})[:7].{id, total}",
 'err':"group(orders, by: {k}).{k, x: 100 // (count(value) % 7)}",
 'jn':"orders.{id, p: people[pid = k].name}",
 'ses':"flatten(group(orders, by: {k}).(sessions(value, at: ts, gap: \"3 seconds\").{k, start, n: count(value)}))",
 'dst':"distinct(orders.{d})"}
places=['ndjson','json','changes','sqlite','pg']
views={}
for n,q in Q.items():
    p=R.choice(places); 
    key=''
    to={'ndjson':f'{n}.ndjson','json':f'{n}.json','changes':f'{n}.changes','sqlite':f'sqlite:out.db?table={n}','pg':f'{PG}?table=rv{seed}_{n}'}[p]
    views[n]=(q,p,to,R.choice(['',', every: 200ms',', every: 1s',', every: commit',', every: 50ms']))
T="struct(id: int, total: int, k: int, d: decimal, ts: timestamp)"
uniq=R.random()<.4
y=f"""sources:
  orders: {{package: json, location: orders.ndjson, type: "{T}"{', event_time: ts, lateness: 4s, unique: id' if uniq else ''}}}
  people: {{package: json, location: people.ndjson, type: "struct(pid: int, name: text)"}}
state: {'state.db' if R.random()<.3 else 'state'}
views:
"""+''.join(f"  {n}: {{query: '{q}', to: \"{to}\"{e}}}\n" for n,(q,p,to,e) in views.items())
open('nq.yaml','w').write(y)
files={f:open(f,'wb',buffering=0) for f in ('orders.ndjson','people.ndjson')}
open('people.ndjson','ab').write(b'{"pid":0,"name":"z"}\n')
TS={}; i=0; bad=None; clock=0
def ts(c): return time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime(1700000000+c))
def write():
    global i,bad,clock
    out=b''
    for _ in range(R.choice([1,1,2,5,30])):
        i+=1; clock+=R.choice([0,0,0,1,1,5]) if R.random()<.3 else 0
        r={'id':i if R.random()<.9 else max(1,i-R.randrange(5)),'total':R.randrange(100),'k':R.randrange(6),'d':R.choice([1,1.0,2.5,'1.00','2.50',0]),'ts':ts(clock-R.choice([0,0,1,2,9]))}
        r['ts']=TS.setdefault(r['id'],r['ts'])
        out+=json.dumps(r).encode()+b'\n'
    f=files['orders.ndjson']
    os.lseek(f.fileno(),0,2)
    x=R.random()
    if x<.05 and bad is None:
        at=os.fstat(f.fileno()).st_size
        bad=at+out.rfind(b'\n',0,len(out)-1)+1
        o=bytearray(out); o[bad-at]=ord('X'); os.write(f.fileno(),bytes(o))
    elif x<.15:
        c=R.randrange(len(out)); os.write(f.fileno(),out[:c]); time.sleep(R.random()*.1); os.write(f.fileno(),out[c:])
    else: os.write(f.fileno(),out)
    if R.random()<.05: open('people.ndjson','ab').write(json.dumps({'pid':R.randrange(6),'name':'n%d'%i}).encode()+b'\n')
def mend():
    global bad
    if bad is not None:
        fd=os.open('orders.ndjson',os.O_WRONLY); os.pwrite(fd,b'{',bad); os.close(fd); bad=None
log=open('log','ab')
p=None; t0=time.time(); ev=[]
def ended(n):
    ev.append(n)
while time.time()-t0<secs:
    if p is None or p.poll() is not None:
        if p is not None: ev.append(f'exit{p.returncode}')
        p=subprocess.Popen([NQ,'run'],stderr=log,stdout=log)
    write(); time.sleep(R.random()*.06)
    x=R.random()
    if x<.012: p.send_signal(signal.SIGINT); p.wait(); ev.append('int')
    elif x<.024: p.kill(); p.wait(); ev.append('kill')
    elif x<.028: sql("select pg_terminate_backend(pid) from pg_stat_activity where datname='rv5_a' and pid<>pg_backend_pid()"); ev.append('pgterm')
    elif x<.07: mend()
mend()
if p.poll() is None:
    time.sleep(R.random()*3); p.send_signal(signal.SIGINT)
    try: p.wait(60)
    except subprocess.TimeoutExpired: print(seed,'HANGS ON INT',d); p.kill()
f=subprocess.run([NQ,'run','--once'],capture_output=True,text=True)
f2=subprocess.run([NQ,'run','--once'],capture_output=True,text=True)
badv=[]
def norm(x): return json.loads(x) if x.strip() else None
for n,(q,pl,to,e) in views.items():
    s=subprocess.run([NQ,q,'-t','ndjson' if pl!='json' else 'json'],capture_output=True,text=True)
    if s.returncode: 
        if n not in f2.stderr or 'division' not in f2.stderr: badv.append((n,'single fails, view does not',s.stderr[:200]))
        continue
    rd={'ndjson':f'{{package: json, location: {n}.ndjson}}','json':f'{{package: json, location: {n}.json}}','changes':f'{{package: changes, location: {n}.changes}}','sqlite':'sqlite:out.db','pg':PG}[pl]
    open('check.yaml','w').write(f"sources:\n  c: {rd}\n")
    e={'sqlite':f'c.{n}','pg':f'c.rv{seed}_{n}'}.get(pl,'c')
    g=subprocess.run([NQ,'--config','check.yaml',e,'-t','ndjson'],capture_output=True,text=True)
    w=subprocess.run([NQ,q,'-t','ndjson'],capture_output=True,text=True)
    def rows(t): 
        r=[json.loads(l) for l in t.splitlines()]
        for x in r:
            if isinstance(x,dict):
                x.pop('place',None); x.pop('#',None)
                for k in list(x):
                    if k.startswith('_') or k.startswith('nq'): x.pop(k)
                    elif isinstance(x[k],(int,float)): x[k]=float(x[k])
                    elif k in('m','d') and isinstance(x[k],str): x[k]=float(x[k])
                    elif k in('start','ts'): x[k]=str(x[k]).replace('+00:00','').replace('Z','').replace('T',' ')
        return r
    if g.returncode: badv.append((n,pl,'unreadable',g.stderr[:300])); continue
    A,B=rows(g.stdout),rows(w.stdout)
    if pl in('sqlite','pg'):
        ka=lambda r:json.dumps(r,sort_keys=True); A.sort(key=ka); B.sort(key=ka)
    if A!=B: badv.append((n,pl,'differs',len(A),len(B),[x for x in A if x not in B][:3],[x for x in B if x not in A][:3]))
sql(';'.join(f'drop table if exists rv{seed}_{n}' for n in Q))
from collections import Counter
print(seed,'rows',i,dict(Counter(ev)),'BAD' if badv or (f2.returncode and 'division' not in f2.stderr) else 'ok',badv,f2.stderr[-600:] if f2.returncode and (badv or 'division' not in f2.stderr) else '',d if badv or (f2.returncode and 'division' not in f2.stderr) else '',flush=True)
if not badv and (not f2.returncode or 'division' in f2.stderr): shutil.rmtree(d)
```

Over Postgres it differs in its queries, its source (`shop: {package: postgres, location: …/rv5_b, slot: rv5_t}`) and what is written:

```python
Q={ 'rows':"shop.o.{id, total}", 'grp':"group(shop.o, by: {k}).{k, n: count(value), s: sum(value.total), m: max(value.d)}",
 'srt':"sort(shop.o, by: {t: desc(total), id})[:7].{id, total}",
 'jn':"shop.o.{id, p: p.name}",
 'err':"group(shop.o, by: {k}).{k, x: 100 // (count(value) - 1), n: count(value)}"}
if R.random()<.5: Q['ses']="flatten(group(shop.o, by: {k}).(sessions(value, at: ts, gap: \"3 seconds\").{k, start, n: count(value)}))"
def sb(q):
    r=subprocess.run(['psql','-qAt','-v','ON_ERROR_STOP=0',PB,'-c',q],capture_output=True,text=True); return r.stdout
sb("select pg_drop_replication_slot(slot_name) from pg_replication_slots where database='rv5_b' and not active")
sb("drop table if exists o,p; create table p(id int primary key, name text not null); create table o(id int primary key, total int not null, k int not null references p(id), d numeric(8,2) not null, ts timestamp not null); insert into p select g,'n'||g from generate_series(0,5) g")
def one():
    global i
    x=R.random(); t=R.randrange(100); k=R.randrange(6); d=R.choice(['1.00','2.50','0','7.1']); ts=f"timestamp '2024-01-01' + interval '{i//20+R.randrange(4)} seconds'"
    if x<.5 or i<5: i+=1; return f"insert into o values ({i},{t},{k},{d},{ts})"
    a=R.randrange(1,i+1)
    if x<.7: return f"update o set total={t}, k={k} where id={a}"
    if x<.74:
        i+=1; return f"update o set id={i} where id={a}"
    if x<.78: return f"update p set name='m{t}' where id={k}"
    if x<.8: return f"update o set ts={ts} where id%11={a%11}"
    return f"delete from o where id={a}"
def write():
    n=R.choice([1,1,3,8]); q=[one() for _ in range(n)]
    sb('begin;'+';'.join(q)+(';commit' if R.random()<.95 else ';rollback'))
```
