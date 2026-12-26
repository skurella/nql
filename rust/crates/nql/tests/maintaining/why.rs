//! Checks `View::why` against changes of the sources: a change of a field it
//! does not name leaves the value, and so does removing the rows it does not
//! name, where the query chooses rows by their own fields only.

use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};

use nql::change::{Held, Key, Rows, Step};
use nql::maintain::{approximately, id_text, SourceChange, SourceId, View, ViewOptions, Why};
use nql::plan::builder::Built;
use nql::types::element::Kind;
use nql::types::ty::NqlType;
use nql::types::value::Value;

use super::{held, Rng, Shape, World};

/// Lists inside rows have ids of their own, so that removing one of their
/// elements keeps the ids of the others.
const SHAPE: Shape = Shape { keyed_inside: true };

#[derive(Default, Debug)]
pub struct Tally {
    pub queries: usize,
    pub paths: usize,
    pub changes: usize,
    pub removals: usize,
    /// Paths where removing the unnamed rows changes the value.
    pub not_alone: usize,
}

/// A query's view over `values`, one per source of `world`; none where the
/// result is an error, or a source is not a value of the world.
fn view(world: &World, built: &Built, values: &[Held]) -> Option<(View, Vec<(SourceId, usize)>)> {
    let options = ViewOptions {
        whole: true,
        moves: None,
        every_node: true,
    };
    let mut view = View::new(&built.plan, built.root, &world.catalog, options).ok()?;
    let mut sources = Vec::new();
    for source in view.sources() {
        let name = source.name;
        let entry = world
            .entries
            .iter()
            .position(|e| e.name == name || e.name == format!("{name}s"));
        sources.push((source.id, entry?));
    }
    let changes = sources
        .iter()
        .map(|&(id, entry)| (id, SourceChange::Value(values[entry].clone())))
        .collect();
    let given = view.step(changes).ok()?;
    given.error.is_none().then_some((view, sources))
}

fn at<'v>(value: &'v Held, path: &[Step]) -> Option<&'v Held> {
    let Some((step, rest)) = path.split_first() else {
        return Some(value);
    };
    match (step, value) {
        (Step::Id(id), Held::List(rows)) => at(rows.get(id)?, rest),
        (Step::Field(index), Held::Struct(fields)) => at(&fields[*index as usize], rest),
        _ => None,
    }
}

fn random_path(rng: &mut Rng, value: &Held) -> Vec<Step> {
    let mut path = Vec::new();
    let mut value = value;
    while !rng.one_in(4) {
        match value {
            Held::List(rows) if !rows.is_empty() => {
                let (id, _, row) = rows.iter().nth(rng.below(rows.len())).unwrap();
                path.push(Step::Id(id));
                value = row;
            }
            Held::Struct(fields) if !fields.is_empty() => {
                let index = rng.below(fields.len());
                path.push(Step::Field(index as u32));
                value = &fields[index];
            }
            _ => break,
        }
    }
    path
}

/// Whether one of the two dotted names is the other or holds it.
fn related(a: &str, b: &str) -> bool {
    let holds = |a: &str, b: &str| b.strip_prefix(a).is_some_and(|rest| rest.starts_with('.'));
    a == "*" || a == b || holds(a, b) || holds(b, a)
}

/// `value` with one thing changed that none of `named` is, holds or is in.
fn perturb(rng: &mut Rng, value: &Held, ty: &NqlType, name: &str, named: &[&str]) -> Option<Held> {
    let is_named = named.iter().any(|named| related(named, name));
    match (&ty.kind, value) {
        (Kind::Struct(record), Held::Struct(fields)) => {
            let index = rng.below(record.fields.len());
            let field = &record.fields[index];
            let name = match name {
                "" => field.name.clone(),
                name => format!("{name}.{}", field.name),
            };
            let mut fields = fields.to_vec();
            fields[index] = perturb(rng, &fields[index], &field.ty, &name, named)?;
            Some(Held::Struct(fields.into()))
        }
        (Kind::List(list), Held::List(rows)) => {
            let mut elements: Vec<(Key, Key, Held)> = rows
                .iter()
                .map(|(id, place, value)| (id, place, value.clone()))
                .collect();
            if elements.is_empty() {
                return None;
            }
            let index = rng.below(elements.len());
            // An element that goes is a change of all the list's fields.
            if !is_named && rng.one_in(3) {
                elements.remove(index);
            } else {
                elements[index].2 = perturb(rng, &elements[index].2, &list.item, name, named)?;
            }
            Some(Held::List(Rows::from_keyed(elements)))
        }
        (Kind::Primitive(_), Held::Value(value)) => {
            if is_named {
                return None;
            }
            let new = match value {
                Value::Int(n) => Value::Int(n + *rng.pick(&[-7, -1, 1, 100])),
                Value::Float(n) => Value::Float(n + *rng.pick(&[-7.5, 1.0, 100.0])),
                Value::Bool(b) => Value::Bool(!b),
                Value::Text(t) => {
                    let other = *rng.pick(&["", "a", "b", "1", "open", "done", "zz"]);
                    (other != &**t).then(|| Value::Text(other.into()))?
                }
                _ => return None,
            };
            Some(Held::Value(new))
        }
        _ => None,
    }
}

/// The rows of a source that `why` names, with the fields read from each.
fn made_of(why: &Why, source: SourceId) -> HashMap<Option<Key>, Vec<&str>> {
    let used = why.made_of.iter().filter(|used| used.source == source);
    used.flat_map(|used| &used.rows)
        .map(|row| {
            let fields = row.fields.iter().map(String::as_str).collect();
            (row.id.clone(), fields)
        })
        .collect()
}

fn chosen_by(why: &Why, source: SourceId) -> Vec<&str> {
    let chosen = why.chosen_by.iter().filter(|c| c.source == source);
    chosen
        .flat_map(|c| c.fields.iter().map(String::as_str))
        .collect()
}

/// `values` with one field changed that `why` does not name for that row.
fn change(
    rng: &mut Rng,
    world: &World,
    sources: &[(SourceId, usize)],
    values: &[Held],
    why: &Why,
) -> Option<(Vec<Held>, String)> {
    let &(source, entry) = rng.pick(sources);
    let ty = &world.entries[entry].ty;
    let made = made_of(why, source);
    let mut named = chosen_by(why, source);
    let mut values = values.to_vec();
    let (changed, said) = match (&ty.kind, &values[entry]) {
        (Kind::List(list), Held::List(rows)) => {
            if rows.is_empty() {
                return None;
            }
            let (id, _, row) = rows.iter().nth(rng.below(rows.len())).unwrap();
            named.extend(made.get(&Some(id.clone())).into_iter().flatten());
            let new = perturb(rng, row, &list.item, "", &named)?;
            let elements = rows.iter().map(|(other, place, value)| {
                let value = if other == id { &new } else { value };
                (other, place, value.clone())
            });
            let said = format!(
                "row {} of {} is {:?}",
                id_text(&id),
                world.entries[entry].name,
                new.to_value()
            );
            (Held::List(Rows::from_keyed(elements)), said)
        }
        (_, value) => {
            named.extend(made.get(&None).into_iter().flatten());
            // A value that is made of, and has no fields, is all named.
            if made.contains_key(&None) && !matches!(ty.kind, Kind::Struct(_)) {
                return None;
            }
            if named.contains(&"*") {
                return None;
            }
            let new = perturb(rng, value, ty, "", &named)?;
            let said = format!("{} is {:?}", world.entries[entry].name, new.to_value());
            (new, said)
        }
    };
    values[entry] = changed;
    Some((values, said))
}

/// `values` with only the rows `why` names or goes through.
fn alone(world: &World, sources: &[(SourceId, usize)], values: &[Held], why: &Why) -> Vec<Held> {
    let mut values = values.to_vec();
    for &(source, entry) in sources {
        let made = made_of(why, source);
        let Held::List(rows) = &values[entry] else {
            continue;
        };
        if !matches!(world.entries[entry].ty.kind, Kind::List(_)) {
            continue;
        }
        let kept = rows.iter().filter(|(id, _, _)| {
            let through = why.through.contains(&(source, id.clone()));
            through || made.contains_key(&Some(id.clone()))
        });
        let kept = kept.map(|(id, place, value)| (id, place, value.clone()));
        values[entry] = Held::List(Rows::from_keyed(kept));
    }
    values
}

fn same(a: &Held, b: &Held) -> bool {
    let (a, b) = (a.to_value(), b.to_value());
    approximately(&a, &b) || format!("{a:?}") == format!("{b:?}")
}

/// What a query's answers to `why` at some random paths got wrong.
fn follow(
    world: &World,
    query: &str,
    seed: u64,
    tally: &mut Tally,
    log: &mut String,
    alone_fails: &mut Vec<String>,
) -> Result<(), String> {
    let built = world.build(query).expect("a query that builds");
    let values: Vec<Held> = world
        .entries
        .iter()
        .map(|e| held(&e.value, &e.ty, SHAPE, true))
        .collect();
    let Some((view_of, sources)) = view(world, &built, &values) else {
        return Ok(());
    };
    tally.queries += 1;
    let result = view_of.value();
    let mut rng = Rng::new(seed);
    for _ in 0..8 {
        let path = random_path(&mut rng, &result);
        *log = format!("at {path:?} of {:?}", result.to_value());
        let why = view_of.why(&path);
        let was = at(&result, &path).expect("a path of the result");
        tally.paths += 1;
        assert!(
            same(was, &why.value),
            "{query}: why gives {:?}",
            why.value.to_value()
        );

        // Changes of what is not named.
        for _ in 0..if sources.is_empty() { 0 } else { 30 } {
            let Some((changed, said)) = change(&mut rng, world, &sources, &values, &why) else {
                continue;
            };
            let Some((view_of, _)) = view(world, &built, &changed) else {
                continue;
            };
            tally.changes += 1;
            let result = view_of.value();
            let now = at(&result, &path);
            if !now.is_some_and(|now| same(was, now)) {
                return Err(format!(
                    "{log}\nmade of {:?}\nchosen by {:?}\nafter {said}: {:?}",
                    why.made_of,
                    why.chosen_by,
                    now.map(Held::to_value)
                ));
            }
        }

        // What is named, alone.
        let kept = alone(world, &sources, &values, &why);
        let now = view(world, &built, &kept).map(|(view_of, _)| view_of.value());
        tally.removals += 1;
        let now = now.as_ref().and_then(|now| at(now, &path));
        if !now.is_some_and(|now| same(was, now)) {
            tally.not_alone += 1;
            alone_fails.push(format!(
                "{query}\n{log}\nchosen by {:?}\nalone: {:?}",
                why.chosen_by,
                now.map(Held::to_value)
            ));
        }
    }
    Ok(())
}

/// Runs each query over its world; `alone` says whether a query's answers
/// must also hold with every other row gone.
pub fn check(worlds: &[(&World, String)], alone: fn(&str) -> bool) {
    let mut tally = Tally::default();
    let mut failures = Vec::new();
    let only = std::env::var("NQL_MAINTAIN_QUERY").ok();
    for (seed, (world, query)) in worlds.iter().enumerate() {
        if only.as_ref().is_some_and(|only| only != query) {
            continue;
        }
        if world.fed() || world.build(query).is_none() {
            continue;
        }
        let mut log = String::new();
        let mut alone_fails = Vec::new();
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let seed = seed as u64;
            follow(world, query, seed, &mut tally, &mut log, &mut alone_fails)
        }));
        let failure = match outcome {
            Ok(Ok(())) => None,
            Ok(Err(failure)) => Some(failure),
            Err(panic) => {
                let message = panic.downcast_ref::<String>().cloned();
                let message =
                    message.or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()));
                Some(format!("{log}\npanic: {}", message.unwrap_or_default()))
            }
        };
        let clip = |text: &str| text.chars().take(2000).collect::<String>();
        if let Some(failure) = failure {
            failures.push(format!("query {query}\n{}", clip(&failure)));
        }
        if alone(query) {
            failures.extend(
                alone_fails
                    .first()
                    .map(|f| format!("not alone: {}", clip(f))),
            );
        } else if std::env::var("NQL_WHY_ALONE").is_ok() {
            alone_fails.first().inspect(|f| println!("{}\n", clip(f)));
        }
    }
    println!("{tally:?}");
    let show = std::env::var("NQL_MAINTAIN_SHOW").ok();
    let show = show.and_then(|s| s.parse().ok()).unwrap_or(5);
    assert!(
        failures.is_empty(),
        "{} fail:\n\n{}",
        failures.len(),
        failures[..failures.len().min(show)].join("\n\n")
    );
}
