//! A group: per row of `K`, the rows of the input by their keys. A group's id
//! is its key, its place its first member's, and its `value` the members
//! under their own ids, without the key's fields. While a key holds an error
//! the list is that error.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use super::ordered::{changed_ids, Failures};
use super::{
    entry, extend, idle, listed, navigate, rows, way, At, Forward, Look, Rule, Updated, When,
};
use super::{Grouped, Keeping, Was};
use crate::change::{diff, Change, Entry, Held, Key, ListChange, Step};
use crate::exec::{first_error, group_kept_fields};
use crate::maintain::motion::{erring, per_row, Inside, ListMotion, Motion};
use crate::maintain::tables::{path_key, Kept, Saved, Table};
use crate::maintain::why::Behind;
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::types::element::Kind;
use crate::types::ty::{list_depth, struct_element, NqlType};
use crate::types::value::Value;

/// The fields of a group.
const KEY: u32 = 0;
const VALUE: u32 = 1;

pub(super) struct Group {
    node: NodeId,
    depth: usize,
    /// The input, then the key.
    inputs: [NodeId; 2],
    /// The input's fields that a member keeps.
    kept: Vec<usize>,
    key_type: NqlType,
    /// A key with a list in it is built with indexes as its ids, not
    /// forwarded to the first member's.
    key_has_list: bool,
    /// The row's path, the group and the member's place: the member's id.
    members: Table<Key>,
    /// The row's path and the group's place: the group.
    order: Table<Key>,
    /// By the member's place.
    errors: Failures,
    /// Only the groups are kept: their keys and places, not their members,
    /// which are dropped after each step.
    compact: bool,
    /// The row's path and the group: its first member's place and its key,
    /// where `compact`.
    keys: Table<(Key, Held)>,
    /// The key is kept in `keys` though members are kept too, as `pin_keys`
    /// asks.
    pinned: bool,
    /// A row's groups are not touched after its step.
    idle: bool,
    /// The members this step touched, by the row's path and the group.
    touched: RefCell<BTreeMap<Key, BTreeSet<Key>>>,
}

fn has_list(ty: &NqlType) -> bool {
    match &ty.kind {
        Kind::List(_) => true,
        Kind::Struct(structure) => structure.fields.iter().any(|field| has_list(&field.ty)),
        Kind::Primitive(_) => false,
    }
}

impl Group {
    pub fn new(plan: &Plan, node: NodeId) -> Group {
        let NodeKind::GroupBy { input, key } = plan.kind(node) else {
            panic!("not a group");
        };
        let key_type = struct_element(plan.ty(node)).get_field("key").ty.clone();
        Group {
            node,
            depth: list_depth(plan.ty(node)) - 1,
            inputs: [*input, *key],
            kept: group_kept_fields(plan.ty(*input), plan.ty(node)),
            key_has_list: has_list(&key_type),
            key_type,
            members: Table::default(),
            order: Table::default(),
            errors: Failures::default(),
            compact: false,
            keys: Table::default(),
            pinned: false,
            idle: false,
            touched: RefCell::default(),
        }
    }

    /// What can happen to a member, from what can to an element of the input.
    fn kept_motion(&self, element: &Motion) -> Motion {
        let mut member = element.clone();
        if let Inside::Struct(fields) = &element.inside {
            let kept = self.kept.iter().map(|&i| fields[i].clone()).collect();
            member.inside = Inside::Struct(kept);
        }
        member
    }

    /// The group of the member `id`, which is there, and its key's error.
    fn group_of(&self, row: &[Step], id: &Key, look: &Look, when: When) -> (Key, Option<Value>) {
        let element = extend(row, &[Step::Id(id.clone())]);
        let key = look.get(self.inputs[1], &element, when).to_value();
        identify(&key)
    }

    /// The place and id of the group's first member among those kept.
    fn first_member(&self, at: At, group: &Key, when: When) -> Option<(Key, Key)> {
        let prefix = path_key(at.row).join(group);
        let (key, id) = self.members.first_under(when, &prefix)?;
        Some((key.strip_prefix(&prefix).expect("under the group"), id))
    }

    /// The group's place; None where it has no member.
    fn first(&self, at: At, group: &Key, when: When) -> Option<Key> {
        let member = self.first_member(at, group, when).map(|(place, _)| place);
        let stored = self.keys.get(when, &path_key(at.row).join(group));
        member
            .into_iter()
            .chain(stored.map(|(place, _)| place))
            .min()
    }

    /// Keeps the key of the group where its first member is a new one.
    fn note_key(&self, at: At, group: &Key, look: &Look) {
        let Some((place, id)) = self.first_member(at, group, When::After) else {
            return;
        };
        let path = path_key(at.row).join(group);
        let stored = self.keys.get(When::After, &path);
        if stored.is_none_or(|(first, _)| place < first) {
            let key = self.key_of(at, &id, look, When::After);
            self.keys.insert(path, (place, key));
        }
    }

    /// The key that the member `id` shows.
    fn key_of(&self, at: At, id: &Key, look: &Look, when: When) -> Held {
        let element = extend(&way(at.row), &[Step::Id(id.clone())]);
        let key = look.get(self.inputs[1], &element, when);
        match self.key_has_list {
            true => Held::new(key.to_value(), &self.key_type),
            false => key,
        }
    }

    /// The member `id`'s row in `value`.
    fn member(&self, at: At, id: &Key, look: &Look, when: When) -> Held {
        let element = extend(&way(at.row), &[Step::Id(id.clone())]);
        match look.get(self.inputs[0], &element, when) {
            Held::Struct(fields) => {
                Held::Struct(self.kept.iter().map(|&i| fields[i].clone()).collect())
            }
            error => error,
        }
    }

    /// The group's key: its first member's.
    fn key(&self, at: At, group: &Key, look: &Look, when: When) -> Held {
        if self.compact || self.pinned {
            let stored = self.keys.get(when, &path_key(at.row).join(group));
            return stored.expect("a group with a key").1;
        }
        let (_, id) = self.first_member(at, group, when).expect("a member");
        self.key_of(at, &id, look, when)
    }

    fn member_ids(&self, at: At, group: &Key, when: When) -> Vec<(Key, Key)> {
        let prefix = path_key(at.row).join(group);
        let entries = self.members.under(when, &prefix).into_iter();
        entries
            .map(|(key, id)| (id, key.strip_prefix(&prefix).expect("under the group")))
            .collect()
    }

    fn value_of(&self, at: At, group: &Key, look: &Look, when: When) -> Held {
        let members = self.member_ids(at, group, when).into_iter();
        Held::List(rows(
            members
                .map(|(id, place)| {
                    let value = self.member(at, &id, look, when);
                    (id, place, value)
                })
                .collect(),
        ))
    }

    fn group(&self, at: At, group: &Key, look: &Look, when: When) -> Held {
        let fields = [
            self.key(at, group, look, when),
            self.value_of(at, group, look, when),
        ];
        Held::Struct(fields.into())
    }

    /// The change of a member that stayed in its group.
    fn member_change(
        &self,
        at: At,
        id: &Key,
        change: Option<&Change>,
        look: &Look,
    ) -> Option<Change> {
        match change? {
            // The fields kept, under their places in `value`.
            Change::Struct(fields) => Change::fields(
                fields
                    .iter()
                    .filter_map(|(index, change)| {
                        let kept = self.kept.iter().position(|&k| k == *index as usize)?;
                        Some((kept as u32, change.clone()))
                    })
                    .collect(),
            ),
            _ => Some(Change::Set(self.member(at, id, look, When::After))),
        }
    }
}

/// Whether two equal values of the type can be written differently, as
/// decimals of two scales and the two zeros of floats are.
fn two_ways(ty: &NqlType) -> bool {
    match &ty.kind {
        Kind::List(list) => two_ways(&list.item),
        Kind::Struct(structure) => structure.fields.iter().any(|field| two_ways(&field.ty)),
        Kind::Primitive(primitive) => matches!(primitive.qualified_name(), "float" | "decimal"),
    }
}

/// A key value's id, equal for equal keys, and the error it holds.
fn identify(key: &Value) -> (Key, Option<Value>) {
    let error = first_error(key).map(|message| Value::Error(message.clone()));
    (super::distinct::identity(key), error)
}

impl Rule for Group {
    fn pin_keys(&mut self) {
        // Equal keys of other types are written the same.
        self.pinned = two_ways(&self.key_type);
    }

    fn takes_columns(&self) -> bool {
        self.compact && self.depth == 0
    }

    fn append_groups(&self, groups: Vec<(Value, Key)>) -> Vec<Grouped> {
        let prefix = path_key(&[]);
        let append = |(key, place): (Value, Key)| {
            let (group, _) = identify(&key);
            let path = prefix.join(&group);
            let key = || Held::new(key, &self.key_type);
            let was = match self.keys.get(When::After, &path) {
                None => {
                    self.order.insert(prefix.join(&place), group.clone());
                    self.keys.insert(path, (place.clone(), key()));
                    Was::Not
                }
                Some((first, stored)) if place < first => {
                    let key = key();
                    let change = diff(&stored, &key);
                    self.order.remove(&prefix.join(&first));
                    self.order.insert(prefix.join(&place), group.clone());
                    self.keys.insert(path, (place.clone(), key));
                    Was::Elsewhere(change)
                }
                Some((first, _)) => {
                    return Grouped {
                        group,
                        place: first,
                        was: Was::There,
                    }
                }
            };
            Grouped { group, place, was }
        };
        groups.into_iter().map(append).collect()
    }

    fn keeping(&self) -> Option<(&'static str, Keeping)> {
        match self.compact {
            _ if self.idle => None,
            true => Some(("the groups' keys", Keeping::Each(self.inputs[1]))),
            false => Some(("every group's members", Keeping::Elements)),
        }
    }

    fn motion(&self, inputs: &[&Motion]) -> Option<Motion> {
        Some(per_row(inputs, self.depth, &|row| {
            let (input, keys) = (row[0].rows(), row[1].rows());
            let regroup = keys.element.changes();
            let changes = input.comes() || input.go || input.moves || regroup;
            // Another element can come to be a group's first.
            let shifts = input.anywhere || input.go || input.moves || regroup;
            let members = ListMotion {
                end: input.end,
                anywhere: input.anywhere || regroup,
                go: input.go || regroup,
                moves: input.moves,
                element: Box::new(self.kept_motion(&input.element)),
            };
            let key = Motion::shaped(&self.key_type, shifts);
            let group = Motion {
                replaced: false,
                fails: false,
                inside: Inside::Struct(vec![key, Motion::list(members)]),
            };
            let groups = ListMotion {
                end: input.end || (regroup && changes),
                anywhere: input.anywhere || regroup,
                go: input.go || regroup,
                moves: shifts,
                element: Box::new(group),
            };
            let mut grouped = erring(groups, row);
            grouped.replaced |= row.iter().any(|input| input.replaced);
            grouped
        }))
    }

    fn needs(&self, _inputs: &[&Motion], _needed: bool) -> Vec<bool> {
        vec![!self.compact; 2]
    }

    fn settle(&mut self, inputs: &[&Motion], needed: bool) {
        let disturbed = inputs.iter().any(|input| input.disturbs(self.depth));
        self.compact = !needed && !disturbed;
        self.idle = idle(inputs, self.depth, needed);
        self.errors.least = !disturbed;
    }

    fn end(&self) {
        self.touched.borrow_mut().clear();
        if self.compact {
            self.members.clear();
            // The groups stay listed, in order, and with their keys.
            if self.idle {
                self.order.clear();
                self.keys.clear();
            }
        }
    }

    fn kept(&self) -> Kept {
        self.members.kept() + self.order.kept() + self.keys.kept() + self.errors.kept()
    }

    fn depth(&self) -> usize {
        self.depth
    }

    fn inputs(&self) -> &[NodeId] {
        &self.inputs
    }

    fn chooses(&self) -> Vec<NodeId> {
        vec![self.inputs[1]]
    }

    /// A group is there by its members, and its key is its first member's.
    fn behind(&self, at: At, rest: &[Step], _look: &Look) -> Vec<Behind> {
        let row = way(at.row);
        let Some((Step::Id(group), rest)) = rest.split_first() else {
            return vec![Behind::Value(self.inputs[0], row)];
        };
        let members = self.member_ids(at, group, When::After);
        let of = |id: &Key| extend(&row, &[Step::Id(id.clone())]);
        match rest {
            [Step::Field(KEY), inside @ ..] => {
                // A key with a list has ids of its own, so it is named whole.
                let inside = if self.key_has_list { &[] } else { inside };
                let first = members.first().map(|(id, _)| of(id));
                let key = first.map(|id| Behind::Value(self.inputs[1], extend(&id, inside)));
                key.into_iter().collect()
            }
            _ => members
                .iter()
                .map(|(id, _)| Behind::There(self.inputs[0], of(id)))
                .collect(),
        }
    }

    fn rows_of(&self) -> &[usize] {
        &[0, 1]
    }

    fn skips_absent(&self) -> bool {
        true
    }

    fn keeps(&self) -> bool {
        true
    }

    fn tables(&self) -> Vec<(&'static str, Saved<'_>)> {
        vec![
            ("members", Saved::Keys(&self.members)),
            ("order", Saved::Keys(&self.order)),
            ("errors", self.errors.saved()),
            ("keys", Saved::Helds(&self.keys)),
        ]
    }

    fn begin(&self) {
        self.keys.begin();
        self.members.begin();
        self.order.begin();
        self.errors.begin();
        self.touched.borrow_mut().clear();
    }

    fn value(&self, at: At, look: &Look, when: When) -> Held {
        if let Some(error) = self.errors.first(at, when) {
            return Held::Value(error);
        }
        let groups = self.ids(at, &[], look, when).into_iter();
        Held::List(rows(
            groups
                .map(|(group, place)| {
                    let value = self.group(at, &group, look, when);
                    (group, place, value)
                })
                .collect(),
        ))
    }

    fn forward(&self, at: At, rest: &[Step], _look: &Look, when: When) -> Option<Forward> {
        let [Step::Id(group), Step::Field(field), inside @ ..] = rest else {
            return None;
        };
        let row = way(at.row);
        match (*field, inside) {
            (KEY, inside) if !self.key_has_list && !self.compact && !self.pinned => {
                let (_, id) = self.first_member(at, group, when).expect("a member");
                let element = extend(&row, &[Step::Id(id)]);
                Some(Forward::Value(self.inputs[1], extend(&element, inside)))
            }
            (VALUE, [Step::Id(id), Step::Field(index), inside @ ..]) => {
                let kept = u32::try_from(self.kept[*index as usize]).expect("a field's place");
                let field = extend(&row, &[Step::Id(id.clone()), Step::Field(kept)]);
                Some(Forward::Value(self.inputs[0], extend(&field, inside)))
            }
            _ => None,
        }
    }

    fn absent(&self, at: At, rest: &[Step], look: &Look, when: When) -> Option<Value> {
        match rest {
            [] => self.errors.first(at, when),
            [_] | [_, Step::Field(VALUE)] => None,
            _ => super::absence(&self.part(at, rest, look, when)),
        }
    }

    fn part(&self, at: At, rest: &[Step], look: &Look, when: When) -> Held {
        let Some((Step::Id(group), rest)) = rest.split_first() else {
            return look.row(self, at, when);
        };
        match rest {
            [] => self.group(at, group, look, when),
            [Step::Field(KEY), inside @ ..] => {
                navigate(&self.key(at, group, look, when), inside).clone()
            }
            [Step::Field(_)] => self.value_of(at, group, look, when),
            [Step::Field(_), Step::Id(id), inside @ ..] => {
                navigate(&self.member(at, id, look, when), inside).clone()
            }
            other => panic!("no {other:?} in a group"),
        }
    }

    fn ids(&self, at: At, rest: &[Step], look: &Look, when: When) -> Vec<(Key, Key)> {
        match rest {
            [] => {
                let prefix = path_key(at.row);
                let entries = self.order.under(when, &prefix).into_iter();
                entries
                    .map(|(key, group)| (group, key.strip_prefix(&prefix).expect("under the row")))
                    .collect()
            }
            [Step::Id(group), Step::Field(VALUE)] => self.member_ids(at, group, when),
            _ => listed(&self.part(at, rest, look, when)),
        }
    }

    fn place(&self, at: At, rest: &[Step], id: &Key, look: &Look, when: When) -> Option<Key> {
        match rest {
            [] => self.first(at, id, when),
            [Step::Id(group), Step::Field(VALUE)] => {
                let place = look.place(self.inputs[0], &way(at.row), id, when)?;
                let key = path_key(at.row).join(group).join(&place);
                let member = self.members.get(when, &key);
                (member.as_ref() == Some(id)).then_some(place)
            }
            _ => match self.part(at, rest, look, when) {
                Held::List(rows) => rows.place(id),
                _ => None,
            },
        }
    }

    fn insert(&self, at: At, look: &Look) -> Held {
        let row = way(at.row);
        let Held::List(keys) = look.get(self.inputs[1], &row, When::After) else {
            panic!("the keys of a group are a list");
        };
        let prefix = path_key(at.row);
        let mut groups: BTreeSet<Key> = BTreeSet::new();
        for (id, place) in look.ids(self.inputs[0], &row, When::After) {
            let key = keys.get(&id).expect("a key per row").to_value();
            let (group, error) = identify(&key);
            if let Some(error) = error {
                self.errors.note(at, &place, error);
            }
            self.members.insert(prefix.join(&group).join(&place), id);
            groups.insert(group);
        }
        for group in groups {
            if self.compact || self.pinned {
                self.note_key(at, &group, look);
            }
            let place = self.first(at, &group, When::After).expect("a member");
            self.order.insert(prefix.join(&place), group);
        }
        look.row(self, at, When::After)
    }

    fn update(&self, at: At, changes: &[Option<&Change>], look: &Look) -> Updated {
        let changed = changed_ids(changes);
        let before = self.errors.first(at, When::Before);
        let row = way(at.row);
        let prefix = path_key(at.row);
        let mut groups: BTreeMap<Key, BTreeSet<Key>> = BTreeMap::new();

        // Every old entry goes before a new one is kept: places are taken over.
        for id in &changed {
            let Some(place) = look.place(self.inputs[0], &row, id, When::Before) else {
                continue;
            };
            let (group, _) = self.group_of(&row, id, look, When::Before);
            self.members.remove(&prefix.join(&group).join(&place));
            self.errors.forget(at, &place);
            groups.entry(group).or_default().insert(id.clone());
        }
        for id in &changed {
            let Some(place) = look.place(self.inputs[0], &row, id, When::After) else {
                continue;
            };
            let (group, error) = self.group_of(&row, id, look, When::After);
            self.members
                .insert(prefix.join(&group).join(&place), id.clone());
            if let Some(error) = error {
                self.errors.note(at, &place, error);
            }
            groups.entry(group).or_default().insert(id.clone());
        }

        // The keys of groups with a new first member.
        if self.compact || self.pinned {
            for group in groups.keys() {
                self.note_key(at, group, look);
            }
        }

        // A group whose first member is another moves, comes or goes.
        let moved: Vec<(&Key, Option<Key>, Option<Key>)> = groups
            .keys()
            .filter_map(|group| {
                let place = |when| self.first(at, group, when);
                let (was, is) = (place(When::Before), place(When::After));
                (was != is).then_some((group, was, is))
            })
            .collect();
        for (_, was, _) in &moved {
            if let Some(was) = was {
                self.order.remove(&prefix.join(was));
            }
        }
        for (group, _, is) in &moved {
            if let Some(is) = is {
                self.order.insert(prefix.join(is), (*group).clone());
            }
        }

        let touched: Vec<Key> = groups.keys().cloned().collect();
        let mut kept = self.touched.borrow_mut();
        for (group, members) in groups {
            kept.insert(prefix.join(&group), members);
        }
        drop(kept);
        self.errors.updated(self, at, look, before, touched)
    }

    fn forget(&self, group: &Key, _look: &Look) {
        let at = At {
            node: self.node,
            row: &[],
        };
        if let Some(place) = self.first(at, group, When::After) {
            self.order.remove(&place);
        }
        self.members.remove_under(group);
        self.keys.remove(group);
    }

    fn remove(&self, at: At, _look: &Look) {
        self.members.remove_under(&path_key(at.row));
        self.order.remove_under(&path_key(at.row));
        self.keys.remove_under(&path_key(at.row));
        self.errors.remove(at);
    }

    fn element_change(
        &self,
        at: At,
        group: &Key,
        changes: &[Option<&Change>],
        look: &Look,
    ) -> Option<Change> {
        // The members that left, came, or stayed and changed or moved.
        let touched = self.touched.borrow();
        let members = touched.get(&path_key(at.row).join(group)).expect("touched");
        let value = [Step::Id(group.clone()), Step::Field(VALUE)];
        let entries = members
            .iter()
            .filter_map(|id| {
                let was = self.place(at, &value, id, look, When::Before);
                let is = self.place(at, &value, id, look, When::After);
                let change = match (was, is) {
                    (None, None) => return None,
                    (Some(_), None) => Entry::Remove,
                    (None, Some(place)) => Entry::Insert {
                        place: Some(place),
                        value: self.member(at, id, look, When::After),
                    },
                    (Some(was), Some(is)) => Entry::Update {
                        place: (was != is).then_some(is),
                        change: match entry(changes[0], id) {
                            Some(Entry::Update { change, .. }) => {
                                self.member_change(at, id, change.as_ref(), look)
                            }
                            _ => None,
                        },
                    },
                };
                Some((id.clone(), change))
            })
            .collect();

        // The key, where the first member's is not written the same.
        let old = self.key(at, group, look, When::Before);
        let key = diff(&old, &self.key(at, group, look, When::After));
        let fields = [(KEY, key), (VALUE, ListChange::build(entries))];
        Change::fields(
            fields
                .into_iter()
                .filter_map(|(field, change)| Some((field, change?)))
                .collect(),
        )
    }
}
