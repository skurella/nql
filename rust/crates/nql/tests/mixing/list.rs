//! Queries over the sources of the test, picked by hand, and how they are run.

use super::{current, report, setting, shortest, wanted, SourceKind, ERRORS, STEPS};
pub const MIXED: &[&str] = &[
    "sessions(a, at: ts, gap: \"10 seconds\")",
    "sessions(u, at: ts, gap: \"5 seconds\")",
    "sessions(u, at: add_seconds(ts, v * 5), gap: \"5 seconds\").{start, end, value}",
    "sessions(u, at: add_seconds(ts, 10 // v), gap: \"0 seconds\").{start, end, ids: value.id}",
    "sessions(a, at: add_seconds(ts, v * lim), gap: \"5 seconds\").{start, end, value}",
    "sessions(union_all(a, u), at: add_seconds(ts, v), gap: \"2 seconds\").{start, n: count(value), d: max(value.d)}",
    "sessions(a, at: ts::date, gap: \"5 seconds\").{start, end, n: count(value)}",
    "u.{id, x: sessions(clicks, at: ts, gap: \"5 seconds\").{start, end, v: value[0].id, w: value[-1].id}}",
    "u.{o: id, x: sessions(a[id = o], at: add_seconds(ts, lim), gap: \"5 seconds\").value.v}",
    "group(u, by: {v}).{v, x: sessions(sort(value, by: {d}), at: ts, gap: \"5 seconds\")}",
    "sessions(a, at: ts, gap: \"5 seconds\")[-1].value.id",
    "sort(sessions(u, at: ts, gap: \"5 seconds\"), by: {n: desc(count(value))})[:2].{start, value}",
    "sessions(sessions(a, at: ts, gap: \"5 seconds\").{t: end, n: count(value)}, at: t, gap: \"20 seconds\").{start, value}",
    "a.{id, w: who.v}",
    "a.{id, w: who.{v, d}}",
    "a[(who.v > 1) ?? false].id",
    "a.{id, w: same.v}",
    "group(a.{v, w: same.v}, by: {w}).{w, n: count(value)}",
    "group(a.{v, w: who.v}, by: {w}).{w, n: count(value)}",
    "u.{id, n: count(clicks)}",
    "u.{id, c: clicks.id, m: max(clicks.d)}",
    "u.{id, last: sort(clicks, by: {t: desc(ts)})[:2].id}",
    "u.{id, w: clicks.who.v}",
    "a.{id, m: count(b_rows)}",
    "a.{id, m: b_rows[v > lim].d}",
    "sum(a.b_rows.(count(xs)))",
    "count(a[has_value(who)])",
    "group(a, by: {v}).{v, hi: max(value[k = 1].d)}",
    "group(a, by: {v}).{v, hi: max(value[k = 1].id)}",
    "group(a, by: {v}).{v, hi: max(value[id != k].d)}",
    "group(a, by: {v}).{v, hi: max(value[(k = 1) ?? false].d)}",
    "group(a, by: {v}).{v, n: count(value[id > 1])}",
    "group(a, by: {v}).{v, n: count(value.d)}",
    "group(a, by: {v}).{v, n: max(value.(id + 1)), m: max(value.{e: d}.e)}",
    "group(a, by: {v}).{v, n: max(value.{e: [d, 1.0]}.e[0])}",
    "group(a, by: {v}).{v, n: max(value.(max(xs)))}",
    "group(a, by: {v}).{v, l: 1}",
    "group(a[k > 0], by: {v}).{v, n: count(value)}",
    "group(a.{e: d, x: id, tx}, by: {tx}).{tx, n: max(value.e)}",
    "count(a.{e: d, x: id, tx})",
    "a[v > lim].id",
    "a[lim >= v].{id, d}",
    "a[v > 10 // (lim - 3)].id",
    "a[10 // (v - 1) > lim].id",
    "a[v = 1 and k = lim].id",
    "a[ts > add_seconds(now, -15)].id",
    "count(a[ts > add_seconds(now, -15)])",
    "group(a[ts > add_seconds(now, -15)], by: {v}).{v, n: count(value), d: max(value.d)}",
    "a[:lim].id",
    "a[-2:].id",
    "a[lim]",
    "sort(a, by: {d: desc(d)})[:lim].{id, d}",
    "{n: count(a), l: lim}",
    "{n: count(a), l: lim, m: max(a.d), b: count(b)}",
    "group(a, by: {g: d}).{g, n: count(value), lo: min(value.d), hi: max(value.d)}",
    "group(a, by: {g: f}).{g, n: count(value), lo: min(value.f), hi: max(value.f)}",
    "group(a, by: {g: tx}).{g, n: count(value), lo: min(value.tx), hi: max(value.tx)}",
    "group(a, by: {g: k}).{g, n: count(value), hi: max(value.k), any: any(value.(v > 2))}",
    "group(a, by: {v}).{v, hi: max(value[k = 1].d), lo: min(value[v > id].d), n: count(value[k = 0])}",
    "group(a, by: {v}).{v, hi: max(value[k = 1].f), lo: min(value[v > id].f)}",
    "group(a, by: {d, f}).{d, f, n: count(value)}",
    "group(a, by: {v}).{v, t: sum(value.d), m: avg(value.f)}",
    "group(a, by: {xs}).{xs, n: count(value)}",
    "group(a, by: {d}).{d, l: lim}",
    "group(a, by: {d}).{d, n: count(value), l: s[id = 1].d}",
    "{lo: min(a.d), hi: max(a.d), lf: min(a.f), hf: max(a.f), s: sum(a.d), t: sum(a.f)}",
    "{lo: min(a[k = 1].d), hi: max(a[v > id].d)}",
    "sum(a.(10 // v))",
    "min(a.(10 // v))",
    "group(a, by: {k}).{k, s: sum(value.(10 // v))}",
    "group(a, by: {g: 10 // v}).{g, n: count(value)}",
    "distinct(a.d)",
    "distinct(a.f)",
    "distinct(a.{d, tx})",
    "union(a.d, b.d)",
    "union(s.d, a.d)",
    "union_all(a.id, b.id)",
    "union_all(s.id, a.id)",
    "union_all(a.id, u.id)[:3]",
    "union(a.d, u.d)[-2:]",
    "distinct(union_all(a.d, b.d))",
    "count(union_all(a, u))",
    "sort(a, by: {f}).{id, f}",
    "sort(a, by: {d, tx: desc(tx)}).id",
    "sort(union_all(a.d, u.d))",
    "flatten(a.xs)",
    "flatten(a.xs)[:4]",
    "flatten(a.xs)[-3:]",
    "group(flatten(a.{v, x: xs}.(x.{x: it, v})), by: {x}).{x, n: count(value), m: max(value.v)}",
    "flatten(a.xs[it > lim])",
    "u.{id, v, mine: a[id = v].id}",
    "u.{o: id, n: count(a[id = o]), t: sum(a[id = o].d), m: max(a[id = o].d)}",
    "u.{o: id, last: sort(a[id = o], by: {ts: desc(ts)})[:2].{id, ts}}",
    "u.{o: id, big: a[v > o].id}",
    "u.{o: d, m: a[d = o].{id, d}}",
    "u.{o: f, m: a[f = o].{id, f}}",
    "u.{o: tx, m: a[tx = o].{id, tx}}",
    "u.{o: k, m: a[(k = o) ?? false].{id, d}, first: a[(k = o) ?? false][0].d}",
    "u.{o: id, m: a[id = o and v > lim].d}",
    "u.{o: id, m: a[id = o and ts > add_seconds(now, -15)].d}",
    "u.{o: id, n: count(a), l: lim}",
    "a.{o: id, w: u[id = o].d}",
    "a.{o: id, w: s[id = o].d}",
    "a.{o: id, w: s[id = o][0].d}",
    "(a.{o: id, w: u[id = o][0].d})[(w > 1.0) ?? false]",
    "a.{o: id, w: b[id = o].d}",
    "a.{o: id, w: b[id = o and v > lim].d}",
    "a.{o: id, before: a[id = o].v}",
    "a.{v, l: lim}",
    "(a.{v, t: v * lim})[t > 3]",
    "group(a.{v, l: lim}, by: {l}).{l, n: count(value), d: max(value.v)}",
    "group(a.{v, t: v // lim}, by: {t}).{t, n: count(value)}",
    "group(a, by: {v}).{v, x: value[lim].id}",
    "group(a, by: {v}).{v, last: value[-1].id, top: sort(value, by: {d: desc(d)})[:2].{id, d}}",
    "group(a, by: {v}).{v, m: sum(value.d) / lim}",
    "group(a, by: {v}).{v, g: group(value, by: {k}).{k, n: count(value), d: max(value.d)}}",
    "group(group(a, by: {v, k}).{v, k, n: count(value)}, by: {v}).{v, n: sum(value.n), g: count(value)}",
    "group(a, by: {v}).{v, d: distinct(value.d), n: count(distinct(value.f))}",
    "sort(group(a, by: {d}).{d, n: count(value)}, by: {n: desc(n)})[:2]",
    "(group(a, by: {d}).{d, n: count(value)})[n > lim]",
    "max(group(a, by: {d}).{n: count(value)}.n)",
    "group(a, by: {v}, into: {n: count(it), d: max(d)})",
    "{a: group(a, by: {v}).{v, n: count(value)}, n: count(a), l: lim}",
    "{g: group(a, by: {v}).{v, n: count(value)}, h: group(a, by: {k}).{k, d: max(value.d)}}",
    "{g: group(a, by: {v}).{v, n: count(value)}, s: s.id}",
    "a.{id, share: v / count(a)}",
    "a[v = max(a.v)].id",
    "a.{id, r: 10 // v}",
    "a.{id, r: 10 // v}.r::?list(int)",
    "a.tx::list(int)",
    "a.tx::?list(int)",
    "a.{n: tx::?int}",
    "a.{id, first: xs[0], n: count(xs), t: sum(xs), top: sort(xs)[:1]}",
    "a[count(xs) > lim].{id, xs}",
    "join(a.tx, \",\")",
    "any(a.(v > lim))",
    "all(a.(10 // v > 1))",
    "a[k > 0].id",
    "has_value(a[0])",
    "a[0].d ?? 1.0",
    "s.{o: id, n: count(a[id = o])}",
    "s.{o: id, n: count(a[v > o]), l: lim}",
    "sort(a, by: {v})[1:3].id",
    "sort(sort(a, by: {v}), by: {k}).{id, v, k}",
    "recurse(a[v > 2].id, n => a[id = n and v > 2].v)",
    "flatten(group(a, by: {k}).(sessions(value, at: ts, gap: \"5 seconds\").{k, start, n: count(value)}))",
    "sessions(a, at: ts, gap: \"5 seconds\").{start, end, ids: value.id}",
    "group(a, by: {h: truncate(ts, \"10 seconds\")}).{h, n: count(value), d: value.d}",
    "group(flatten(a.(windows(ts, \"20 seconds\", \"10 seconds\").{w: it, v: v})), by: {w}).{w, n: count(value)}",
    "entries({x: lim, y: count(a)}::dynamic)",
    "{d: a::dynamic}.d.v",
    "a.{o: id, n: count(db.o[k = o])}",
    "a.{id, n: count(db.o)}",
    "group(a, by: {k}).{k, n: count(db.o)}",
    "{n: count(db.o), m: count(a)}",
    "db.o[v > lim].id",
    "u.{id, mine: db.o[id = v].id}",
    "group(db.o, by: {v}).{v, n: count(value)}",
    "sort(db.o, by: {d})[:2].id",
    "a.{id, best: sort(db.o[k = id], by: {d})[:1].id}",
    "a.{id, s: sessions(db.o, at: ts, gap: \"5 seconds\").{start, n: count(value)}}",
    "flatten(a.{x: db.o[v = id]}.x).id",
    "a[count(db.o) > 1].id",
    "a.{id, s: sum(db.o.v), t: w.rows.id}",
    "w.rows[v > 1].id",
    "group(w.rows, by: {v}).{v, n: count(value)}",
    "a.{id, n: count(w.rows[id = v])}",
    "sum(w.rows.v)",
    // Matches with bounds: nulls and errors on either side, both ways.
    "a.{o: id, t: ts, m: b[id = o and ts <= t and ts > add_seconds(t, -20)].v}",
    "a.{o: id, t: ts, m: b[id = o and ts < add_seconds(t, -10) and ts >= add_seconds(t, -30)].id}",
    "a.{o: id, t: ts, n: count(b[v = o and ts > t])}",
    "a.{o: id, w: k, m: b[id = o and v < w].id}",
    "a.{o: id, w: v, m: b[id = o and k >= w].{id, k}}",
    "a.{o: id, w: v, m: b[id = o and v <= 10 // w].id}",
    "a.{o: id, w: v, m: b[id = o and 10 // k > w].id}",
    "a.{o: id, w: tx, m: b[id = o and tx <= w and tx != \"a\"].tx}",
    "a.{o: id, w: v, x: k, m: b[id = o and v > w and v < x + 3].v}",
    "u.{o: id, w: v, n: count(a[id = o and v < w])}",
    "a.{o: id, t: ts, m: a[id = o and ts < t and ts > add_seconds(t, -20)].id}",
    "s.{o: id, w: v, m: a[v = o and id < w].id}",
];

pub fn mixed_kinds(seed: u64) -> Vec<(&'static str, SourceKind)> {
    let one = 1 + ((seed / 2) % 2) as i64;
    // Every fourth seed has tables, whose rows change and go, in place of logs.
    if seed % 4 == 3 {
        let b = match seed % 8 {
            3 => SourceKind::Table,
            _ => SourceKind::Log {
                parts: 2,
                late: 100,
            },
        };
        let mut kinds = vec![("a", SourceKind::Table), ("b", b)];
        kinds.extend(rest());
        return kinds;
    }
    vec![
        (
            "a",
            SourceKind::Log {
                parts: one,
                late: 40,
            },
        ),
        (
            "b",
            SourceKind::Log {
                parts: 3 - one,
                late: 100,
            },
        ),
    ]
    .into_iter()
    .chain(rest())
    .collect()
}

/// The sources that every seed has as they are.
fn rest() -> Vec<(&'static str, SourceKind)> {
    vec![
        ("u", SourceKind::Table),
        ("lim", SourceKind::Value),
        ("now", SourceKind::Value),
        ("s", SourceKind::Still),
        // A database and its table, and a struct that holds a list.
        ("db", SourceKind::Still),
        ("o", SourceKind::Table),
        ("w", SourceKind::Value),
    ]
}

/// Runs each query with `seeds` seeds, and reports the failures, each with the
/// shortest run that shows it.
pub fn check_current(queries: &[String], seeds: u64) {
    if std::env::var("RUST_BACKTRACE").is_err() {
        std::panic::set_hook(Box::new(|_| {}));
    }
    let mut failures = Vec::new();
    let (mut bulk, mut built, mut not) = (0, 0, 0);
    for query in queries.iter().filter(|q| wanted(q)) {
        let mut failed = None;
        let mut columns = false;
        let from = setting("NQL_FROM", 0);
        for seed in from..from + setting("NQL_SEEDS", seeds) {
            // Some runs are longer; two thirds are saved and loaded.
            let steps = if seed % 5 == 4 { 14 } else { 8 };
            match current(&mixed_kinds(seed), query, seed, steps, seed % 3 != 1) {
                Ok(took) => columns |= took,
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            }
        }
        match failed {
            Some(e) if !e.starts_with("query") => {
                not += 1;
                if std::env::var("NQL_NOT").is_ok() {
                    println!("NOT {query}\n    {e}");
                }
            }
            Some(e) => {
                println!("FAILS   {query}");
                let load = e.contains("load true");
                let run = |seed: u64, steps| {
                    current(&mixed_kinds(seed), query, seed, steps, load).map(|_| ())
                };
                failures.push(shortest(run).unwrap_or(e));
            }
            None => built += 1,
        }
        bulk += u32::from(columns);
    }
    println!("steps {STEPS:?}, errors {ERRORS:?}");
    println!("{built} hold, {bulk} by columns, {not} not built");
    report(failures);
}
