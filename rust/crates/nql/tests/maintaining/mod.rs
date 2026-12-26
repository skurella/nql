//! Runs a view through random changes of its catalog's values, and compares it
//! with the executor after each step.

#![allow(dead_code)]

pub mod fed;
pub mod generated;
pub mod why;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex};

use nql::change::{apply, diff, Held, Key, Rows};
use nql::error::ExecutionError;
use nql::exec::Executor;
use nql::maintain::{approximately, Moves, SourceChange, SourceId, StepResult, View, ViewOptions};
use nql::package::prelude::*;
use nql::plan::builder::{Builder, Built};
use nql::plan::catalog::SchemaCatalog;
use nql::plan::node::{NodeId, Plan};
use nql::types::element::Kind;
use nql::types::ty::NqlType;

/// A generator that says the same for one seed.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    pub fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }

    pub fn pick<'t, T>(&mut self, items: &'t [T]) -> &'t T {
        &items[self.below(items.len())]
    }
}

/// The values a primitive of each type may become.
#[derive(Default)]
pub struct Pool(HashMap<String, Vec<Value>>);

impl Pool {
    fn gather(&mut self, value: &Value, ty: &NqlType) {
        match (&ty.kind, value) {
            (Kind::Struct(structure), Value::Struct(fields)) => {
                for (value, field) in fields.iter().zip(&structure.fields) {
                    self.gather(value, &field.ty);
                }
            }
            (Kind::List(list), Value::List(items)) => {
                for item in items {
                    self.gather(item, &list.item);
                }
            }
            (Kind::Primitive(primitive), value) if *value != Value::Null => {
                let pool = self.0.entry(primitive.qualified_name().to_string());
                let pool = pool.or_default();
                if pool.len() < 40 {
                    pool.push(value.clone());
                }
            }
            _ => {}
        }
    }

    fn primitive(&self, rng: &mut Rng, name: &str) -> Option<Value> {
        let own = self.0.get(name);
        if let Some(own) = own.filter(|_| rng.one_in(2)) {
            return Some(rng.pick(own).clone());
        }
        Some(match name {
            "int" => Value::Int(*rng.pick(&[0, 1, 1, 2, 3, 5, 7, -2, 100])),
            "float" => {
                Value::Float(*rng.pick(&[0.0, -0.0, 0.1, 1.0, 1.5, 2.0, -2.0, 3.0, 1e9, f64::NAN]))
            }
            "bool" => Value::Bool(rng.one_in(2)),
            "text" => Value::Text((*rng.pick(&["", "a", "b", "x", "1", "12", "open"])).into()),
            _ => return own.map(|own| rng.pick(own).clone()),
        })
    }
}

/// How the sources' lists are changed.
#[derive(Clone, Copy, Debug)]
pub struct Shape {
    /// Lists inside rows have ids of their own, not their indexes.
    pub keyed_inside: bool,
}

pub struct Mutator<'p> {
    pool: &'p Pool,
    shape: Shape,
}

impl Mutator<'_> {
    /// `value`, a list, with new rows: after those there are, or anywhere.
    fn append(
        &self,
        rng: &mut Rng,
        value: &Held,
        ty: &NqlType,
        count: usize,
        moves: Moves,
    ) -> Held {
        let (Kind::List(list), Held::List(rows)) = (&ty.kind, value) else {
            return value.clone();
        };
        let mut rows = rows.clone();
        for _ in 0..count {
            let Some(row) = self.fresh(rng, &list.item) else {
                continue;
            };
            let last = rows.last().map(|(_, place, _)| place);
            let last = last.map_or(0, |place| match place.decode().as_slice() {
                [Value::Int(last)] => *last + 10,
                other => panic!("a place {other:?}"),
            });
            let key = |n: i64| Key::of_value(&Value::Int(n));
            let id = match moves {
                Moves::Appends => loop {
                    let id = key(rng.below(last as usize + 10) as i64);
                    if rows.get(&id).is_none() && rows.occupant(&id).is_none() {
                        break id;
                    }
                },
                _ => key(last),
            };
            rows.insert(id.clone(), id, row);
        }
        Held::List(rows)
    }

    /// A new value of `ty`.
    pub fn fresh(&self, rng: &mut Rng, ty: &NqlType) -> Option<Held> {
        if ty.optional && rng.one_in(4) {
            return Some(Held::Value(Value::Null));
        }
        match &ty.kind {
            Kind::Struct(structure) => {
                let fields = structure.fields.iter();
                let fields: Option<Vec<Held>> =
                    fields.map(|field| self.fresh(rng, &field.ty)).collect();
                Some(Held::Struct(fields?.into()))
            }
            Kind::List(list) => {
                let count = rng.below(4).saturating_sub(1) + usize::from(rng.one_in(3));
                let items: Option<Vec<Held>> =
                    (0..count).map(|_| self.fresh(rng, &list.item)).collect();
                Some(Held::List(self.list(items?)))
            }
            Kind::Primitive(primitive) => self
                .pool
                .primitive(rng, primitive.qualified_name())
                .map(Held::Value),
        }
    }

    /// A list inside a row, of these items.
    fn list(&self, items: Vec<Held>) -> Rows {
        match self.shape.keyed_inside {
            true => keyed(items),
            false => Rows::from_items(items),
        }
    }

    /// `value`, of `ty`, changed somewhere.
    pub fn change(&self, rng: &mut Rng, value: &Held, ty: &NqlType, top: bool) -> Held {
        if rng.one_in(if top { 40 } else { 15 }) {
            if ty.optional && !value.is_null() && rng.one_in(2) {
                return Held::Value(Value::Null);
            }
            if let Some(fresh) = self.fresh(rng, ty) {
                if !top || !matches!(ty.kind, Kind::List(_)) || ty.optional {
                    return fresh;
                }
            }
        }
        match (&ty.kind, value) {
            (Kind::Struct(structure), Held::Struct(fields)) => {
                let mut fields = fields.to_vec();
                for _ in 0..1 + rng.below(2) {
                    if fields.is_empty() {
                        break;
                    }
                    let index = rng.below(fields.len());
                    let ty = &structure.fields[index].ty;
                    fields[index] = self.change(rng, &fields[index], ty, false);
                }
                Held::Struct(fields.into())
            }
            (Kind::List(list), Held::List(rows)) => {
                let by_index = !top && !self.shape.keyed_inside;
                Held::List(self.change_rows(rng, rows, &list.item, by_index))
            }
            _ => self.fresh(rng, ty).unwrap_or_else(|| value.clone()),
        }
    }

    fn change_rows(&self, rng: &mut Rng, rows: &Rows, item: &NqlType, by_index: bool) -> Rows {
        let mut elements: Vec<(Key, Key, Held)> = rows
            .iter()
            .map(|(id, place, value)| (id, place, value.clone()))
            .collect();
        let taken: HashSet<Key> = elements.iter().map(|e| e.1.clone()).collect();
        let ids: HashSet<Key> = elements.iter().map(|e| e.0.clone()).collect();
        let unused = |rng: &mut Rng, used: &HashSet<Key>, len: usize| loop {
            let key = Key::of_value(&Value::Int(rng.below(10 * len + 30) as i64));
            if !used.contains(&key) {
                break key;
            }
        };
        for _ in 0..1 + rng.below(3) {
            let len = elements.len();
            match rng.below(9) {
                // Insert, anywhere.
                0 | 1 if len < 8 => {
                    let Some(value) = self.fresh(rng, item) else {
                        continue;
                    };
                    let used = ids.iter().chain(&taken).cloned();
                    let used = used.chain(elements.iter().flat_map(|e| [e.0.clone(), e.1.clone()]));
                    let used = used.collect();
                    let id = unused(rng, &used, len);
                    let at = rng.below(len + 1);
                    elements.insert(at, (id.clone(), id, value));
                }
                2 | 3 if len > 0 => {
                    elements.remove(rng.below(len));
                }
                4..=6 if len > 0 => {
                    let index = rng.below(len);
                    let value = self.change(rng, &elements[index].2, item, false);
                    elements[index].2 = value;
                }
                // A row that moves.
                7 if len > 1 && !by_index && rng.one_in(2) => {
                    let used = elements.iter().map(|e| e.1.clone()).chain(taken.clone());
                    let used = used.collect();
                    let index = rng.below(len);
                    elements[index].1 = unused(rng, &used, len);
                }
                8 if rng.one_in(4) => elements.clear(),
                _ => {}
            }
        }
        match by_index {
            true => Rows::from_items(elements.into_iter().map(|e| e.2).collect()),
            false => Rows::from_keyed(elements),
        }
    }
}

/// Elements of ids 0, 10, 20, …, each at its id.
fn keyed(items: Vec<Held>) -> Rows {
    Rows::from_keyed(items.into_iter().enumerate().map(|(index, item)| {
        let id = Key::of_value(&Value::Int(10 * index as i64));
        (id.clone(), id, item)
    }))
}

/// `value`, of `ty`, with ids: the top list's apart, so that rows can come
/// between them.
pub fn held(value: &Value, ty: &NqlType, shape: Shape, top: bool) -> Held {
    match (&ty.kind, value) {
        (Kind::Struct(structure), Value::Struct(fields)) => Held::Struct(
            fields
                .iter()
                .zip(&structure.fields)
                .map(|(value, field)| held(value, &field.ty, shape, false))
                .collect(),
        ),
        (Kind::List(list), Value::List(items)) => {
            let items = items.iter();
            let items = items
                .map(|item| held(item, &list.item, shape, false))
                .collect();
            Held::List(match top || shape.keyed_inside {
                true => keyed(items),
                false => Rows::from_items(items),
            })
        }
        (Kind::Primitive(p), Value::Int(n)) if p.qualified_name() == "float" => {
            Held::Value(Value::Float(*n as f64))
        }
        _ => Held::new(value.clone(), ty),
    }
}

/// A reader of a value that a test changes.
#[derive(Clone)]
pub struct Shared(pub Arc<Mutex<Value>>, pub Option<Feed>);

impl Reader for Shared {
    fn read(&self, _keys: &[nql::package::Key], _: &Request, _: &Run) -> Result<Batches> {
        Ok(match &*self.0.lock().unwrap() {
            Value::List(rows) => Batches::of_rows(rows.clone()),
            value => Batches::of_value(value.clone()),
        })
    }

    fn describe(&self, _: &Request) -> String {
        "a test".to_string()
    }

    fn feed(&self) -> Option<Feed> {
        self.1.clone()
    }
}

/// A catalog a test can change: each source's name, type, start value and, where
/// its plan reads it through a link, the value its reader gives.
pub struct World {
    pub catalog: SchemaCatalog,
    pub entries: Vec<Entry>,
}

pub struct Entry {
    /// The name the view's source has.
    pub name: String,
    pub ty: NqlType,
    pub value: Value,
    pub shared: Option<Shared>,
}

impl World {
    /// The sources of a catalog of values.
    pub fn of(catalog: &SchemaCatalog) -> World {
        let entries = catalog.names().iter().map(|name| Entry {
            name: name.clone(),
            ty: catalog.get_type(name).unwrap().clone(),
            value: catalog.get_value(name).unwrap().clone(),
            shared: None,
        });
        World {
            catalog: catalog.clone(),
            entries: entries.collect(),
        }
    }

    pub fn build(&self, query: &str) -> Option<Built> {
        let ast = nql::syntax::parser::parse(query).ok()?;
        let functions = nql::stdlib::function_catalog();
        let types = nql::stdlib::types::type_catalog();
        Builder::new(&self.catalog, &functions, &types)
            .build(&ast)
            .ok()
    }
}

impl Entry {
    pub fn feed(&self) -> Option<Feed> {
        self.shared.as_ref().and_then(|shared| shared.1.clone())
    }
}

/// How a run changes the sources, and what it asks of the view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mode {
    /// How the sources change; the view is told so.
    pub moves: Moves,
    /// Every node is checked. Else only the result's changes are, and the view
    /// keeps only what those need.
    pub checked: bool,
    /// Rows that come are taken as columns where the plan allows.
    pub bulk: bool,
    /// The whole value is asked for too.
    pub whole: bool,
}

const fn mode(moves: Moves, checked: bool, bulk: bool, whole: bool) -> Mode {
    Mode {
        moves,
        checked,
        bulk,
        whole,
    }
}

pub const MODES: [Mode; 6] = [
    mode(Moves::Anything, true, true, true),
    mode(Moves::Grows, true, true, true),
    mode(Moves::Grows, false, true, false),
    mode(Moves::Grows, false, false, false),
    mode(Moves::Appends, false, true, false),
    mode(Moves::Grows, false, true, true),
];

impl World {
    /// Whether a source of it is read from a log.
    pub fn fed(&self) -> bool {
        self.entries.iter().any(|entry| entry.feed().is_some())
    }
}

/// What the runs did.
#[derive(Default, Debug)]
pub struct Tally {
    /// The runs whose view takes rows as columns.
    pub column_runs: usize,
    pub queries: usize,
    pub not_built: usize,
    pub runs: usize,
    pub steps: usize,
    pub error_steps: usize,
}

/// The same view, saved and made anew from what was saved after every step: it
/// gives what one that never stopped does.
type NewView =
    fn(&Plan, NodeId, &SchemaCatalog, ViewOptions) -> std::result::Result<View, ExecutionError>;

struct Restarted<'w> {
    new: NewView,
    /// Whether it takes rows as columns where it can, as the view it follows.
    bulk: bool,
    options: ViewOptions,
    built: &'w Built,
    catalog: &'w SchemaCatalog,
    view: View,
    saved: BTreeMap<(String, Vec<u8>), Vec<u8>>,
}

impl<'w> Restarted<'w> {
    fn new(
        new: NewView,
        options: ViewOptions,
        built: &'w Built,
        catalog: &'w SchemaCatalog,
        bulk: bool,
    ) -> std::result::Result<Self, String> {
        let mut view = new(&built.plan, built.root, catalog, options).map_err(|e| e.0)?;
        if !bulk {
            view.without_bulk();
        }
        view.note_changes();
        Ok(Restarted {
            new,
            bulk,
            options,
            built,
            catalog,
            view,
            saved: BTreeMap::new(),
        })
    }

    fn step(
        &mut self,
        changes: Vec<(SourceId, SourceChange)>,
        expected: &StepResult,
    ) -> std::result::Result<(), String> {
        let given = self.view.step(changes).map_err(|e| e.0)?;
        if given.change != expected.change || given.error != expected.error {
            return Err(format!(
                "after a restart\nexpected {expected:?}\ngot      {given:?}"
            ));
        }
        for entry in self.view.changes() {
            let at = (entry.node, entry.key);
            match entry.value {
                Some(value) => {
                    self.saved.insert(at, value);
                }
                None => {
                    if self.saved.remove(&at).is_none() {
                        return Err(format!("removes an entry that was not saved: {at:?}"));
                    }
                }
            }
        }
        let new = self.new;
        let mut view = new(
            &self.built.plan,
            self.built.root,
            self.catalog,
            self.options,
        )
        .map_err(|e| e.0)?;
        if !self.bulk {
            view.without_bulk();
        }
        let entries = self.saved.iter();
        view.load(entries.map(|((node, key), value)| (node.clone(), key.clone(), value.clone())))
            .map_err(|e| e.0)?;
        view.note_changes();
        self.view = view;
        Ok(())
    }
}

/// One query over `world`, through `steps` random changes; what went wrong.
pub fn run(
    world: &World,
    query: &str,
    mode: Mode,
    seed: u64,
    steps: usize,
    tally: &mut Tally,
) -> std::result::Result<(), String> {
    let mut log = Vec::new();
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        follow(world, query, mode, seed, steps, tally, &mut log)
    }));
    let failure = match outcome {
        Ok(Ok(())) => return Ok(()),
        Ok(Err(failure)) => failure,
        Err(panic) => {
            let message = panic.downcast_ref::<String>().cloned();
            let message = message.or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()));
            format!("panic: {}", message.unwrap_or_default())
        }
    };
    let last = log.join("\n");
    let clip = |text: &str| text.chars().take(1500).collect::<String>();
    Err(format!(
        "query {query}\nseed {seed}, {mode:?}\n{}\n{}",
        clip(&last),
        clip(&failure)
    ))
}

fn follow(
    world: &World,
    query: &str,
    mode: Mode,
    seed: u64,
    steps: usize,
    tally: &mut Tally,
    log: &mut Vec<String>,
) -> std::result::Result<(), String> {
    let built = world.build(query).expect("a query that builds");
    let shape = Shape {
        keyed_inside: seed.is_multiple_of(2),
    };
    let mut pool = Pool::default();
    for entry in &world.entries {
        pool.gather(&entry.value, &entry.ty);
    }
    let mutator = Mutator { pool: &pool, shape };
    let mut rng = Rng::new(seed ^ 0x5EED);

    // Each source's value as the test holds it.
    let mut values: Vec<Held> = world
        .entries
        .iter()
        .map(|e| {
            let value = held(&e.value, &e.ty, shape, true);
            match (&value, mode.moves) {
                (_, Moves::Anything) => value,
                // A log may start with few rows, or none.
                (Held::List(rows), _) => {
                    let kept = Rng::new(seed ^ 0xF00D).below(rows.len() + 1);
                    let rows = rows.iter().take(kept);
                    Held::List(Rows::from_keyed(
                        rows.map(|(id, place, value)| (id, place, value.clone())),
                    ))
                }
                _ => value,
            }
        })
        .collect();
    let publish = |values: &[Held]| -> SchemaCatalog {
        let mut catalog = world.catalog.clone();
        for (entry, value) in world.entries.iter().zip(values) {
            match &entry.shared {
                Some(shared) => *shared.0.lock().unwrap() = value.to_value(),
                None => catalog.register(&entry.name, entry.ty.clone(), value.to_value()),
            }
        }
        catalog
    };
    publish(&values);

    // A view of logs can be told that no other source changes, as their
    // readers say; then the test changes the logs only.
    let frozen = world.fed() && seed % 2 == 1;
    let options = ViewOptions {
        whole: mode.checked || mode.whole,
        moves: (!frozen).then_some(mode.moves),
        every_node: mode.checked,
    };
    // Odd pairs of seeds run the plan without the optional rewrites.
    let new: NewView = match (seed / 2) % 2 {
        0 => View::new,
        _ => View::as_built,
    };
    let mut view = new(&built.plan, built.root, &world.catalog, options).map_err(|e| e.0)?;
    if !mode.bulk {
        view.without_bulk();
    }
    if view.takes_columns() {
        tally.column_runs += 1;
    }
    let sources: Vec<(SourceId, usize)> = view
        .sources()
        .map(|source| {
            // A fed source is found by its table; a source read only through a
            // to-one link has that link's name.
            let name = source.feed.map_or(source.name, |feed| &feed.table);
            let entry = world
                .entries
                .iter()
                .position(|e| e.name == name || e.name == format!("{name}s"));
            (source.id, entry.expect("a source of the world"))
        })
        .collect();
    for (at, (_, entry)) in sources.iter().enumerate() {
        let twice = sources[at + 1..].iter().any(|(_, other)| other == entry);
        assert!(!twice, "one table is two sources");
    }
    // The rows of each fed source, as its table holds them.
    let mut tables: Vec<Option<fed::Table>> = world
        .entries
        .iter()
        .map(|entry| entry.feed().map(|feed| fed::Table::new(entry, feed)))
        .collect();
    for (value, table) in values.iter_mut().zip(&tables) {
        if let Some(table) = table {
            *value = table.value();
        }
    }
    publish(&values);
    // Fed sources start from their log's rows, or are read.
    let from_log = seed % 3 != 2;

    let mut restarted = Restarted::new(new, options, &built, &world.catalog, mode.bulk)?;
    let ty = built.plan.ty(built.root);
    let mut result = Held::Value(Value::Null);
    for step in 0..=steps {
        let changes = match step {
            0 => sources
                .iter()
                .filter_map(|&(id, entry)| match &tables[entry] {
                    Some(table) => from_log.then(|| (id, table.start())),
                    None => Some((id, SourceChange::Value(values[entry].clone()))),
                })
                .collect(),
            _ => {
                let mut changes = Vec::new();
                for &(id, entry) in &sources {
                    if !rng.one_in(1 + sources.len() / 2) {
                        continue;
                    }
                    let ty = &world.entries[entry].ty;
                    if let Some(table) = &mut tables[entry] {
                        let change = table.change(&mut rng, &mutator);
                        values[entry] = table.value();
                        changes.push((id, SourceChange::Table(change)));
                        continue;
                    }
                    if frozen {
                        continue;
                    }
                    let new = match mode.moves {
                        Moves::Anything => mutator.change(&mut rng, &values[entry], ty, true),
                        // Batches of several sizes; checking every node
                        // costs too much for large ones.
                        moves => {
                            let count = match mode.checked {
                                true => 1 + rng.below(3),
                                false => *rng.pick(&[0, 1, 1, 2, 2, 3, 30]),
                            };
                            mutator.append(&mut rng, &values[entry], ty, count, moves)
                        }
                    };
                    if let Some(change) = diff(&values[entry], &new) {
                        values[entry] =
                            apply(&values[entry], &change).map_err(|e| e.to_string())?;
                        // Now and then the whole value, for the view to compare.
                        let whole = mode.moves == Moves::Anything;
                        changes.push(match whole && rng.one_in(6) {
                            true => (id, SourceChange::Value(values[entry].clone())),
                            false => (id, SourceChange::Change(change)),
                        });
                    }
                }
                changes
            }
        };
        log.clear();
        log.push(format!("step {step}: {changes:?}"));
        let catalog = publish(&values);
        let expected = Executor::new(&catalog).execute(&built.plan, built.root);
        let given = view.step(changes.clone()).map_err(|e| e.0)?;
        restarted.step(changes, &given)?;
        tally.steps += 1;
        if let Some(change) = &given.change {
            result = apply(&result, change).map_err(|e| format!("{e}\nchange {change:?}"))?;
        }
        match (&expected, &given.error) {
            (Ok(expected), None) => {
                if !approximately(&result.to_value(), expected) {
                    return Err(format!(
                        "of {ty:?}\nexpected {expected:?}\ngot      {:?}\nchange {:?}",
                        result.to_value(),
                        given.change
                    ));
                }
            }
            (Err(_), Some(_)) => tally.error_steps += 1,
            (Ok(expected), Some(error)) => {
                return Err(format!("expected {expected:?}\ngot the error {error}"));
            }
            (Err(error), None) => {
                return Err(format!(
                    "expected the error {error}\ngot {:?}",
                    result.to_value()
                ));
            }
        }
        if mode.checked {
            view.check_nodes()?;
        } else if !mode.whole {
            continue;
        }

        // What was given, step by step, is what the view holds, ids and all.
        if given.error.is_none() && result != view.value() {
            return Err(format!(
                "given {result:?}
looked up {:?}",
                view.value()
            ));
        }
    }
    Ok(())
}
