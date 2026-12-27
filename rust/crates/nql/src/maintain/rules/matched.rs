//! A match: each donor row's rows of the target, those of its key.
//!
//! `K` is the donor's axes, `depth` of them; the target and its keys have only
//! the first `zip_depth`, and are outer inputs. Kept, under the row of those:
//! the target's rows by their key and place, and the donors by their key. A
//! change of the target touches the donors of the keys it changes, before or
//! after. A donor's rows were there where their keys equal before, and are
//! where they equal after.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};

use super::{absence, entry, extend, rows, way, At, Forward, Keeping, Look, Rule, Updated, When};
use crate::change::{diff, Change, Entry, Held, Key, Step};
use crate::exec::read::missing;
use crate::maintain::motion::{spread, Inside, ListMotion, Motion};
use crate::maintain::tables::{path_key, Kept, Saved, Table};
use crate::plan::keys;
use crate::plan::node::{MatchRows, NodeId, NodeKind, Plan};
use crate::types::decimal::Decimal;
use crate::types::element::PrimitiveType;
use crate::types::time::Timestamp;
use crate::types::ty::element_kind;
use crate::types::ty::{strip, NqlType};
use crate::types::value::Value;

/// One key of one row.
#[derive(PartialEq)]
enum Part {
    /// A value that rows can be matched by.
    Is(Key),
    /// A null or NaN, which equals nothing.
    Nothing,
    Error(Value),
}

/// The key of a value that is equal to another's where `ValueKey::matching`
/// is: numbers by value, and a date as its midnight.
fn matching_key(value: &Value) -> Key {
    let number = match value {
        Value::Int(n) => Some(Decimal::from_i128(i128::from(*n))),
        Value::Decimal(d) => Some(*d),
        Value::Float(x) => Decimal::from_f64(*x),
        _ => None,
    };
    if let Some(number) = number {
        return Key::of_value(&Value::Decimal(number.normalized()));
    }
    match value {
        Value::Date(days) => Key::of_value(&Value::Timestamp(Timestamp::from_date(*days))),
        other => Key::of_value(other),
    }
}

fn primitive(plan: &Plan, node: NodeId) -> &PrimitiveType {
    let element = element_kind(plan.ty(node)).as_primitive();
    element.expect("a match's key is a scalar")
}

/// The one key of a row's parts, where every part is a value.
fn whole_key(parts: &[Part]) -> Option<Key> {
    let keys = parts.iter().map(|part| match part {
        Part::Is(key) => Some(key.clone()),
        Part::Nothing | Part::Error(_) => None,
    });
    keys.collect::<Option<Vec<_>>>()
        .map(|keys| Key::tuple(&keys))
}

/// The error the equality of one pair of rows is, if it is one: every key is
/// equal or an error, and one is an error.
fn pair_error(target: &[Part], donor: &[Part]) -> Option<Value> {
    let mut error = None;
    for (target, donor) in target.iter().zip(donor) {
        match (target, donor) {
            (Part::Error(found), _) | (_, Part::Error(found)) => {
                error.get_or_insert_with(|| found.clone());
            }
            (Part::Is(a), Part::Is(b)) if a == b => {}
            _ => return None,
        }
    }
    error
}

/// What a donor row has.
enum Leaf {
    /// A null or an error in place of rows.
    Is(Value),
    /// The target's rows of a key; none without one.
    Rows(Option<Key>),
    /// The one row of a link to one.
    One(Key),
}

/// What a step changed of the target under one row of its axes: the ids by
/// each key they had or have.
type Changed = HashMap<Key, Vec<Key>>;

pub(super) struct Matched {
    zip_depth: usize,
    depth: usize,
    /// Neither the target nor its keys change, so no donor is looked for.
    fixed: bool,
    /// The donor, then its keys.
    inputs: Vec<NodeId>,
    /// The target, then its keys.
    outer: Vec<NodeId>,
    kind: MatchRows,
    /// The type of the node at one donor row.
    element: NqlType,
    /// For each pair of keys, whether the two are compared as floats.
    floats: Vec<bool>,
    /// Row, key and place: the target row's id and place.
    target: Table<(Key, Key)>,
    /// Row and place, for a filter: a target row with an error in a key.
    errors: Table<Key>,
    /// Row, key and the donor's path from it.
    donors: Table<()>,
    /// Row and the donor's path, for a filter: a donor without a key, and
    /// whether one is an error.
    keyless: Table<bool>,
    changed: RefCell<HashMap<Key, Changed>>,
}

impl Matched {
    pub fn new(plan: &Plan, node: NodeId) -> Matched {
        let NodeKind::Match {
            target,
            donor,
            zip_depth,
            depth,
            on,
            rows,
        } = plan.kind(node)
        else {
            panic!("not a match");
        };
        let mut inputs = vec![*donor];
        inputs.extend(on.iter().map(|&(_, donor)| donor));
        let mut outer = vec![*target];
        outer.extend(on.iter().map(|&(target, _)| target));
        Matched {
            zip_depth: *zip_depth,
            depth: *depth,
            fixed: false,
            inputs,
            outer,
            kind: rows.clone(),
            element: strip(plan.ty(node), *depth).clone(),
            floats: on
                .iter()
                .map(|&(target, donor)| {
                    keys::as_floats(primitive(plan, target), primitive(plan, donor))
                })
                .collect(),
            target: Table::default(),
            errors: Table::default(),
            donors: Table::default(),
            keyless: Table::default(),
            changed: RefCell::default(),
        }
    }

    fn filters(&self) -> bool {
        matches!(self.kind, MatchRows::All)
    }

    /// The value of the `column`th key, as a link and `=` match it
    /// (`plan::keys`).
    fn part(&self, value: &Held, column: usize) -> Part {
        let float = self.floats[column];
        match value.to_value() {
            error @ Value::Error(_) => Part::Error(error),
            Value::Null => Part::Nothing,
            Value::Float(x) if x.is_nan() => Part::Nothing,
            Value::Int(n) if float => Part::Is(matching_key(&Value::Float(n as f64))),
            Value::Decimal(d) if float => Part::Is(matching_key(&Value::Float(d.to_f64()))),
            value => Part::Is(matching_key(&value)),
        }
    }

    /// The keys of the donor row at `row`.
    fn donor_parts(&self, row: &[Key], look: &Look, when: When) -> Vec<Part> {
        let path = way(row);
        let keys = self.inputs[1..].iter();
        keys.enumerate()
            .map(|(column, &key)| self.part(&look.get(key, &path, when), column))
            .collect()
    }

    /// The keys of the target's row `id`, under the row `above`.
    fn target_parts(&self, above: &[Key], id: &Key, look: &Look, when: When) -> Vec<Part> {
        let path = extend(&way(above), &[Step::Id(id.clone())]);
        let keys = self.outer[1..].iter();
        keys.enumerate()
            .map(|(column, &key)| self.part(&look.get(key, &path, when), column))
            .collect()
    }

    /// The target's rows of `key` under `above`, as (id, place), by place.
    fn found(&self, above: &[Key], key: &Key, when: When) -> Vec<(Key, Key)> {
        let prefix = path_key(above).join(key);
        let found = self.target.under(when, &prefix).into_iter();
        found.map(|(_, row)| row).collect()
    }

    /// What the donor row `row` has.
    fn leaf(&self, row: &[Key], look: &Look, when: When) -> Leaf {
        let above = &row[..self.zip_depth];
        let path = way(row);
        // A link reads each donor struct, and only where it is one.
        if !self.filters() {
            if let Some(value) = look.absent(self.inputs[0], &path, when) {
                return Leaf::Is(value);
            }
        }
        // A target list that is null or an error stays so.
        if let Some(value) = look.absent(self.outer[0], &way(above), when) {
            return Leaf::Is(value);
        }
        let parts = self.donor_parts(row, look, when);
        match &self.kind {
            MatchRows::All => match self.filter_error(above, &parts, look, when) {
                Some(error) => Leaf::Is(error),
                None => Leaf::Rows(whole_key(&parts)),
            },
            MatchRows::Linked(_) | MatchRows::First(_) => {
                for part in &parts {
                    if let Part::Error(error) = part {
                        return Leaf::Is(error.clone());
                    }
                }
                let key = whole_key(&parts);
                let MatchRows::First(link) = &self.kind else {
                    return Leaf::Rows(key);
                };
                let first = key.and_then(|key| {
                    let prefix = path_key(above).join(&key);
                    self.target.first_under(when, &prefix)
                });
                if let Some((_, (id, _))) = first {
                    return Leaf::One(id);
                }
                // A null in the key has no row to miss.
                let values: Vec<Value> = self.inputs[1..]
                    .iter()
                    .map(|&key| look.get(key, &path, when).to_value())
                    .collect();
                if values.contains(&Value::Null) || link.ty.optional {
                    return Leaf::Is(Value::Null);
                }
                Leaf::Is(Value::Error(missing(link, &values).into()))
            }
        }
    }

    /// The error a filter of the target by the donor's keys is: that of the
    /// first pair of rows, by place, that is one.
    fn filter_error(
        &self,
        above: &[Key],
        donor: &[Part],
        look: &Look,
        when: When,
    ) -> Option<Value> {
        let failed = donor.iter().any(|part| matches!(part, Part::Error(_)));
        let suspects: Vec<Key> = if failed {
            // A donor key that is an error may meet any target row.
            let ids = look.ids(self.outer[0], &way(above), when);
            ids.into_iter().map(|(id, _)| id).collect()
        } else {
            let found = self.errors.under(when, &path_key(above)).into_iter();
            found.map(|(_, id)| id).collect()
        };
        suspects
            .iter()
            .find_map(|id| pair_error(&self.target_parts(above, id, look, when), donor))
    }

    fn element(&self, above: &[Key], id: &Key, look: &Look, when: When) -> Held {
        let path = extend(&way(above), &[Step::Id(id.clone())]);
        look.get(self.outer[0], &path, when)
    }

    /// Keeps the target's row `id`, at `place`, under `above`.
    fn index(&self, above: &[Key], id: &Key, place: &Key, parts: &[Part]) {
        let above = path_key(above);
        if let Some(key) = whole_key(parts) {
            let at = above.join(&key).join(place);
            self.target.insert(at, (id.clone(), place.clone()));
        } else if self.filters() && parts.iter().any(|p| matches!(p, Part::Error(_))) {
            self.errors.insert(above.join(place), id.clone());
        }
    }

    /// Keeps the donor row `row` by its keys, or drops it.
    fn note_donor(&self, row: &[Key], parts: &[Part], kept: bool) {
        if self.fixed {
            return;
        }
        let above = path_key(&row[..self.zip_depth]);
        let below = path_key(&row[self.zip_depth..]);
        if let Some(key) = whole_key(parts) {
            let at = above.join(&key).join(&below);
            match kept {
                true => self.donors.insert(at, ()),
                false => self.donors.remove(&at),
            }
        } else if self.filters() {
            let failed = parts.iter().any(|p| matches!(p, Part::Error(_)));
            match kept {
                true => self.keyless.insert(above.join(&below), failed),
                false => self.keyless.remove(&above.join(&below)),
            }
        }
    }

    /// The paths from the row `above` of the donors in `keys`, under `prefix`.
    fn donor_rows(&self, above: &[Key], key: Option<&Key>) -> Vec<Vec<Key>> {
        let prefix = path_key(above);
        let prefix = match key {
            Some(key) => prefix.join(key),
            None => prefix,
        };
        let found = self.donors.under(When::After, &prefix).into_iter();
        found
            .map(|(at, ())| {
                let rest = at.strip_prefix(&prefix).expect("under the prefix");
                let mut parts = rest.components();
                // Past the row come the donor's key, where not said, and path.
                let skip = parts.len() - (self.depth - self.zip_depth);
                parts.split_off(skip)
            })
            .collect()
    }
}

impl Rule for Matched {
    fn keeping(&self) -> Option<(&'static str, Keeping)> {
        Some(("the rows matched by key", Keeping::Elements))
    }

    /// Rows of the output are the donor's, each with the target rows of its
    /// key, which come, go and change as those do and as keys change.
    fn motion(&self, inputs: &[&Motion]) -> Option<Motion> {
        if !inputs.iter().any(|input| input.changes()) {
            return None;
        }
        let keys = self.inputs.len();
        let (donor, target) = (inputs[0], inputs[keys]);
        let mut under = target.clone();
        for _ in 0..self.zip_depth {
            under = *under.rows().element;
        }
        let rows = under.rows();
        // Another target row, or none, can come to answer a donor's key.
        let rekeyed = inputs[1..keys].iter().any(|key| key.stirs(self.depth))
            || inputs[keys + 1..]
                .iter()
                .any(|key| key.disturbs(self.zip_depth));
        let leaf = match &self.kind {
            MatchRows::First(_) => Motion::anything(&self.element),
            _ => Motion {
                replaced: under.replaced || rekeyed,
                fails: self.filters() && (rekeyed || donor.changes() || target.changes()),
                inside: Inside::List(ListMotion {
                    anywhere: rows.anywhere || rekeyed,
                    go: rows.go || rekeyed,
                    ..rows
                }),
            },
        };
        Some(spread(donor, self.depth, &leaf))
    }

    /// The donor's rows and keys are read where the target changes under them;
    /// the target's where a donor row can come, and where a target row changes.
    fn needs(&self, inputs: &[&Motion], needed: bool) -> Vec<bool> {
        let keys = self.inputs.len();
        let (donor, target) = (inputs[0], inputs[keys]);
        let touched = target.stirs(self.zip_depth) || donor.disturbs(self.depth);
        let comes = donor.changes() || target.disturbs(self.zip_depth);
        (0..inputs.len())
            .map(|at| needed || if at < keys { touched } else { comes })
            .collect()
    }

    fn settle(&mut self, inputs: &[&Motion], _needed: bool) {
        // The donor, then its keys; the target, then its keys.
        let target = &inputs[self.inputs.len()..];
        self.fixed = !target.iter().any(|input| input.changes());
    }

    fn kept(&self) -> Kept {
        self.target.kept() + self.errors.kept() + self.donors.kept() + self.keyless.kept()
    }

    fn depth(&self) -> usize {
        self.depth
    }

    fn inputs(&self) -> &[NodeId] {
        &self.inputs
    }

    /// The keys of both sides.
    fn chooses(&self) -> Vec<NodeId> {
        let keys = self.inputs[1..].iter().chain(&self.outer[1..]);
        keys.copied().collect()
    }

    fn outer(&self) -> Option<(usize, &[NodeId])> {
        Some((self.zip_depth, &self.outer))
    }

    fn keeps(&self) -> bool {
        true
    }

    /// A donor is kept by its key before the rest of its path.
    fn keyed_by_row(&self) -> bool {
        false
    }

    fn tables(&self) -> Vec<(&'static str, Saved<'_>)> {
        vec![
            ("target", Saved::Pairs(&self.target)),
            ("errors", Saved::Keys(&self.errors)),
            ("donors", Saved::Marks(&self.donors)),
            ("keyless", Saved::Flags(&self.keyless)),
        ]
    }

    fn begin(&self) {
        self.target.begin();
        self.errors.begin();
        self.donors.begin();
        self.keyless.begin();
        self.changed.borrow_mut().clear();
    }

    fn value(&self, at: At, look: &Look, when: When) -> Held {
        let above = &at.row[..self.zip_depth];
        match self.leaf(at.row, look, when) {
            Leaf::Is(value) => Held::Value(value),
            Leaf::One(id) => self.element(above, &id, look, when),
            Leaf::Rows(key) => {
                let found = key.map(|key| self.found(above, &key, when));
                let elements = found.into_iter().flatten().map(|(id, place)| {
                    let value = self.element(above, &id, look, when);
                    (id, place, value)
                });
                Held::List(rows(elements.collect()))
            }
        }
    }

    /// A matched row, or what is in it, is the target's.
    fn forward(&self, at: At, rest: &[Step], look: &Look, when: When) -> Option<Forward> {
        let above = way(&at.row[..self.zip_depth]);
        let (id, rest) = match &self.kind {
            MatchRows::First(_) => match self.leaf(at.row, look, when) {
                Leaf::One(id) => (id, rest),
                Leaf::Is(_) | Leaf::Rows(_) => return None,
            },
            _ => match rest.split_first() {
                Some((Step::Id(id), rest)) => (id.clone(), rest),
                _ => return None,
            },
        };
        let element = extend(&above, &[Step::Id(id)]);
        Some(Forward::Value(self.outer[0], extend(&element, rest)))
    }

    fn absent(&self, at: At, _rest: &[Step], look: &Look, when: When) -> Option<Value> {
        match self.leaf(at.row, look, when) {
            Leaf::Is(value) => absence(&Held::Value(value)),
            Leaf::Rows(_) | Leaf::One(_) => None,
        }
    }

    fn place(&self, at: At, _rest: &[Step], id: &Key, look: &Look, when: When) -> Option<Key> {
        let Leaf::Rows(Some(key)) = self.leaf(at.row, look, when) else {
            return None;
        };
        let above = &at.row[..self.zip_depth];
        let place = look.place(self.outer[0], &way(above), id, when)?;
        let kept = whole_key(&self.target_parts(above, id, look, when))? == key;
        kept.then_some(place)
    }

    fn outer_insert(&self, at: At, look: &Look) {
        let path = way(at.row);
        if look.absent(self.outer[0], &path, When::After).is_some() {
            return;
        }
        // The rows and their keys, each read whole.
        let target = look.get(self.outer[0], &path, When::After);
        let keys: Vec<Held> = self.outer[1..]
            .iter()
            .map(|&key| look.get(key, &path, When::After))
            .collect();
        let Held::List(target) = target else {
            panic!("the target of a match is {target:?}");
        };
        let mut columns: Vec<_> = keys
            .iter()
            .map(|column| match column {
                Held::List(found) => found.values(),
                other => panic!("the keys of a match's target are {other:?}"),
            })
            .collect();
        for (id, place, _) in target.iter() {
            let parts: Vec<Part> = columns
                .iter_mut()
                .enumerate()
                .map(|(at, column)| self.part(column.next().expect("a key per row"), at))
                .collect();
            self.index(at.row, &id, &place, &parts);
        }
    }

    fn outer_remove(&self, at: At) {
        self.target.remove_under(&path_key(at.row));
        self.errors.remove_under(&path_key(at.row));
    }

    fn outer_update(&self, at: At, changes: &[Option<&Change>], look: &Look) -> Vec<Vec<Key>> {
        let above = at.row;
        let ids: BTreeSet<Key> = changes
            .iter()
            .filter_map(|change| match change {
                Some(Change::List(list)) => Some(list.entries()),
                _ => None,
            })
            .flatten()
            .map(|(id, _)| id.clone())
            .collect();

        // What each row was goes before what it is comes: places change hands.
        let path = way(above);
        let row = |id: &Key, when: When| {
            let place = look.place(self.outer[0], &path, id, when)?;
            Some((place, self.target_parts(above, id, look, when)))
        };
        let mut changed = Changed::new();
        let mut errored = false;
        let mut note = |id: &Key, parts: &[Part]| {
            if let Some(key) = whole_key(parts) {
                let ids = changed.entry(key).or_default();
                if ids.last() != Some(id) {
                    ids.push(id.clone());
                }
            }
            errored |= parts.iter().any(|p| matches!(p, Part::Error(_)));
        };
        let mut after = Vec::new();
        for id in &ids {
            if let Some((place, parts)) = row(id, When::Before) {
                note(id, &parts);
                let prefix = path_key(above);
                match whole_key(&parts) {
                    Some(key) => self.target.remove(&prefix.join(&key).join(&place)),
                    None => self.errors.remove(&prefix.join(&place)),
                }
            }
            if let Some((place, parts)) = row(id, When::After) {
                note(id, &parts);
                after.push((id.clone(), place, parts));
            }
        }
        for (id, place, parts) in after {
            self.index(above, &id, &place, &parts);
        }

        // The donors of the keys that changed, and those an error reaches.
        let mut touched: BTreeSet<Vec<Key>> = BTreeSet::new();
        for key in changed.keys() {
            touched.extend(self.donor_rows(above, Some(key)));
        }
        if self.filters() {
            let errored = errored && !ids.is_empty();
            if errored {
                touched.extend(self.donor_rows(above, None));
            }
            let prefix = path_key(above);
            for (at, failed) in self.keyless.under(When::After, &prefix) {
                if failed || errored {
                    let rest = at.strip_prefix(&prefix).expect("under the prefix");
                    touched.insert(rest.components());
                }
            }
        }
        self.changed.borrow_mut().insert(path_key(above), changed);
        touched.into_iter().collect()
    }

    fn insert(&self, at: At, look: &Look) -> Held {
        self.keep(at, look);
        look.get(at.node, &way(at.row), When::After)
    }

    fn keep(&self, at: At, look: &Look) {
        let parts = self.donor_parts(at.row, look, When::After);
        self.note_donor(at.row, &parts, true);
    }

    fn remove(&self, at: At, look: &Look) {
        let parts = self.donor_parts(at.row, look, When::Before);
        self.note_donor(at.row, &parts, false);
    }

    fn update(&self, at: At, changes: &[Option<&Change>], look: &Look) -> Updated {
        // A donor whose keys changed moves in the index.
        if changes[1..self.inputs.len()].iter().any(Option::is_some) {
            let before = self.donor_parts(at.row, look, When::Before);
            let after = self.donor_parts(at.row, look, When::After);
            if before != after {
                self.note_donor(at.row, &before, false);
                self.note_donor(at.row, &after, true);
            }
        }

        let above = &at.row[..self.zip_depth];
        let before = self.leaf(at.row, look, When::Before);
        match (before, self.leaf(at.row, look, When::After)) {
            (Leaf::Rows(before), Leaf::Rows(after)) => {
                let mut touched = Vec::new();
                if before != after {
                    for (key, when) in [(&before, When::Before), (&after, When::After)] {
                        let found = key.iter().flat_map(|key| self.found(above, key, when));
                        touched.extend(found.map(|(id, _)| id));
                    }
                }
                if let Some(changed) = self.changed.borrow().get(&path_key(above)) {
                    let keys = [before, after];
                    let ids = keys.iter().flatten().filter_map(|key| changed.get(key));
                    touched.extend(ids.flatten().cloned());
                }
                Updated::Touched(touched)
            }
            _ => {
                // A value, one row, or a list in place of either.
                let row = way(at.row);
                let before = look.get(at.node, &row, When::Before);
                let after = look.get(at.node, &row, When::After);
                Updated::Change(diff(&before, &after))
            }
        }
    }

    fn element_change(
        &self,
        _at: At,
        id: &Key,
        changes: &[Option<&Change>],
        _look: &Look,
    ) -> Option<Change> {
        // A matched row changes as the target's row does.
        match entry(changes[self.inputs.len()], id) {
            Some(Entry::Update { change, .. }) => change.clone(),
            _ => None,
        }
    }
}
