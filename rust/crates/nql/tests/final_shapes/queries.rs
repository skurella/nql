//! The queries: made at random from the shapes that final rows are of, and
//! those a review found wrong.

use super::by_step::Rng;

/// A time near the row's own, as a query writes it.
fn near(rng: &mut Rng, t: &str) -> String {
    let by = rng.pick(&[-12, -5, -1, 0, 0, 0, 1, 4, 9]);
    let moved = match by {
        0 => t.to_string(),
        _ if rng.below(3) == 0 => format!("add({t}, \"{by} seconds\")"),
        _ => format!("add_seconds({t}, {by})"),
    };
    match rng.below(8) {
        0 => format!("truncate({moved}, \"{} seconds\")", rng.pick(&[1, 3, 10])),
        1 => format!(
            "add_seconds(truncate({moved}, \"5 seconds\"), {})",
            rng.pick(&[-2, 3])
        ),
        _ => moved,
    }
}

fn found_time(rng: &mut Rng) -> String {
    match rng.below(6) {
        0 => near(rng, "ts"),
        _ => "ts".into(),
    }
}

fn bound(rng: &mut Rng) -> String {
    let up = |rng: &mut Rng| match rng.below(3) {
        0 => format!(
            "{} {} {}",
            near(rng, "t"),
            rng.pick(&[">", ">="]),
            found_time(rng)
        ),
        _ => format!(
            "{} {} {}",
            found_time(rng),
            rng.pick(&["<", "<="]),
            near(rng, "t")
        ),
    };
    let mut all = vec![up(rng)];
    if rng.below(4) > 0 {
        all.push(format!(
            "{} {} add_seconds({}, {})",
            found_time(rng),
            rng.pick(&[">", ">="]),
            near(rng, "t"),
            rng.pick(&[-15, -6, 0])
        ));
    }
    if rng.below(5) == 0 {
        all.push(up(rng));
    }
    if rng.below(3) == 0 {
        let extra = rng.pick(&[
            "v > 0",
            "10 // v > 2",
            "s != \"a\"",
            "(v = 1 or ts <= t)",
            "id != i",
            "f > 0.0",
            "not (v = 2)",
            "has_value(q)",
            "(q ?? 0) = 1",
            "count(lines) > 0",
            "any(lines.ts < t)",
            "ts != t",
            "(ts < t or 10 // v > 3)",
        ]);
        all.insert(rng.below(all.len() + 1), extra.to_string());
    }
    all.join(" and ")
}

/// Rows of another log, or the same, about the row's time.
fn found(rng: &mut Rng, deep: bool) -> String {
    let all = rng.pick(&[
        "pays",
        "pays",
        "pays2",
        "same",
        "payments[k = o]",
        "payments[q = o]",
        "orders[k = o]",
        "items[id = o]",
        "payments[v = o]",
    ]);
    let bound = bound(rng);
    let list = match rng.below(12) {
        // The link read twice, once past the bound: to be refused.
        0 if rng.below(3) == 0 => format!("{all}[{bound} and v >= max({all}.v)]"),
        1 => format!("{all}[{bound} and v >= (max({all}[{bound}].v) ?? 0)]"),
        2 => format!("{all}[{bound}][v > 0]"),
        _ => format!("{all}[{bound}]"),
    };
    if deep && list.starts_with("pays") && rng.below(4) == 0 {
        let inner = self::bound(rng);
        return format!("flatten({list}.(goods[{inner}]))");
    }
    list
}

fn over(rng: &mut Rng, list: &str) -> String {
    match rng.below(14) {
        0 => format!("{list}.id"),
        1 => format!("count({list})"),
        2 => format!("sum({list}.v)"),
        3 => format!("sort({list}, by: {{v: desc(v), id}})[:2].id"),
        4 => format!("sort({list}, by: desc(ts))[0].v"),
        5 => format!("({list}[-1]).id"),
        6 => format!("distinct({list}.s)"),
        7 => format!("group({list}, by: {{q}}).{{q, n: count(value), l: value[0].id}}"),
        8 => format!("sum({list}.f)"),
        9 => format!("max({list}.ts)"),
        10 => format!("{list}.(10 // v)"),
        11 => format!("flatten({list}.lines).sku"),
        12 => format!("10 // count({list})"),
        _ => format!("count({list}) % 2"),
    }
}

/// The shapes made besides joins and their groups: sessions, the first of a
/// group, errors, keys of two windows.
fn other(rng: &mut Rng) -> String {
    let gap = rng.pick(&[0, 1, 2, 4]);
    let window = rng.pick(&[1, 5, 10, 20]);
    let by = rng.pick(&["k", "s", "k, s", "f", "q"]);
    match rng.below(8) {
        0 | 1 => {
            let input = rng.pick(&[
                "orders",
                "orders[v > 0]",
                "orders.{ts, id, k, s, f, q, v}",
                "orders[has_value(q)].{ts, id, k, s, f, q, v: v % 2}",
            ]);
            let sessions = format!(
                "sessions(value, at: ts, gap: \"{gap} seconds\").{{start, end, n: count(value), a: value.id}}"
            );
            let read = rng.pick(&[
                "s",
                "s.{start, n}",
                "s[n > 1]",
                "s.{start, k: n}",
                // The sessions of a group read together: to be refused.
                "s[n = max(s.n)]",
                "s.{start, of: count(s)}",
                "sort(s, by: desc(start))[:1]",
                "[s[0], s[-1]]",
                "s[start = max(s.start)]",
            ]);
            format!("flatten(group({input}, by: {{{by}}}).{{s: {sessions}}}.({read}))")
        }
        2 => format!(
            "group(orders, by: {{{by}}}).{{{by}, x: {}}}",
            rng.pick(&[
                "value[0].id",
                "value[0].lines[0].sku",
                "value.id[0]",
                // More than the first member: to be refused, or final later.
                "value.lines[0].sku",
                "value.(lines[0].sku)",
                "value[-1].id",
            ])
        ),
        3 => "group(group(orders, by: {k, q}), by: {k}).{k, x: value[0]}".to_string(),
        4 => rng
            .pick(&[
                "orders.{id, x: 10 // v}",
                "orders[10 // v > 1].{id, v}",
                "orders.{id, n: names[id = k][0].n, m: count(lines)}",
                "group(orders, by: {}).{n: count(value)}",
            ])
            .to_string(),
        5 => {
            let p = rng.pick(&["10 // count(pays[ts <= t])", "pays[ts <= t][-1]!.v"]);
            format!(
                "group(orders.{{ts, t: ts, p: {p}}}, by: {{w: truncate(ts, \"{window} seconds\"), p}}).{{w, p, n: count(value)}}"
            )
        }
        6 => "flatten(orders.{t: ts, i: id, l: lines, n: count(pays[ts <= t])}.(l[10 // n > 0].{t, i, sku}))"
            .to_string(),
        _ => {
            // `w` is the shorter of the two, so the one rows are claimed by.
            let (a, b) = rng.pick(&[
                ("h: truncate(ts, \"minute\")", "w: truncate(ts, \"5 seconds\")"),
                ("w: truncate(ts, \"5 seconds\")", "h: truncate(ts, \"minute\")"),
                ("m: minute(ts)", "w: truncate(ts, \"10 seconds\")"),
            ]);
            format!("group(orders, by: {{{a}, {b}}}).{{w, n: count(value)}}")
        }
    }
}

pub fn generated(rng: &mut Rng) -> String {
    if rng.below(4) == 0 {
        return other(rng);
    }
    let from = rng.pick(&[
        "orders",
        "orders",
        "orders",
        "orders[v > 0]",
        "orders[has_value(q)]",
    ]);
    let links = "";
    let _ = links;
    let mut fields = vec![
        "t: ts".to_string(),
        "ts".into(),
        "i: id".into(),
        format!("o: {}", rng.pick(&["k", "k", "q", "v"])),
    ];
    let count = rng.below(3) + usize::from(rng.below(6) > 0);
    let mut names = Vec::new();
    for n in 0..count {
        let list = found(rng, true);
        let name = ["x", "y", "z"][n.min(2)].to_string();
        fields.push(format!("{name}: {}", over(rng, &list)));
        names.push(name);
    }
    let mut rows = format!("{from}.{{{}}}", fields.join(", "));
    let whole = |rng: &mut Rng| {
        rng.pick(&["i % 2 = 1", "o != 1", "has_value(o)", "i > 3"])
            .to_string()
    };
    if rng.below(4) == 0 {
        let w = whole(rng);
        rows = format!("({rows})[{w}]");
    }
    let flat = rng.below(7);
    if let (0, Some(_)) = (flat, names.first()) {
        let list = found(rng, false);
        rows = format!("flatten({from}.{{t: ts, ts, i: id, o: k, p: {list}}}.(p.{{t, ts: t, i, o, x: id, u: ts}}))");
        names = vec!["x".into()];
    }
    match rng.below(9) {
        0..=2 => rows,
        3 => {
            let by = rng.pick(&["o", "i", "o, i"]);
            let gap = rng.pick(&[1, 2, 4]);
            let filter = rng.pick(&["", "", "[count(value) > 1]", "[end > start]"]);
            let by = by.replace('o', "k").replace('i', "s");
            format!("flatten(group(orders, by: {{{by}}}).(sessions(value, at: ts, gap: \"{gap} seconds\"){filter}.{{{by}, start, end, n: count(value), a: value.id, m: max(value.v), d: distinct(value.q), g: group(value, by: {{v}}).{{v, n: count(value)}}}}))")
        }
        n => {
            let window = match rng.below(6) {
                0 => "w: ts".to_string(),
                1 => "w: add_seconds(ts, 3)".into(),
                2 => {
                    let (size, every) = (rng.pick(&[2, 5, 10]), rng.pick(&[1, 3, 7]));
                    rows = format!("flatten({rows}.(windows(ts, \"{size} seconds\", \"{every} seconds\").{{w: it, i, o, t{}}}))", names.iter().map(|n| format!(", {n}")).collect::<String>());
                    "w".into()
                }
                _ => format!("w: truncate(ts, \"{} seconds\")", rng.pick(&[1, 5, 10, 20])),
            };
            let key = match (rng.below(4), names.first()) {
                (0, _) => ", o".to_string(),
                (1, Some(x)) => format!(", {x}"),
                _ => String::new(),
            };
            let mut inner = vec![
                format!("w{key}"),
                "n: count(value)".into(),
                "ids: value.i".into(),
            ];
            for name in names.iter().filter(|x| !key.contains(x.as_str())) {
                inner.push(format!("{name}: value.{name}"));
            }
            if rng.below(3) == 0 {
                inner.push("g: group(value, by: {i}).{i, n: count(value)}".into());
            }
            if rng.below(3) == 0 {
                inner.push("l: sort(value, by: {i: desc(i)})[:2].i".into());
            }
            let groups = format!(
                "group({rows}, by: {{{window}{key}}}).{{{}}}",
                inner.join(", ")
            );
            match n {
                4 => format!("({groups})[n > 1]"),
                5 => format!("flatten(({groups}).(ids.{{w, n, j: it}}))"),
                _ => groups,
            }
        }
    }
}

/// Matches that take the bounds of the filter that reads them: strict and not,
/// of one side and of both.
pub const WITHIN: &[&str] = &[
    "orders.{id, t: ts, o: k, x: payments[k = o and ts < add_seconds(t, 2)].id}",
    "orders.{id, t: ts, o: k, x: payments[k = o and ts <= t].id}",
    "orders.{id, t: ts, o: k, x: payments[k = o and ts <= add_seconds(t, 2) and ts > t].id}",
    "orders.{id, t: ts, o: k, x: count(payments[k = o and ts >= add_seconds(t, -2) and ts < t])}",
];

/// The queries a review found wrong, or refused though they need not be.
pub const REVIEWED: &[&str] = &[
    // Of a link's rows, strict and not, of one side and of both.
    "orders.{id, t: ts, x: pays[ts < t].id}",
    "orders.{id, t: ts, x: pays[ts < t and ts > add_seconds(t, -3)].id}",
    "orders.{id, t: ts, x: pays[ts <= t and ts >= add_seconds(t, -3)].id}",
    // Each way a row is waited for, at its edge: a time met exactly.
    "orders.{id, t: ts, x: pays[ts <= t].id}",
    "orders.{id, t: ts, x: same[ts <= t and ts >= add_seconds(t, -3)].id}",
    r#"group(orders.{ts, t: ts, x: count(pays[ts <= add_seconds(t, 4)])}, by: {w: truncate(ts, "5 seconds")}).{w, x: value.x}"#,
    r#"flatten(group(orders, by: {k}).(sessions(value, at: ts, gap: "2 seconds").{k, start, end, n: count(value)}))"#,
    "orders.{id, t: ts, x: pays[ts <= t and v >= max(pays.v)].id}",
    "orders.{id, t: ts, x: pays[ts <= t and ts >= max(pays.ts)].id}",
    "orders.{id, t: ts, x: pays[ts <= t and count(pays) > 2].id}",
    "orders.{id, t: ts, x: pays[ts <= t and id = pays[0].id].id}",
    r#"flatten(group(orders, by: {s}).{s, x: sessions(value, at: ts, gap: "1 second").{start, n: count(value)}}.(x[n = max(x.n)]))"#,
    r#"flatten(group(orders, by: {s}).{s, x: sessions(value, at: ts, gap: "1 second")}.(x.{start, of: count(x)}))"#,
    r#"flatten(group(orders, by: {s}).{s, x: sessions(value, at: ts, gap: "1 second")}.(sort(x, by: desc(start))[:1]))"#,
    r#"flatten(group(orders, by: {s}).{n: value.id, x: sessions(value, at: ts, gap: "1 second")}.(n))"#,
    r#"flatten(group(orders, by: {s}).{x: sessions(value, at: ts, gap: "1 second")}.(union_all(x.start, x.end)))"#,
    r#"flatten(group(orders[v > 0], by: {s}).(sessions(value, at: ts, gap: "1 second").{s, start, n: count(value)}))"#,
    r#"flatten(group(orders.{ts, z: v % 2}, by: {z}).(sessions(value, at: ts, gap: "1 second").{z, start, n: count(value)}))"#,
    "group(orders, by: {k}).{k, x: value.lines[0].sku}",
    "group(orders, by: {k}).{k, x: value.(lines[0].sku)}",
    "group(orders.{k, m: names[id = k]}, by: {k}).{k, z: value.m[0].n}",
    "group(group(orders, by: {k, q}), by: {k}).{k, x: value[0]}",
    "group(group(orders, by: {k, q}), by: {k}).{k, x: value[0].value.id}",
    r#"group(orders.{ts, t: ts, p: 10 // count(pays[ts <= t])}, by: {w: truncate(ts, "10 seconds"), p}).{w, p, n: count(value)}"#,
    r#"group(orders.{ts, t: ts, p: pays[ts <= t][-1]!.v}, by: {w: truncate(ts, "10 seconds"), p}).{w, p, n: count(value)}"#,
    "group(orders, by: {}).{n: count(value)}",
    "orders.{id, x: 10 // v}",
    "orders[10 // v > 1].{id}",
    r#"group(orders, by: {d: day, h: truncate(ts, "5 seconds")}).{d, h, n: count(value)}"#,
    r#"group(orders, by: {h: hour(ts), d: day}).{d, h, n: count(value)}"#,
];
