//! A match: each donor row's rows of the target, those of its key.
//!
//! `K` is the donor's axes, `depth` of them; the target and its keys have only
//! the first `zip_depth`, and are outer inputs. Kept, under the row of those:
//! the target's rows by their key and place, and the donors by their key. A
//! change of the target touches the donors of the keys it changes, before or
//! after. A donor's rows were there where their keys equal before, and are
//! where they equal after.
//!
//! Where the match has bounds, the target's rows of a key are kept by the
//! bounded value, so that a donor reads only those within its bounds; and the
//! donors by one of their bounds, so that a changed target row finds only
//! those it can be within.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};

use super::{absence, entry, extend, rows, way, At, Forward, Keeping, Look, Rule, Updated, When};
use crate::change::{diff, Change, Entry, Held, Key, Step};
use crate::exec::read::missing;
use crate::maintain::motion::{spread, Inside, ListMotion, Motion};
use crate::maintain::tables::{path_key, Kept, Saved, Table};
use crate::plan::keys;
use crate::plan::node::{Compared, MatchRows, NodeId, NodeKind, Plan};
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
    /// The target's rows of a key, within bounds; none without one.
    Rows(Option<Sought>),
    /// The one row of a link to one.
    One(Key),
}

/// The rows of the target that a donor row has.
#[derive(PartialEq)]
struct Sought {
    key: Key,
    /// Each bound's value; None for a null or an error, which leaves out
    /// nothing.
    bounds: Vec<Option<Value>>,
}

/// What a donor row is matched by.
#[derive(PartialEq)]
struct Donor {
    parts: Vec<Part>,
    bounds: Vec<Option<Value>>,
}

/// What a step changed of the target under one row of its axes: by each key
/// that rows had or have, their ids and bounded values.
type Changed = HashMap<Key, Vec<(Key, Option<Value>)>>;

/// A bounded value or a bound that there is.
fn bound_value(value: &Held) -> Option<Value> {
    match value.to_value() {
        Value::Null | Value::Error(_) => None,
        value => Some(value),
    }
}

/// Where a value of a type that can be subtracted lies.
fn instant(value: &Value) -> Option<i128> {
    match value {
        Value::Int(n) => Some(i128::from(*n)),
        Value::Date(days) => Some(i128::from(*days)),
        Value::Timestamp(t) => Some(i128::from(t.secs) * 1_000_000_000 + i128::from(t.nanos)),
        _ => None,
    }
}

/// `value` moved up by `by` of its units; None past what its type holds.
fn moved(value: &Value, by: i128) -> Option<Value> {
    let at = instant(value)?.checked_add(by)?;
    match value {
        Value::Int(_) => i64::try_from(at).ok().map(Value::Int),
        Value::Date(_) => i32::try_from(at).ok().map(Value::Date),
        Value::Timestamp(_) => Some(Value::Timestamp(Timestamp {
            secs: i64::try_from(at.div_euclid(1_000_000_000)).ok()?,
            nanos: u32::try_from(at.rem_euclid(1_000_000_000)).ok()?,
        })),
        _ => None,
    }
}

/// The part of a key that sets those with a value apart from those without.
fn rank(present: bool) -> Key {
    Key::of_value(&Value::Int(i64::from(present)))
}

/// A key part after every other.
fn last() -> Key {
    Key::of_value(&Value::Null)
}

pub(super) struct Matched {
    zip_depth: usize,
    depth: usize,
    /// Neither the target nor its keys change, so no donor is looked for.
    fixed: bool,
    /// The donor, then its keys, then its bounds.
    inputs: Vec<NodeId>,
    /// The target, then its keys, then its bounded value.
    outer: Vec<NodeId>,
    /// How the bounded value stands to each bound; empty without bounds.
    bounds: Vec<Compared>,
    kind: MatchRows,
    /// The type of the node at one donor row.
    element: NqlType,
    /// For each pair of keys, whether the two are compared as floats.
    floats: Vec<bool>,
    /// Row, key and place, or with bounds the bounded value and place: the
    /// target row's id and place.
    target: Table<(Key, Key)>,
    /// Row: how far the bound that donors are kept by lies from the other
    /// way's, at most; null where some donor has none.
    widest: Table<Value>,
    /// Row and place, for a filter: a target row with an error in a key.
    errors: Table<Key>,
    /// Row, key, with bounds one of the donor's, and the donor's path from the
    /// row.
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
            within,
            rows,
        } = plan.kind(node)
        else {
            panic!("not a match");
        };
        let mut inputs = vec![*donor];
        inputs.extend(on.iter().map(|&(_, donor)| donor));
        let mut outer = vec![*target];
        outer.extend(on.iter().map(|&(target, _)| target));
        let mut bounds = Vec::new();
        if let Some(within) = within {
            outer.push(within.target);
            for &(how, bound) in &within.bounds {
                bounds.push(how);
                inputs.push(bound);
            }
        }
        Matched {
            zip_depth: *zip_depth,
            depth: *depth,
            fixed: false,
            inputs,
            outer,
            bounds,
            kind: rows.clone(),
            element: strip(plan.ty(node), *depth).clone(),
            floats: on
                .iter()
                .map(|&(target, donor)| {
                    keys::as_floats(primitive(plan, target), primitive(plan, donor))
                })
                .collect(),
            target: Table::default(),
            widest: Table::default(),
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

    fn keys(&self) -> usize {
        self.floats.len()
    }

    /// What the donor row at `row` is matched by.
    fn donor(&self, row: &[Key], look: &Look, when: When) -> Donor {
        let path = way(row);
        let (keys, bounds) = self.inputs[1..].split_at(self.keys());
        let parts = keys.iter().enumerate();
        let parts = parts
            .map(|(column, &key)| self.part(&look.get(key, &path, when), column))
            .collect();
        let bounds = bounds.iter();
        let bounds = bounds
            .map(|&bound| bound_value(&look.get(bound, &path, when)))
            .collect();
        Donor { parts, bounds }
    }

    /// The keys of the target's row `id`, under the row `above`.
    fn target_parts(&self, above: &[Key], id: &Key, look: &Look, when: When) -> Vec<Part> {
        let path = extend(&way(above), &[Step::Id(id.clone())]);
        let keys = self.outer[1..=self.keys()].iter();
        keys.enumerate()
            .map(|(column, &key)| self.part(&look.get(key, &path, when), column))
            .collect()
    }

    /// The bounded value of the target's row `id`, where there are bounds.
    fn target_value(&self, above: &[Key], id: &Key, look: &Look, when: When) -> Option<Value> {
        let bounded = *self.outer.get(self.keys() + 1)?;
        let path = extend(&way(above), &[Step::Id(id.clone())]);
        bound_value(&look.get(bounded, &path, when))
    }

    /// Whether no bound certainly leaves a row of this value out.
    fn passes(&self, value: Option<&Value>, bounds: &[Option<Value>]) -> bool {
        let Some(value) = value else {
            return true;
        };
        let value = Key::of_value(value);
        self.bounds.iter().zip(bounds).all(|(how, bound)| {
            let bound = bound.as_ref();
            bound.is_none_or(|bound| how.holds(value.cmp(&Key::of_value(bound))))
        })
    }

    /// The target's rows of a key within its bounds under `above`, as (id,
    /// place), by place.
    fn found(&self, above: &[Key], sought: &Sought, when: When) -> Vec<(Key, Key)> {
        let prefix = path_key(above).join(&sought.key);
        if self.bounds.is_empty() {
            let found = self.target.under(when, &prefix).into_iter();
            return found.map(|(_, row)| row).collect();
        }

        // The run of values that every bound lets through: a key of a value
        // alone comes before those of the value with a place.
        let at = |parts: &[Key]| prefix.join(&Key::tuple(parts));
        let mut from = at(&[rank(true)]);
        let mut to = at(&[rank(true), last()]);
        for (how, bound) in self.bounds.iter().zip(&sought.bounds) {
            let Some(bound) = bound else { continue };
            let value = Key::of_value(bound);
            let before = at(&[rank(true), value.clone()]);
            let after = at(&[rank(true), value, last()]);
            match how {
                Compared::Less => to = to.min(before),
                Compared::AtMost => to = to.min(after),
                Compared::More => from = from.max(after),
                Compared::AtLeast => from = from.max(before),
            }
        }
        // A donor none of whose bounds has a value leaves out nothing.
        let mut found = self
            .target
            .between(when, &at(&[rank(false)]), &at(&[rank(false), last()]));
        if from <= to {
            found.extend(self.target.between(when, &from, &to));
        }
        let mut found: Vec<(Key, Key)> = found.into_iter().map(|(_, row)| row).collect();
        found.sort_by(|a, b| a.1.cmp(&b.1));
        found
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
        let Donor { parts, bounds } = self.donor(row, look, when);
        match &self.kind {
            MatchRows::All => match self.filter_error(above, &parts, look, when) {
                Some(error) => Leaf::Is(error),
                None => Leaf::Rows(whole_key(&parts).map(|key| Sought { key, bounds })),
            },
            MatchRows::Linked(_) | MatchRows::First(_) => {
                for part in &parts {
                    if let Part::Error(error) = part {
                        return Leaf::Is(error.clone());
                    }
                }
                let key = whole_key(&parts);
                let MatchRows::First(link) = &self.kind else {
                    let sought = key.map(|key| Sought {
                        key,
                        bounds: Vec::new(),
                    });
                    return Leaf::Rows(sought);
                };
                let first = key.and_then(|key| {
                    let prefix = path_key(above).join(&key);
                    self.target.first_under(when, &prefix)
                });
                if let Some((_, (id, _))) = first {
                    return Leaf::One(id);
                }
                // A null in the key has no row to miss.
                let values: Vec<Value> = self.inputs[1..=self.keys()]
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

    /// Where the target's row of `key`, at `place`, with this bounded value is
    /// kept, under `above`.
    fn entry_at(&self, above: &[Key], key: &Key, place: &Key, value: Option<&Value>) -> Key {
        let prefix = path_key(above).join(key);
        if self.bounds.is_empty() {
            return prefix.join(place);
        }
        match value {
            Some(value) => {
                let parts = [rank(true), Key::of_value(value), place.clone()];
                prefix.join(&Key::tuple(&parts))
            }
            None => prefix.join(&Key::tuple(&[rank(false), place.clone()])),
        }
    }

    /// Keeps the target's row `id`, at `place`, under `above`.
    fn index(
        &self,
        above: &[Key],
        id: &Key,
        place: &Key,
        (parts, value): (&[Part], Option<&Value>),
    ) {
        if let Some(key) = whole_key(parts) {
            let at = self.entry_at(above, &key, place, value);
            self.target.insert(at, (id.clone(), place.clone()));
        } else if self.filters() && parts.iter().any(|p| matches!(p, Part::Error(_))) {
            self.errors.insert(path_key(above).join(place), id.clone());
        }
    }

    /// The bound that donors are kept by: the first from above, else the
    /// first.
    fn lead(&self) -> Option<usize> {
        let above = self.bounds.iter().position(|how| how.from_above());
        above.or_else(|| (!self.bounds.is_empty()).then_some(0))
    }

    /// Notes how far the lead bound of a donor lies from those from below.
    fn widen(&self, above: &Key, bounds: &[Option<Value>]) {
        let Some(lead) = self.lead() else { return };
        let below = self.bounds.iter().position(|how| !how.from_above());
        let Some(below) = below.filter(|_| self.bounds[lead].from_above()) else {
            return;
        };
        let Some(high) = &bounds[lead] else { return };
        let width = bounds[below]
            .as_ref()
            .and_then(|low| Some((instant(high)? - instant(low)?).max(0)));
        let widest = self.widest.get(When::After, above);
        let wider = match (&widest, width) {
            (Some(Value::Null), _) => return,
            (_, None) => Value::Null,
            (Some(Value::Bytes(old)), Some(width)) => {
                let old = i128::from_be_bytes(old[..].try_into().expect("a width"));
                if old >= width {
                    return;
                }
                Value::Bytes(width.to_be_bytes().as_slice().into())
            }
            (_, Some(width)) => Value::Bytes(width.to_be_bytes().as_slice().into()),
        };
        self.widest.insert(above.clone(), wider);
    }

    /// Keeps the donor row `row` by its keys, or drops it.
    fn note_donor(&self, row: &[Key], donor: &Donor, kept: bool) {
        if self.fixed {
            return;
        }
        let Donor { parts, bounds } = donor;
        let above = path_key(&row[..self.zip_depth]);
        let below = path_key(&row[self.zip_depth..]);
        if let Some(key) = whole_key(parts) {
            let mut at = above.join(&key);
            if let Some(lead) = self.lead() {
                let mark = match &bounds[lead] {
                    Some(bound) => [rank(true), Key::of_value(bound)],
                    None => [rank(false), last()],
                };
                at = at.join(&Key::tuple(&mark));
                if kept {
                    self.widen(&above, bounds);
                }
            }
            let at = at.join(&below);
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

    /// The donor's path of each entry of `donors`, whose keys start with
    /// `prefix`.
    fn donor_paths(&self, prefix: &Key, found: Vec<(Key, ())>) -> Vec<Vec<Key>> {
        found
            .into_iter()
            .map(|(at, ())| {
                let rest = at.strip_prefix(prefix).expect("under the prefix");
                let mut parts = rest.components();
                // Past the row come the donor's key and bound, where not said,
                // and path.
                let skip = parts.len() - (self.depth - self.zip_depth);
                parts.split_off(skip)
            })
            .collect()
    }

    /// The paths from the row `above` of the donors in `keys`.
    fn donor_rows(&self, above: &[Key], key: Option<&Key>) -> Vec<Vec<Key>> {
        let prefix = path_key(above);
        let prefix = match key {
            Some(key) => prefix.join(key),
            None => prefix,
        };
        let found = self.donors.under(When::After, &prefix);
        self.donor_paths(&prefix, found)
    }

    /// The donors of `key` whose bounds a target row of this value can be
    /// within.
    fn donors_around(&self, above: &[Key], key: &Key, value: Option<&Value>) -> Vec<Vec<Key>> {
        let (Some(lead), Some(value)) = (self.lead(), value) else {
            return self.donor_rows(above, Some(key));
        };
        let above = path_key(above);
        let prefix = above.join(key);
        let at = |parts: &[Key]| prefix.join(&Key::tuple(parts));
        let bound = Key::of_value(value);
        let how = self.bounds[lead];
        let (from, to) = if how.from_above() {
            // Bounds past the value; and no further than the widest reaches.
            let from = match how {
                Compared::Less => at(&[rank(true), bound, last()]),
                _ => at(&[rank(true), bound]),
            };
            let widest = self.widest.get(When::After, &above);
            let reach = match widest {
                Some(Value::Bytes(width)) => {
                    let width = i128::from_be_bytes(width[..].try_into().expect("a width"));
                    moved(value, width)
                }
                _ => None,
            };
            let to = match reach {
                Some(reach) => at(&[rank(true), Key::of_value(&reach), last()]),
                None => at(&[rank(true), last()]),
            };
            (from, to)
        } else {
            let to = match how {
                Compared::More => at(&[rank(true), bound]),
                _ => at(&[rank(true), bound, last()]),
            };
            (at(&[rank(true)]), to)
        };
        // A donor without the bound can have any row.
        let mut found = self.donors.between(
            When::After,
            &at(&[rank(false)]),
            &at(&[rank(false), last(), last()]),
        );
        if from <= to {
            found.extend(self.donors.between(When::After, &from, &to));
        }
        self.donor_paths(&prefix, found)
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
        let kept = self.target.kept() + self.errors.kept() + self.donors.kept();
        kept + self.keyless.kept() + self.widest.kept()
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
        // The bounds and the bounded value choose as the keys do.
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
            ("widest", Saved::Values(&self.widest)),
            ("target", Saved::Pairs(&self.target)),
            ("errors", Saved::Keys(&self.errors)),
            ("donors", Saved::Marks(&self.donors)),
            ("keyless", Saved::Flags(&self.keyless)),
        ]
    }

    fn begin(&self) {
        self.target.begin();
        self.widest.begin();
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
            Leaf::Rows(sought) => {
                let found = sought.map(|sought| self.found(above, &sought, when));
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
        let Leaf::Rows(Some(sought)) = self.leaf(at.row, look, when) else {
            return None;
        };
        let above = &at.row[..self.zip_depth];
        let place = look.place(self.outer[0], &way(above), id, when)?;
        let key = whole_key(&self.target_parts(above, id, look, when))?;
        let value = self.target_value(above, id, look, when);
        let kept = key == sought.key && self.passes(value.as_ref(), &sought.bounds);
        kept.then_some(place)
    }

    fn outer_insert(&self, at: At, look: &Look) {
        let path = way(at.row);
        if look.absent(self.outer[0], &path, When::After).is_some() {
            return;
        }
        // The rows and their keys, each read whole.
        let target = look.get(self.outer[0], &path, When::After);
        let keys: Vec<Held> = self.outer[1..=self.keys()]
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
        let bounded = self.outer.get(self.keys() + 1);
        let bounded = bounded.map(|&node| look.get(node, &path, When::After));
        let mut bounded = match &bounded {
            Some(Held::List(values)) => Some(values.values()),
            Some(other) => panic!("the bounded values of a match's target are {other:?}"),
            None => None,
        };
        for (id, place, _) in target.iter() {
            let value = bounded
                .as_mut()
                .and_then(|values| bound_value(values.next().expect("a value per row")));
            let parts: Vec<Part> = columns
                .iter_mut()
                .enumerate()
                .map(|(at, column)| self.part(column.next().expect("a key per row"), at))
                .collect();
            self.index(at.row, &id, &place, (&parts, value.as_ref()));
        }
    }

    fn outer_remove(&self, at: At) {
        self.target.remove_under(&path_key(at.row));
        self.widest.remove(&path_key(at.row));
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
            let parts = self.target_parts(above, id, look, when);
            Some((place, parts, self.target_value(above, id, look, when)))
        };
        let mut changed = Changed::new();
        let mut errored = false;
        let mut note = |id: &Key, parts: &[Part], value: &Option<Value>| {
            if let Some(key) = whole_key(parts) {
                let rows = changed.entry(key).or_default();
                let row = (id.clone(), value.clone());
                if rows.last() != Some(&row) {
                    rows.push(row);
                }
            }
            errored |= parts.iter().any(|p| matches!(p, Part::Error(_)));
        };
        let mut after = Vec::new();
        for id in &ids {
            if let Some((place, parts, value)) = row(id, When::Before) {
                note(id, &parts, &value);
                match whole_key(&parts) {
                    Some(key) => {
                        let at = self.entry_at(above, &key, &place, value.as_ref());
                        self.target.remove(&at);
                    }
                    None => self.errors.remove(&path_key(above).join(&place)),
                }
            }
            if let Some((place, parts, value)) = row(id, When::After) {
                note(id, &parts, &value);
                after.push((id.clone(), place, parts, value));
            }
        }
        for (id, place, parts, value) in after {
            self.index(above, &id, &place, (&parts, value.as_ref()));
        }

        // The donors of the keys that changed, and those an error reaches.
        let mut touched: BTreeSet<Vec<Key>> = BTreeSet::new();
        for (key, rows) in &changed {
            if self.bounds.is_empty() {
                touched.extend(self.donor_rows(above, Some(key)));
                continue;
            }
            for (_, value) in rows {
                touched.extend(self.donors_around(above, key, value.as_ref()));
            }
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
        let donor = self.donor(at.row, look, When::After);
        self.note_donor(at.row, &donor, true);
    }

    fn remove(&self, at: At, look: &Look) {
        let donor = self.donor(at.row, look, When::Before);
        self.note_donor(at.row, &donor, false);
    }

    fn update(&self, at: At, changes: &[Option<&Change>], look: &Look) -> Updated {
        // A donor whose keys or bounds changed moves in the index.
        if changes[1..self.inputs.len()].iter().any(Option::is_some) {
            let before = self.donor(at.row, look, When::Before);
            let after = self.donor(at.row, look, When::After);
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
                    for (sought, when) in [(&before, When::Before), (&after, When::After)] {
                        let found = sought.iter();
                        let found = found.flat_map(|sought| self.found(above, sought, when));
                        touched.extend(found.map(|(id, _)| id));
                    }
                }
                if let Some(changed) = self.changed.borrow().get(&path_key(above)) {
                    let sought = [before, after];
                    let rows = sought.iter().flatten();
                    for sought in rows {
                        let changed = changed.get(&sought.key).into_iter().flatten();
                        let within = changed
                            .filter(|(_, value)| self.passes(value.as_ref(), &sought.bounds));
                        touched.extend(within.map(|(id, _)| id.clone()));
                    }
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
