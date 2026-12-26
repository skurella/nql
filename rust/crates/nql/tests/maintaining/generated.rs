//! Random queries over the engine review's catalog, many of which do not
//! build: nested projections, filters, lifts from outer rows, groups,
//! aggregates, sorts, slices and flatten.

use super::Rng;

/// A list of rows a query starts from: its text, and the names a row has
/// that are ints, texts, lists of ints and lists of rows.
struct Rows {
    text: &'static str,
    ints: &'static [&'static str],
    texts: &'static [&'static str],
    lists: &'static [Nested],
}

struct Nested {
    name: &'static str,
    int: Option<&'static str>,
}

const ROWS: &[Rows] = &[
    Rows {
        text: "o",
        ints: &["id", "cid", "total"],
        texts: &["status"],
        lists: &[],
    },
    Rows {
        text: "c",
        ints: &["id", "(tier ?? 0)"],
        texts: &["name"],
        lists: &[Nested {
            name: "orders",
            int: Some("total"),
        }],
    },
    Rows {
        text: "c.orders",
        ints: &["oid", "total"],
        texts: &["(note ?? \"\")"],
        lists: &[Nested {
            name: "lines",
            int: None,
        }],
    },
];

fn int(rng: &mut Rng, rows: &Rows, outer: bool) -> String {
    match rng.below(if outer { 7 } else { 6 }) {
        0 => rng.below(8).to_string(),
        1 => "limit".to_string(),
        2 => format!("{} + {}", rng.pick(rows.ints), rng.below(3)),
        3 => format!("{} / {}", rng.pick(rows.ints), rng.pick(rows.ints)),
        6 => "me".to_string(),
        _ => rng.pick(rows.ints).to_string(),
    }
}

fn predicate(rng: &mut Rng, rows: &Rows, outer: bool) -> String {
    let one = |rng: &mut Rng| match rng.below(6) {
        0 => format!("{} = \"a\"", rng.pick(rows.texts)),
        1 => format!("{}::?int > 0 ?? false", rng.pick(rows.texts)),
        2 => format!("{}::int > 0", rng.pick(rows.texts)),
        _ => {
            let op = rng.pick(&["=", ">", "<", "!="]);
            format!("{} {op} {}", rng.pick(rows.ints), int(rng, rows, outer))
        }
    };
    match rng.below(6) {
        0 => format!("{} and {}", one(rng), one(rng)),
        1 => format!("{} or {}", one(rng), one(rng)),
        2 => format!("not ({})", one(rng)),
        _ => one(rng),
    }
}

/// A value in a row of `rows`.
fn field(rng: &mut Rng, rows: &Rows, depth: usize) -> String {
    match rng.below(11) {
        0 => rng.pick(rows.ints).to_string(),
        1 => format!("{} * 2", rng.pick(rows.ints)),
        2 => rng.pick(rows.texts).to_string(),
        3 => format!("[{}, {}]", int(rng, rows, false), int(rng, rows, false)),
        4 => format!("{}::?int", rng.pick(rows.texts)),
        5 | 6 if !rows.lists.is_empty() => nested(rng, rows),
        7 => format!("{} > {}", rng.pick(rows.ints), int(rng, rows, false)),
        8 if depth > 0 => format!("{{a: {}}}", field(rng, rows, depth - 1)),
        9 => format!(
            "sum({}[{}].{})",
            rows.text,
            predicate(rng, rows, false),
            "total"
        )
        .replace("sum(c[", "count(c[")
        .replace("].total)", "])"),
        _ => int(rng, rows, false),
    }
}

/// Something of a row's own list.
fn nested(rng: &mut Rng, rows: &Rows) -> String {
    let list = rng.pick(rows.lists);
    let name = list.name;
    let of = match list.int {
        Some(int) => format!("{name}.{int}"),
        None => name.to_string(),
    };
    match (rng.below(8), list.int) {
        (0, _) => format!("count({name})"),
        (1, _) => format!("sum({of})"),
        (2, _) => format!("max({of})"),
        (3, Some(int)) => format!("{name}[{int} > {}]", rng.below(8)),
        (3, None) => format!("{name}[it > {}]", rng.below(3)),
        (4, _) => format!("sort({of})"),
        (5, _) => format!("{of}[{}:]", rng.below(2)),
        (6, Some(int)) => {
            format!("{name}.{{{int}, x: {int} + limit, n: count({name})}}")
        }
        (6, None) => format!("{name}.{{v: it, w: it + limit}}"),
        _ => of,
    }
}

/// A query of another list from inside a row, referring to the row.
fn correlated(rng: &mut Rng, rows: &Rows) -> (String, String) {
    let key = rng.pick(rows.ints).to_string();
    let other = &ROWS[rng.below(ROWS.len())];
    let filtered = format!("{}[{}]", other.text, predicate(rng, other, true));
    let inner = match rng.below(5) {
        0 => format!("count({filtered})"),
        1 => format!("{filtered}.{{{}, r: me}}", rng.pick(other.ints)),
        2 => format!("sum({filtered}.{})", other.ints.first().unwrap()),
        3 => format!("sort({filtered}.{})", other.ints.last().unwrap()),
        _ => filtered,
    };
    (key, inner)
}

fn projection(rng: &mut Rng, rows: &Rows) -> String {
    if rng.one_in(4) {
        let (key, inner) = correlated(rng, rows);
        return format!(".{{me: {key}}}.{{me, x: {inner}}}");
    }
    let fields: Vec<String> = (0..1 + rng.below(3))
        .map(|index| format!("f{index}: {}", field(rng, rows, 1)))
        .collect();
    format!(".{{{}}}", fields.join(", "))
}

fn aggregate(rng: &mut Rng, rows: &Rows, list: &str) -> String {
    let int = rng.pick(rows.ints);
    match rng.below(7) {
        0 => format!("count({list})"),
        1 => format!("sum({list}.{int})"),
        2 => format!("min({list}.{int})"),
        3 => format!("max({list}.{int})"),
        4 => format!("avg({list}.{int})"),
        5 => format!("any({list}.({int} > 3))"),
        _ => format!("all({list}.({int} > 0))"),
    }
}

pub fn query(rng: &mut Rng) -> String {
    let rows = &ROWS[rng.below(ROWS.len())];
    let mut list = rows.text.to_string();
    if rng.one_in(2) {
        list = format!("{list}[{}]", predicate(rng, rows, false));
    }
    let text = |rng: &mut Rng| rng.pick(rows.texts).to_string();
    match rng.below(12) {
        0 => aggregate(rng, rows, &list),
        1 => format!(
            "group({list}, by: {{k: {}}}).{{k, n: count(value), v: value.{}}}",
            rng.pick(rows.ints),
            rng.pick(rows.ints)
        ),
        2 => format!(
            "group({list}, by: {{{}}}, into: {{n: count(it), s: sum({})}})",
            text(rng).trim_start_matches('(').split(' ').next().unwrap(),
            rng.pick(rows.ints)
        ),
        3 => format!(
            "sort({list}, by: {{k: desc({})}}){}",
            rng.pick(rows.ints),
            projection(rng, rows)
        ),
        4 => format!(
            "{list}{}[{}:{}]",
            projection(rng, rows),
            rng.below(3),
            rng.below(5)
        ),
        5 => format!("flatten(c.orders){}", projection(rng, &ROWS[2])),
        6 => format!(
            "{{a: {}, b: {list}{}}}",
            aggregate(rng, rows, &list),
            projection(rng, rows)
        ),
        7 => format!("distinct({list}.{})", rng.pick(rows.ints)),
        8 => format!("{list}{}", projection(rng, rows)) + &format!("[{}]", rng.below(3)),
        _ => format!("{list}{}", projection(rng, rows)),
    }
}
