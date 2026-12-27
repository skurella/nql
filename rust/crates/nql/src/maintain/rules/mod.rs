//! The rules: how each kind of node makes its change.
//!
//! A rule is made once per node. Its node has a value per row of `K`, the
//! first [`depth`](Rule::depth) axes; above those the engine does everything.
//! A row is called for only where the step touched it:
//!
//! - [`insert`](Rule::insert): the row is new. Give its value and keep what
//!   later changes need. A rule that keeps something says so
//!   ([`keeps`](Rule::keeps)), or the first step does not call it.
//! - [`update`](Rule::update): something under it changed. It gets each
//!   input's change of the value at the row, and gives the node's change.
//! - [`remove`](Rule::remove): the row is gone. Drop what was kept.
//!
//! The engine resets a row (`remove`, then `insert`) where a list the rule
//! works on ([`rows_of`](Rule::rows_of)) is replaced as a whole or becomes or
//! stops being a null or an error, so `update` only sees entries for it.
//!
//! **Lookups.** `look.get(node, path, when)` is any input's value, `Before`
//! or `After` the step. A rule says what its node's value is with
//! [`value`](Rule::value); a rule that only shows another node's value at
//! some path says so with [`forward`](Rule::forward), and then that node is
//! asked, so that one element or field is read without building the rest.
//! What a rule keeps is in [`Table`](super::tables::Table)s, which hold the
//! version from the step's start too; [`begin`](Rule::begin) takes it.
//!
//! **Lists with ids of its own.** A rule that chooses which elements a list
//! has (filter, match, group, slice) writes no entries. It updates its tables
//! and answers [`Updated::Touched`] with the ids that may differ; the engine
//! asks [`place`](Rule::place) before and after and
//! [`element_change`](Rule::element_change), and writes the entries.
//!
//! **Adding a rule** is a file here and an arm in [`rule_for`]. A node
//! without one gets [`default::Default`], which runs the executor's kernel on
//! the row and compares.
//!
//! # An example
//!
//! `has_value(x)`: a row's value from its input's, the change where that
//! differs. The default rule does this already.
//!
//! ```ignore
//! pub(super) struct HasValue {
//!     depth: usize,
//!     inputs: [NodeId; 1],
//! }
//!
//! impl Rule for HasValue {
//!     fn depth(&self) -> usize {
//!         self.depth
//!     }
//!
//!     fn inputs(&self) -> &[NodeId] {
//!         &self.inputs
//!     }
//!
//!     fn value(&self, at: At, look: &Look, when: When) -> Held {
//!         let value = look.get(self.inputs[0], &way(at.row), when);
//!         Held::Value(match absence(&value) {
//!             Some(Value::Null) => Value::Bool(false),
//!             Some(error) => error,
//!             None => Value::Bool(true),
//!         })
//!     }
//!
//!     fn update(&self, at: At, _: &[Option<&Change>], look: &Look) -> Updated {
//!         Updated::compared(self, at, look)
//!     }
//! }
//! ```

mod access;
mod aggregate;
mod cast;
mod default;
mod direction;
mod distinct;
pub(crate) mod filter;
mod flatten;
mod function;
mod group;
mod lift;
mod linked;
mod literal;
mod matched;
mod ordered;
mod projection;
mod range;
mod sessions;
mod slice;
mod sort;
mod source;
mod structs;

use std::collections::HashMap;

use super::lookup::{absence, extend, navigate, rows, way, Look};
use super::motion::{per_row, Motion};
use super::sources::SourceId;
use super::tables::{Kept, Saved, When};
use super::walk::entry;
use super::why::Behind;
use crate::change::{diff, Change, Entry, Held, Key, Rows, Step};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::ops::Operation;
use crate::types::value::Value;

/// A node and a row of its `K`, by the row's ids.
#[derive(Clone, Copy)]
pub(crate) struct At<'r> {
    pub node: NodeId,
    pub row: &'r [Key],
}

/// Another node's value that a rule shows, at a path of that node.
pub(crate) enum Forward {
    /// The same value.
    Value(NodeId, Vec<Step>),
    /// A list with the same ids and places, or the same null or error; its
    /// elements are this node's own.
    Shape(NodeId, Vec<Step>),
}

/// What `update` makes of a row.
pub(crate) enum Updated {
    /// The change of the row's value.
    Change(Option<Change>),
    /// The row's value is a list, and only these elements may differ.
    Touched(Vec<Key>),
}

impl Updated {
    /// The change between the row's value before and after.
    pub fn compared<R: Rule + ?Sized>(rule: &R, at: At, look: &Look) -> Updated {
        let before = look.row(rule, at, When::Before);
        let after = look.row(rule, at, When::After);
        Updated::Change(diff(&before, &after))
    }
}

pub(crate) trait Rule {
    /// The number of axes of `K`, whose rows the rule is called for.
    fn depth(&self) -> usize;

    /// The nodes it reads. Each has the axes of `K`; the first gives the ids
    /// above the rows.
    fn inputs(&self) -> &[NodeId];

    /// The source whose value the node is, for a node that reads one.
    fn source(&self) -> Option<SourceId> {
        None
    }

    /// The nodes whose values say which elements its value has, and in what
    /// order: what `why` names as having chosen them.
    fn chooses(&self) -> Vec<NodeId> {
        Vec::new()
    }

    /// What the value at `rest` inside a row's value, which is not forwarded,
    /// is made of, for `why`: by default what it is computed from by default,
    /// each input at the row. A rule that answers from a table says what is
    /// behind the answer.
    fn behind(&self, at: At, _rest: &[Step], _look: &Look) -> Vec<Behind> {
        let row = way(at.row);
        let inputs = self.inputs().iter();
        inputs
            .map(|&input| Behind::Value(input, row.clone()))
            .collect()
    }

    /// The sources it reads besides: a change of one touches every row.
    fn sources(&self) -> &[SourceId] {
        &[]
    }

    /// Which inputs, by their place in `inputs`, are lists at a row whose
    /// elements the rule works on.
    fn rows_of(&self) -> &[usize] {
        &[]
    }

    /// Whether a row where an input is a null or an error is that itself,
    /// without the rule being called (`apply_per_row` skipping).
    fn skips_absent(&self) -> bool {
        false
    }

    /// Whether `insert` keeps anything, so that the first step must call it
    /// for every row.
    fn keeps(&self) -> bool {
        false
    }

    /// Whether a row's value is worth keeping for the step, so that a node
    /// read by several ways computes it once.
    fn memoized(&self) -> bool {
        true
    }

    /// Whether every key of every table starts with the path of its row of
    /// `K`, so that what is kept for the rows under a path goes by that alone.
    fn keyed_by_row(&self) -> bool {
        true
    }

    /// Its tables, each under a name that says what it holds: what a saved
    /// view holds. Every rule that [`keeps`](Rule::keeps) gives all of them.
    fn tables(&self) -> Vec<(&'static str, Saved<'_>)> {
        Vec::new()
    }

    /// A step starts: the tables as they are become `Before`.
    fn begin(&self) {}

    /// What can happen to the node's value, from what can to each input's.
    /// None: anything, where something can to what the node reads.
    fn motion(&self, _inputs: &[&Motion]) -> Option<Motion> {
        None
    }

    /// Which inputs are looked up beyond the rows a step brings, `needed`
    /// saying whether this node is.
    fn needs(&self, inputs: &[&Motion], _needed: bool) -> Vec<bool> {
        vec![true; inputs.len()]
    }

    /// Told before the first step what can happen to its inputs and whether
    /// the node is looked up, so as to keep less.
    fn settle(&mut self, _inputs: &[&Motion], _needed: bool) {}

    /// Told before the first step that a group's key is to stay written as
    /// its first member had it, also once that has left.
    fn pin_keys(&mut self) {}

    /// Whether it takes elements that come as columns, with no walk and no
    /// lookups: `append`, or `append_groups` for a group.
    fn takes_columns(&self) -> bool {
        false
    }

    /// Elements that came to the list of the row `row`, after or among those
    /// there are, each at its place. A row not seen starts with none.
    fn append(&self, _row: &[Key], _places: &[Key], _elements: &[Value]) {
        unimplemented!("this rule takes no columns");
    }

    /// Groups of rows that came, each by its key and the place of the first of
    /// them, in no order.
    fn append_groups(&self, _groups: Vec<(Value, Key)>) -> Vec<Grouped> {
        unimplemented!("this rule takes no columns");
    }

    /// A step is over: what nothing will ask for again is dropped.
    fn end(&self) {}

    /// What it keeps between steps as rows come, and in what words; None:
    /// nothing, or only errors.
    fn keeping(&self) -> Option<(&'static str, Keeping)> {
        self.keeps().then_some(("its rows", Keeping::Elements))
    }

    /// How many elements a slice of a fixed length from an end has.
    fn window(&self) -> Option<usize> {
        None
    }

    /// Whether a change can cost computing again from the whole of a list,
    /// given what can happen to each input.
    fn computes_again(&self, _inputs: &[&Motion]) -> bool {
        false
    }

    /// What it keeps.
    fn kept(&self) -> Kept {
        Kept::default()
    }

    /// The value of a row. Not called where `forward` answers `Value` or
    /// `Shape` for the empty path.
    fn value(&self, at: At, look: &Look, when: When) -> Held {
        let row = way(at.row);
        let inputs = self.inputs().iter();
        let values: Vec<Held> = inputs.map(|&input| look.get(input, &row, when)).collect();
        self.combine(&values, look, when)
    }

    /// Whether a row's value is made of the inputs' values at the row alone,
    /// so that the values of many rows are made from the inputs' whole lists,
    /// without a lookup per row.
    fn columnar(&self) -> bool {
        false
    }

    /// A row's value from the inputs' values there, for a columnar rule.
    fn combine(&self, _values: &[Held], _look: &Look, _when: When) -> Held {
        unreachable!("a rule has `value`, or is columnar and has `combine`")
    }

    /// The values of the rows `levels` axes above those of `K`, from the
    /// inputs' values there.
    fn columns(&self, values: Vec<Held>, levels: usize, look: &Look, when: When) -> Held {
        let values: Vec<&Held> = values.iter().collect();
        zip(self, &values, levels, look, when)
    }

    /// Inputs that have only the first so many axes of `K`, such as a match's
    /// target. A change of one at such a row is given to `outer_update`, which
    /// says which rows under it are touched.
    fn outer(&self) -> Option<(usize, &[NodeId])> {
        None
    }

    /// A row of the outer inputs' axes is new: before the rows under it.
    fn outer_insert(&self, _at: At, _look: &Look) {}

    /// Such a row is gone, after the rows under it.
    fn outer_remove(&self, _at: At) {}

    /// The outer inputs changed at this row: the paths, from it, of the rows of
    /// `K` that may differ. `update` is given these changes after the inputs'.
    fn outer_update(&self, _at: At, _changes: &[Option<&Change>], _look: &Look) -> Vec<Vec<Key>> {
        Vec::new()
    }

    /// Before the node's walk in a step, with each input's whole change, or
    /// none in the first: for what is done once for all rows.
    fn prepare(&self, _look: &Look, _changes: Option<&[Option<&Change>]>) {}

    /// The node whose value this one shows at `rest` inside the row's value.
    /// Drops what is kept for the element `id` of a node at no `K`, without a
    /// change: nothing will say anything of it again.
    fn forget(&self, _id: &Key, _look: &Look) {}

    fn forward(&self, _at: At, _rest: &[Step], _look: &Look, _when: When) -> Option<Forward> {
        None
    }

    /// The null or the error at `rest` inside the row's value, where it is not
    /// forwarded.
    fn absent(&self, at: At, rest: &[Step], look: &Look, when: When) -> Option<Value> {
        absence(&self.part(at, rest, look, when))
    }

    /// The value at `rest` inside the row's value, where it is not forwarded.
    /// A rule that can give it without building the whole row does.
    fn part(&self, at: At, rest: &[Step], look: &Look, when: When) -> Held {
        navigate(&look.row(self, at, when), rest).clone()
    }

    /// The ids and places of the list at `rest`, which is one and is not
    /// forwarded.
    fn ids(&self, at: At, rest: &[Step], look: &Look, when: When) -> Vec<(Key, Key)> {
        listed(&self.part(at, rest, look, when))
    }

    /// Where the element `id` of the list at `rest` is, where that list is not
    /// forwarded; None where it is not there.
    fn place(&self, at: At, rest: &[Step], id: &Key, look: &Look, when: When) -> Option<Key> {
        match self.part(at, rest, look, when) {
            Held::List(rows) => rows.place(id),
            _ => None,
        }
    }

    /// The row is new: its value, keeping what later changes need.
    fn insert(&self, at: At, look: &Look) -> Held {
        look.get(at.node, &way(at.row), When::After)
    }

    /// `insert` in the first step, which does not use the value.
    fn keep(&self, at: At, look: &Look) {
        self.insert(at, look);
    }

    /// Each input's change at the row, at least one of them or of a source.
    fn update(&self, at: At, changes: &[Option<&Change>], look: &Look) -> Updated;

    /// The row is gone.
    fn remove(&self, _at: At, _look: &Look) {}

    /// The change of the element `id`, which was there and is, for a rule that
    /// answers `Touched`.
    fn element_change(
        &self,
        at: At,
        id: &Key,
        changes: &[Option<&Change>],
        look: &Look,
    ) -> Option<Change> {
        match changes.first().copied().and_then(|c| entry(c, id)) {
            Some(Entry::Update { change, .. }) => change.clone(),
            _ => {
                let element = extend(&way(at.row), &[Step::Id(id.clone())]);
                let before = look.get(at.node, &element, When::Before);
                diff(&before, &look.get(at.node, &element, When::After))
            }
        }
    }
}

/// The values of the rows `levels` above those `rule` combines, from its
/// inputs' there: a null or an error among them is that of all rows under it,
/// and the ids and places are the first input's.
fn zip<R: Rule + ?Sized>(
    rule: &R,
    values: &[&Held],
    levels: usize,
    look: &Look,
    when: When,
) -> Held {
    if levels > 0 || rule.skips_absent() {
        if let Some(value) = first_absence(values) {
            return Held::Value(value);
        }
    }
    if levels == 0 {
        let values: Vec<Held> = values.iter().map(|&v| v.clone()).collect();
        return rule.combine(&values, look, when);
    }
    let lists: Vec<&Rows> = values
        .iter()
        .map(|value| match value {
            Held::List(rows) => rows,
            other => panic!("rows of {other:?}"),
        })
        .collect();
    let mut items: Vec<_> = lists.iter().map(|list| list.values()).collect();
    let mut row = |_| {
        let row: Vec<&Held> = items
            .iter_mut()
            .map(|list| list.next().expect("lists that pair"))
            .collect();
        zip(rule, &row, levels - 1, look, when)
    };
    // Where the ids are the indexes, none are made.
    if lists[0].is_indexed() {
        return Held::List(Rows::from_items((0..lists[0].len()).map(row).collect()));
    }
    let elements = lists[0].iter().map(|(id, place, _)| (id, place, row(0)));
    Held::List(rows(elements.collect()))
}

/// The first error among `values`, else a null.
pub(crate) fn first_absence(values: &[&Held]) -> Option<Value> {
    let mut null = None;
    for value in values {
        match absence(value) {
            Some(Value::Null) => null = Some(Value::Null),
            Some(error) => return Some(error),
            None => {}
        }
    }
    null
}

/// Whether nothing kept for a row of `K`, `depth` axes long, is asked for
/// after its step: no input changes under a row that is there.
pub(super) fn idle(inputs: &[&Motion], depth: usize, needed: bool) -> bool {
    !needed && depth > 0 && !inputs.iter().any(|input| input.stirs(depth))
}

/// How much a rule keeps for each row of its `K`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Keeping {
    /// A number or one value.
    One,
    /// At most this many elements.
    AtMost(usize),
    /// An entry for each different value of this node: a key, an element.
    Each(NodeId),
    /// An entry for each element.
    Elements,
}

/// What rows that came did to one group.
pub(crate) struct Grouped {
    pub group: Key,
    /// The group's place now.
    pub place: Key,
    pub was: Was,
}

/// What a group was before rows came to it.
pub(crate) enum Was {
    Not,
    There,
    /// At another place, with another first member, whose key may be written
    /// otherwise.
    Elsewhere(Option<Change>),
}

/// The ids and places of a value that is a list.
fn listed(value: &Held) -> Vec<(Key, Key)> {
    match value {
        Held::List(rows) => rows.iter().map(|(id, place, _)| (id, place)).collect(),
        other => panic!("the ids of {other:?}"),
    }
}

/// The rules of a view's nodes.
pub(crate) struct Rules(pub Vec<Option<Box<dyn Rule>>>);

impl Rules {
    pub fn get_mut(&mut self, node: NodeId) -> Option<&mut Box<dyn Rule>> {
        self.0[node.index()].as_mut()
    }

    pub fn get(&self, node: NodeId) -> &dyn Rule {
        self.0[node.index()]
            .as_deref()
            .unwrap_or_else(|| panic!("no rule for {node:?}"))
    }
}

/// What the plan's nodes read besides their inputs.
#[derive(Default)]
pub(crate) struct Reads {
    /// The nodes that are sources.
    pub sources: HashMap<NodeId, SourceId>,
    /// The sources a node reads besides its inputs.
    pub others: HashMap<NodeId, Vec<SourceId>>,
    /// What a `recurse` reads, its body's nodes included.
    pub bodies: HashMap<NodeId, Vec<NodeId>>,
}

/// The rule of `node`.
pub(crate) fn rule_for(plan: &Plan, node: NodeId, reads: &Reads) -> Box<dyn Rule> {
    if let Some(&source) = reads.sources.get(&node) {
        return Box::new(source::Source::new(plan, node, source));
    }
    match plan.kind(node) {
        NodeKind::Literal { .. } => Box::new(literal::Literal::new(plan, node)),
        NodeKind::Struct { .. } => Box::new(structs::Struct::new(plan, node)),
        NodeKind::ListLiteral { .. } => Box::new(structs::ListLiteral::new(plan, node)),
        NodeKind::Projection { .. } => Box::new(projection::Projection::new(plan, node)),
        NodeKind::FieldAccess { .. } => Box::new(access::Access::new(plan, node)),
        NodeKind::Filter { .. } => match range::Range::new(plan, node) {
            Some(range) => Box::new(range),
            None => Box::new(filter::Filter::new(plan, node)),
        },
        NodeKind::Lift { .. } => Box::new(lift::Lift::new(plan, node)),
        NodeKind::Match { .. } => Box::new(matched::Matched::new(plan, node)),
        NodeKind::Flatten { .. } => Box::new(flatten::Flatten::new(plan, node)),
        NodeKind::Link { link, .. } if link.to.is_empty() => {
            Box::new(linked::Linked::new(plan, node))
        }
        NodeKind::GroupBy { .. } => Box::new(group::Group::new(plan, node)),
        NodeKind::Aggregate { signature, .. } if aggregate::kept(signature) => {
            aggregate::rule(plan, node)
        }
        NodeKind::Apply {
            operation: Operation::Sort { .. },
            ..
        } => Box::new(sort::Sort::new(plan, node)),
        NodeKind::Apply {
            operation: Operation::Sessions { .. },
            ..
        } => Box::new(sessions::Sessions::new(plan, node)),
        NodeKind::Apply {
            operation: Operation::Slice { .. },
            ..
        } => Box::new(slice::Slice::new(plan, node)),
        NodeKind::Apply {
            operation: Operation::Index | Operation::First,
            ..
        } => Box::new(slice::Pick::new(plan, node)),
        NodeKind::Apply {
            operation: Operation::Distinct | Operation::Union { all: false },
            ..
        } => Box::new(distinct::Distinct::new(plan, node)),
        NodeKind::Apply {
            operation: Operation::Union { all: true },
            ..
        } => Box::new(distinct::UnionAll::new(plan, node)),
        NodeKind::Function { .. } => Box::new(function::Function::new(plan, node)),
        NodeKind::Apply {
            operation: Operation::Direct { .. },
            ..
        } => Box::new(direction::Direction::new(plan, node)),
        NodeKind::Cast {
            conversion: None, ..
        } if cast::keeps_values(plan, node) => Box::new(cast::Cast::new(plan, node)),
        _ => match cast::ListCast::new(plan, node) {
            Some(cast) => Box::new(cast),
            None => Box::new(default::Default::new(plan, node, reads)),
        },
    }
}
