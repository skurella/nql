//! A generator of queries over the sources of the test.

use super::list::mixed_kinds;
use super::{setting, Rng, World};
/// What a field holds.
#[derive(Clone, Debug)]
enum T {
    Int,
    Maybe,
    Dec,
    Flt,
    Txt,
    Time,
    Ints,
    Rows(Vec<(String, T)>),
}

type Fields = Vec<(String, T)>;

struct Gen {
    rng: Rng,
    names: usize,
    /// Of one log, what may be taken as columns.
    plain: bool,
}

fn stored_fields() -> Fields {
    let fields = [
        ("id", T::Int),
        ("ts", T::Time),
        ("v", T::Int),
        ("k", T::Maybe),
        ("d", T::Dec),
        ("f", T::Flt),
        ("tx", T::Txt),
        ("xs", T::Ints),
    ];
    fields
        .into_iter()
        .map(|(n, t)| (n.to_string(), t))
        .collect()
}

impl Gen {
    fn name(&mut self) -> String {
        self.names += 1;
        format!("n{}", self.names)
    }

    /// A field of a type that `wanted` takes.
    fn field(&mut self, of: &Fields, wanted: fn(&T) -> bool) -> Option<String> {
        let found: Vec<&(String, T)> = of.iter().filter(|(_, t)| wanted(t)).collect();
        (!found.is_empty()).then(|| self.rng.pick(&found).0.clone())
    }

    fn int(&mut self, of: &Fields) -> String {
        let field = self.field(of, |t| matches!(t, T::Int));
        let one = field.unwrap_or_else(|| "2".into());
        match self.rng.below(9) {
            0 => self.rng.below(4).to_string(),
            1 if !self.plain => "lim".into(),
            2 => format!("({one} + {})", self.rng.below(3)),
            3 => format!("(10 // {one})"),
            4 => match self.field(of, |t| matches!(t, T::Maybe)) {
                Some(maybe) => format!("({maybe} ?? {})", self.rng.below(3)),
                None => one,
            },
            _ => one,
        }
    }

    fn test(&mut self, of: &Fields) -> String {
        let op = *self.rng.pick(&["=", "<", ">", "<=", ">=", "!="]);
        let one = match self.rng.below(12) {
            0 => self
                .field(of, |t| matches!(t, T::Maybe))
                .map(|k| format!("(({k} = 1) ?? false)")),
            1 => self
                .field(of, |t| matches!(t, T::Maybe))
                .map(|k| format!("{k} {op} 1")),
            2 => self
                .field(of, |t| matches!(t, T::Time))
                .map(|ts| match self.plain {
                    true => format!("{ts} > \"2023-11-14T22:15:00Z\"::timestamp"),
                    false => format!("{ts} {op} add_seconds(now, -{})", self.rng.below(5) * 10),
                }),
            3 => self
                .field(of, |t| matches!(t, T::Txt))
                .map(|s| format!("{s} {op} \"a\"")),
            4 => self
                .field(of, |t| matches!(t, T::Dec))
                .map(|d| format!("{d} {op} 1.0")),
            5 => self
                .field(of, |t| matches!(t, T::Flt))
                .map(|d| format!("{d} {op} 0.0")),
            6 => self
                .field(of, |t| matches!(t, T::Ints))
                .map(|x| format!("count({x}) {op} 1")),
            7 => self
                .field(of, |t| matches!(t, T::Txt))
                .map(|s| format!("(({s}::?int = 1) ?? false)")),
            _ => None,
        };
        one.unwrap_or_else(|| {
            let (a, b) = (self.int(of), self.int(of));
            format!("{a} {op} {b}")
        })
    }

    fn predicate(&mut self, of: &Fields) -> String {
        match self.rng.below(6) {
            0 => format!("{} and {}", self.test(of), self.test(of)),
            1 => format!("({} or {})", self.test(of), self.test(of)),
            2 => format!("not ({})", self.test(of)),
            _ => self.test(of),
        }
    }

    /// Something of a list of `of`, and what it is.
    fn folded(&mut self, list: &str, of: &Fields) -> (String, T) {
        let scalar = |t: &T| !matches!(t, T::Rows(_) | T::Ints);
        let list = match self.rng.below(4) {
            0 => format!("{list}[{}]", self.predicate(of)),
            _ => list.to_string(),
        };
        let field = self.field(of, scalar);
        let ty = |name: &str| of.iter().find(|(n, _)| n == name).unwrap().1.clone();
        match (self.rng.below(7), field) {
            (0 | 1, _) | (_, None) => (format!("count({list})"), T::Int),
            (2 | 3, Some(field)) => {
                let which = *self.rng.pick(&["min", "max"]);
                let t = match ty(&field) {
                    T::Int => T::Maybe,
                    // Of which no text is written that takes a null.
                    _ => T::Rows(Vec::new()),
                };
                (format!("{which}({list}.{field})"), t)
            }
            (4, _) => {
                let int = self.int(of);
                (format!("sum({list}.({int}))"), T::Int)
            }
            (5, Some(field)) => {
                let op = *self.rng.pick(&["distinct", "sort"]);
                (format!("{op}({list}.{field})"), T::Rows(Vec::new()))
            }
            (_, Some(_)) => {
                let test = self.test(of);
                let which = *self.rng.pick(&["any", "all"]);
                (format!("({which}({list}.({test})))"), T::Rows(Vec::new()))
            }
        }
    }

    fn source(&mut self) -> String {
        let names: &[&str] = match self.plain {
            true => &["a"],
            false => &["a", "a", "a", "b", "u", "s", "db.o", "w.rows"],
        };
        self.rng.pick(names).to_string()
    }

    /// A list of rows: its text and its fields.
    fn list(&mut self, depth: usize) -> (String, Fields) {
        if depth == 0 {
            let source = self.source();
            let mut of = stored_fields();
            if self.rng.one_in(5) && !self.plain {
                let found = match source.as_str() {
                    "a" => vec![
                        ("who.v", T::Maybe),
                        ("same.v", T::Maybe),
                        ("b_rows", T::Rows(stored_fields())),
                    ],
                    "u" => vec![("clicks", T::Rows(stored_fields()))],
                    _ => Vec::new(),
                };
                if !found.is_empty() {
                    let (link, ty) = self.rng.pick(&found).clone();
                    let name = self.name();
                    of.push((name.clone(), ty));
                    let text = format!("{source}.{{id, ts, v, k, d, f, tx, xs, {name}: {link}}}");
                    return (format!("({text})"), of);
                }
            }
            return (source, of);
        }
        let (list, of) = self.list(depth - 1);
        let paren = |list: &str| match list.chars().all(|c| c.is_alphanumeric()) {
            true => list.to_string(),
            false => format!("({list})"),
        };
        let scalar = |t: &T| !matches!(t, T::Rows(_));
        let step = match self.plain {
            true => *self.rng.pick(&[0, 2, 2, 6, 6]),
            false if self.rng.one_in(sessions_in()) => 100,
            false => self.rng.below(12),
        };
        match step {
            100 => {
                let Some(time) = self.field(&of, |t| matches!(t, T::Time)) else {
                    return (list, of);
                };
                let (name, other) = (self.name(), self.name());
                let gap = self.rng.below(4) * 5;
                let at = match self.rng.below(4) {
                    0 => format!("add_seconds({time}, {})", self.int(&of)),
                    _ => time,
                };
                let (folded, ty) = match self.rng.one_in(3) {
                    true => ("value".to_string(), T::Rows(of.clone())),
                    false => self.folded("value", &of),
                };
                let made = |keys: &str| format!("{{{keys}start, end, {name}: {folded}}}");
                let mut fields = vec![
                    ("start".to_string(), T::Time),
                    ("end".to_string(), T::Time),
                    (name.clone(), ty),
                ];
                if self.rng.one_in(2) {
                    let text = format!(
                        "sessions({list}, at: {at}, gap: \"{gap} seconds\").{}",
                        made("")
                    );
                    return (text, fields);
                }
                // A key written in several ways: see the test of that.
                let written: fn(&T) -> bool = |t| !matches!(t, T::Rows(_));
                let Some(by) = self.field(&of, written) else {
                    return (list, of);
                };
                fields.push((
                    other.clone(),
                    of.iter().find(|(n, _)| *n == by).unwrap().1.clone(),
                ));
                let made = made(&format!("{other}, "));
                let text = format!(
                    "flatten(group({list}, by: {{{other}: {by}}}).(sessions(value, at: {at}, gap: \"{gap} seconds\").{made}))"
                );
                (text, fields)
            }
            0 | 1 => (format!("{}[{}]", paren(&list), self.predicate(&of)), of),
            2 | 3 => {
                // Some fields as they are, and new ones.
                let mut fields = Fields::new();
                let mut text = Vec::new();
                for (name, ty) in &of {
                    if self.rng.one_in(2) {
                        text.push(name.clone());
                        fields.push((name.clone(), ty.clone()));
                    }
                }
                for _ in 0..1 + self.rng.below(2) {
                    let name = self.name();
                    let rows = self.field(&of, |t| matches!(t, T::Rows(f) if !f.is_empty()));
                    let (value, ty) = match (rows, self.rng.below(3)) {
                        (Some(rows), 0 | 1) => {
                            let ty = of.iter().find(|(n, _)| *n == rows).unwrap().1.clone();
                            let T::Rows(inner) = ty else { panic!() };
                            self.folded(&rows, &inner)
                        }
                        _ => (self.int(&of), T::Int),
                    };
                    text.push(format!("{name}: {value}"));
                    fields.push((name, ty));
                }
                (format!("{}.{{{}}}", paren(&list), text.join(", ")), fields)
            }
            // Rows of another list that go with each row.
            4 | 5 => {
                let own = self.field(&of, |t| matches!(t, T::Int | T::Dec | T::Flt));
                let own_ty = own
                    .as_ref()
                    .map(|o| of.iter().find(|(n, _)| n == o).unwrap().1.clone());
                let time = self.field(&of, |t| matches!(t, T::Time));
                let (Some(own), Some(time)) = (own, time) else {
                    return (list, of);
                };
                let (o, t, m) = (self.name(), self.name(), self.name());
                let other = self.source();
                let mut tests = Vec::new();
                if !self.rng.one_in(6) {
                    let key = *self
                        .rng
                        .pick(&["id", "v", "d", "f", "(k ?? 1)", "(d + 0.50)"]);
                    let eq = match self.rng.below(4) {
                        0 => format!("(k = {o}) ?? false"),
                        _ => format!("{key} = {o}"),
                    };
                    tests.push(eq);
                }
                if self.rng.one_in(4) {
                    let by = self.rng.below(4) as i64 * 10;
                    let op = *self.rng.pick(&["<", "<="]);
                    tests.push(format!("ts {op} add_seconds({t}, {by})"));
                    if self.rng.one_in(2) {
                        let op = *self.rng.pick(&[">", ">="]);
                        tests.push(format!("ts {op} add_seconds({t}, -{by})"));
                    }
                }
                if self.rng.one_in(3) || tests.is_empty() {
                    tests.push(self.test(&stored_fields()));
                }
                let tail = match self.rng.below(5) {
                    0 => ".{id, d}",
                    1 => "[0].d",
                    2 => "[1:].id",
                    _ => "",
                };
                let found = format!("{other}[{}]{tail}", tests.join(" and "));
                let mut keep: Vec<String> = Vec::new();
                let mut fields = Fields::new();
                for (name, ty) in of.iter().filter(|(_, t)| scalar(t)) {
                    if self.rng.one_in(2) {
                        keep.push(name.clone());
                        fields.push((name.clone(), ty.clone()));
                    }
                }
                let keep = keep.iter().map(|k| format!(", {k}")).collect::<String>();
                fields.push((o.clone(), own_ty.unwrap()));
                fields.push((t.clone(), T::Time));
                let (found, ty) = match tail {
                    "" if self.rng.one_in(2) => self.folded(&found, &stored_fields()),
                    "" => (found, T::Rows(stored_fields())),
                    _ => (found, T::Rows(Vec::new())),
                };
                fields.push((m.clone(), ty));
                let text = format!(
                    "{}.{{{o}: {own}, {t}: {time}{keep}, {m}: {found}}}",
                    paren(&list)
                );
                (text, fields)
            }
            6 | 7 => {
                let mut by = Vec::new();
                let mut fields = Fields::new();
                if self.rng.one_in(4) {
                    let Some(time) = self.field(&of, |t| matches!(t, T::Time)) else {
                        return (list, of);
                    };
                    let name = self.name();
                    let window = *self.rng.pick(&["10 seconds", "20 seconds", "1 minute"]);
                    by.push(match self.rng.below(5) {
                        0 => format!("{name}: {time}"),
                        1 => format!("{name}: add_seconds({time}, 7)"),
                        _ => format!("{name}: truncate({time}, \"{window}\")"),
                    });
                    fields.push((name, T::Time));
                }
                for _ in 0..self.rng.below(3) {
                    let Some(field) = self.field(&of, |t| !matches!(t, T::Rows(_))) else {
                        break;
                    };
                    let name = self.name();
                    let ty = of.iter().find(|(n, _)| *n == field).unwrap().1.clone();
                    by.push(format!("{name}: {field}"));
                    fields.push((name, ty));
                }
                let keys: Vec<String> = fields.iter().map(|(n, _)| n.clone()).collect();
                let mut made = keys;
                let inner = of.clone();
                for _ in 0..1 + self.rng.below(2) {
                    let name = self.name();
                    let (text, ty) = match self.rng.below(6) {
                        0 => ("value".to_string(), T::Rows(inner.clone())),
                        1 => {
                            let field = self.field(&of, scalar);
                            let field = field.map_or_else(String::new, |f| format!("[0].{f}"));
                            (format!("value{field}"), T::Rows(Vec::new()))
                        }
                        _ => self.folded("value", &inner),
                    };
                    made.push(format!("{name}: {text}"));
                    fields.push((name, ty));
                }
                let text = format!(
                    "group({list}, by: {{{}}}).{{{}}}",
                    by.join(", "),
                    made.join(", ")
                );
                (text, fields)
            }
            8 => {
                let Some(rows) = self.field(&of, |t| matches!(t, T::Rows(f) if !f.is_empty()))
                else {
                    return (list, of);
                };
                let ty = of.iter().find(|(n, _)| *n == rows).unwrap().1.clone();
                let T::Rows(inner) = ty else { panic!() };
                (format!("flatten({}.{rows})", paren(&list)), inner)
            }
            9 => {
                let Some(by) = self.field(&of, scalar) else {
                    return (list, of);
                };
                let name = self.name();
                let by = match self.rng.one_in(2) {
                    true => format!("desc({by})"),
                    false => by,
                };
                (format!("sort({list}, by: {{{name}: {by}}})"), of)
            }
            10 => {
                let slice = match self.rng.below(6) {
                    0 => "[:2]",
                    1 => "[-2:]",
                    2 => "[1:3]",
                    3 => "[lim:]",
                    4 => "[:lim]",
                    _ => "[1:]",
                };
                (format!("{}{slice}", paren(&list)), of)
            }
            _ => {
                let Some(field) = self.field(&of, scalar) else {
                    return (list, of);
                };
                let ty = of.iter().find(|(n, _)| *n == field).unwrap().1.clone();
                let name = self.name();
                let of = vec![(name.clone(), ty)];
                (
                    format!("distinct({}.{{{name}: {field}}})", paren(&list)),
                    of,
                )
            }
        }
    }

    fn query(&mut self) -> String {
        let depth = 1 + self.rng.below(4);
        let (list, of) = self.list(depth);
        let paren = format!("({list})");
        match self.rng.below(8) {
            0 | 1 => self.folded(&paren, &of).0,
            2 if !self.plain => {
                let (other, _) = self.list(1);
                format!("{{x: {list}, y: {other}, z: lim}}")
            }
            3 if !self.plain => format!("{paren}[{}]", self.rng.below(3)),
            4 => {
                let (one, two) = (
                    self.folded(&paren, &of).0,
                    self.folded("a", &stored_fields()).0,
                );
                format!("{{x: {one}, y: {two}}}")
            }
            _ => list,
        }
    }
}

/// One step in this many of a generated query is of sessions.
fn sessions_in() -> usize {
    setting("NQL_SESSIONS", 12) as usize
}

/// So many queries over the sources that the builder takes; with `plain`, of
/// one log, what may be taken as columns. `NQL_GEN_SEED` chooses others.
pub fn generated(wanted: usize, plain: bool) -> Vec<String> {
    let mut gen = Gen {
        rng: Rng::new(setting("NQL_GEN_SEED", 1)),
        names: 0,
        plain,
    };
    let world = World::new(&mixed_kinds(0));
    let wanted = setting("NQL_GEN", wanted as u64) as usize;
    let mut found = Vec::new();
    let mut tried = 0;
    while found.len() < wanted && tried < 50 * wanted {
        tried += 1;
        gen.names = 0;
        let query = gen.query();
        if world.build(&query).is_ok() {
            found.push(query);
        }
    }
    found
}
